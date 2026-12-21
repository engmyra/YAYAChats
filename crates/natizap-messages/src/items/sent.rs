//! A message just sent from this computer, laid out after the rows on
//! screen before the chat is read again.

use std::collections::HashMap;

use chrono::{Local, TimeZone as _};

use super::{BURST_GAP_SECONDS, Item, items};
use crate::authors::Members;
use crate::message::{Delivery, Message};
use crate::poll::Addons;

/// `shown` with `message`, just sent, after it, laid out as [`items`]
/// would at the end of the chat: under the same day's heading and in the
/// same burst as the message before it when they belong together.
pub(crate) fn with_sent(shown: &[Item], message: &Message, contact: &str) -> Vec<Item> {
    let (reactions, votes) = (HashMap::new(), HashMap::new());
    let addons = Addons {
        reactions: &reactions,
        votes: &votes,
        pin_notices: &[],
        notes: &[],
    };
    let mut added = items(
        std::slice::from_ref(message),
        &addons,
        contact,
        &Members::default(),
    );
    let last = shown.iter().rev().find_map(|item| match item {
        Item::Bubble(bubble) => Some(bubble),
        Item::Day(_) | Item::PinnedNotice(_) | Item::Note(_) => None,
    });
    let day = |sent_at: i64| {
        Local
            .timestamp_opt(sent_at, 0)
            .single()
            .map(|sent| sent.date_naive())
    };
    if let Some(last) = last
        && day(last.sent_at) == day(message.sent_at)
    {
        added.retain(|item| !matches!(item, Item::Day(_)));
        let joins =
            last.from_me == message.from_me && message.sent_at - last.sent_at <= BURST_GAP_SECONDS;
        for item in &mut added {
            if let Item::Bubble(bubble) = item {
                bubble.starts_burst = !joins;
            }
        }
    }
    shown.iter().cloned().chain(added).collect()
}

/// `incoming`, the chat read again, with any bubble still sending from
/// this computer that the read does not hold yet kept after it; `None`
/// when the read already holds everything shown. A read queued before
/// the message was sent (a group's members landing, names refreshing)
/// can reach the screen after the sent bubble did: replacing the rows
/// whole made the bubble vanish until some later read brought it
/// back, which in a group under a sync backlog looked like the
/// message was never sent. A bubble the read holds under its real id
/// (accepted, or its echo) settles the local one, matched by text and
/// the minute it went; a failed one stands in the read under its
/// local id and replaces the sending bubble as it should.
pub(crate) fn keeping_sending(shown: &[Item], incoming: &[Item]) -> Option<Vec<Item>> {
    let held: Vec<_> = incoming
        .iter()
        .filter_map(|item| match item {
            Item::Bubble(bubble) => Some(bubble),
            Item::Day(_) | Item::PinnedNotice(_) | Item::Note(_) => None,
        })
        .collect();
    // Each settled bubble in the read answers for one local bubble,
    // but only a bubble the screen did not already hold: the echo or
    // the accepted row stands under a new real id, while a stale
    // reading queued before sending holds the previous same-text
    // message ("test" sent again a minute later) under its old id.
    // Counting that old bubble as the answer dropped the new sending
    // bubble the moment the stale reading landed, in chats and
    // groups alike, until a later reading brought it back.
    let shown_ids: std::collections::HashSet<&str> = shown
        .iter()
        .filter_map(|item| match item {
            Item::Bubble(bubble) => Some(bubble.id.as_ref()),
            Item::Day(_) | Item::PinnedNotice(_) | Item::Note(_) => None,
        })
        .collect();
    let mut settled: Vec<bool> = held
        .iter()
        .map(|bubble| {
            bubble.from_me
                && !bubble.id.starts_with("local-")
                && !shown_ids.contains(bubble.id.as_ref())
                && !matches!(bubble.delivery, Delivery::Sending | Delivery::Failed)
        })
        .collect();
    let mut kept: Vec<Item> = Vec::new();
    for item in shown {
        let Item::Bubble(local) = item else { continue };
        if !local.from_me
            || !local.id.starts_with("local-")
            || local.delivery != Delivery::Sending
            || held.iter().any(|bubble| bubble.id == local.id)
        {
            continue;
        }
        let answered = held.iter().zip(&mut settled).any(|(bubble, free)| {
            let answers = *free
                && bubble.chat == local.chat
                && local.source_text.is_some()
                && bubble.source_text == local.source_text
                && bubble.sent_at >= local.sent_at - 5
                && (bubble.sent_at - local.sent_at).abs() <= 120;
            if answers {
                *free = false;
            }
            answers
        });
        if !answered {
            kept.push(item.clone());
        }
    }
    if kept.is_empty() {
        return None;
    }
    let mut rows: Vec<Item> = incoming.to_vec();
    // The kept bubbles are the newest rows: they stand under their
    // own day's heading when the read ends on an earlier day (or
    // holds nothing yet, a group just opened).
    let day = |sent_at: i64| {
        Local
            .timestamp_opt(sent_at, 0)
            .single()
            .map(|sent| sent.date_naive())
    };
    let last_day = held.last().and_then(|bubble| day(bubble.sent_at));
    if let Some(Item::Bubble(first)) = kept.first()
        && let Some(kept_day) = day(first.sent_at)
        && last_day != Some(kept_day)
    {
        rows.push(Item::Day(kept_day));
    }
    rows.extend(kept);
    Some(rows)
}

#[cfg(test)]
mod tests {
    use super::{keeping_sending, with_sent};
    use crate::items::Item;
    use crate::message::Delivery;
    use crate::testing::{chat_items, text_message};

    /// Noon on some day, so a few minutes either way stay on that day.
    const NOON: i64 = 1_700_000_000 - 1_700_000_000 % 86_400 + 12 * 3600;

    fn bursts(items: &[Item]) -> Vec<Option<bool>> {
        items
            .iter()
            .map(|item| match item {
                Item::Day(_) | Item::PinnedNotice(_) | Item::Note(_) => None,
                Item::Bubble(bubble) => Some(bubble.starts_burst),
            })
            .collect()
    }

    #[test]
    fn lays_out_a_sent_message_as_reading_the_chat_again_would() {
        let earlier = vec![
            text_message("a", NOON, false, "oi"),
            text_message("b", NOON + 60, true, "olá"),
        ];
        for sent_at in [NOON + 120, NOON + 3600, NOON + 86_400] {
            let sent = text_message("c", sent_at, true, "tudo bem?");
            let mut all = earlier.clone();
            all.push(sent.clone());
            let shown = with_sent(&chat_items(&earlier), &sent, "Ana");
            assert_eq!(
                bursts(&shown),
                bursts(&chat_items(&all)),
                "sent at {sent_at}"
            );
        }
    }

    fn ids(items: &[Item]) -> Vec<String> {
        items
            .iter()
            .filter_map(|item| match item {
                Item::Bubble(bubble) => Some(bubble.id.to_string()),
                Item::Day(_) | Item::PinnedNotice(_) | Item::Note(_) => None,
            })
            .collect()
    }

    #[test]
    fn a_read_queued_before_sending_keeps_the_sending_bubble() {
        // The group read again for its members, queued before the
        // message went, lands after the bubble showed: the bubble
        // stays, not vanish until a later read.
        let earlier = vec![text_message("a", NOON, false, "oi")];
        let mut sent = text_message("local-1", NOON + 60, true, "olá");
        sent.delivery = Delivery::Sending;
        let shown = with_sent(&chat_items(&earlier), &sent, "Ana");
        let stale = chat_items(&earlier);
        let kept = keeping_sending(&shown, &stale).expect("the sending bubble is kept");
        assert_eq!(ids(&kept), ["a", "local-1"]);
        // Once the read holds it filed, nothing is kept over it.
        let mut filed = earlier.clone();
        filed.push(sent);
        assert!(keeping_sending(&shown, &chat_items(&filed)).is_none());
    }

    #[test]
    fn an_accepted_bubble_settles_the_local_one() {
        let earlier = vec![text_message("a", NOON, false, "oi")];
        let mut sent = text_message("local-1", NOON + 60, true, "olá");
        sent.delivery = Delivery::Sending;
        let shown = with_sent(&chat_items(&earlier), &sent, "Ana");
        // Accepted: same row under its real id, delivery sent.
        let mut accepted = earlier.clone();
        accepted.push(text_message("3EB1", NOON + 60, true, "olá"));
        assert!(keeping_sending(&shown, &chat_items(&accepted)).is_none());
        // Rejected: the local id stands failed in the read.
        let mut failed = earlier;
        let mut rejected = sent;
        rejected.delivery = Delivery::Failed;
        failed.push(rejected);
        assert!(keeping_sending(&shown, &chat_items(&failed)).is_none());
    }

    #[test]
    fn a_previous_same_text_message_does_not_answer_for_the_new_one() {
        // "test" sent again a minute after the last "test": a stale
        // reading holding only the first must keep the new bubble.
        let earlier = vec![text_message("3EB0", NOON, true, "test")];
        let mut sent = text_message("local-2", NOON + 60, true, "test");
        sent.delivery = Delivery::Sending;
        let shown = with_sent(&chat_items(&earlier), &sent, "Ana");
        let stale = chat_items(&earlier);
        let kept = keeping_sending(&shown, &stale).expect("the new bubble is kept");
        assert_eq!(ids(&kept), ["3EB0", "local-2"]);
        // The accepted row under its new id settles it.
        let mut accepted = earlier;
        accepted.push(text_message("3EB1", NOON + 60, true, "test"));
        assert!(keeping_sending(&shown, &chat_items(&accepted)).is_none());
    }

    #[test]
    fn starts_an_empty_chat_with_its_day() {
        let sent = text_message("a", NOON, true, "oi");
        assert_eq!(bursts(&with_sent(&[], &sent, "Ana")), [None, Some(true)]);
    }
}
