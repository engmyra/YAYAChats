//! A message just sent from this computer, laid out after the rows on
//! screen before the chat is read again.

use std::collections::HashMap;

use chrono::{Local, TimeZone as _};

use super::{BURST_GAP_SECONDS, Item, items};
use crate::authors::Members;
use crate::message::Message;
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

#[cfg(test)]
mod tests {
    use super::with_sent;
    use crate::items::Item;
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

    #[test]
    fn starts_an_empty_chat_with_its_day() {
        let sent = text_message("a", NOON, true, "oi");
        assert_eq!(bursts(&with_sent(&[], &sent, "Ana")), [None, Some(true)]);
    }
}
