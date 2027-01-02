//! A message just sent from this computer, laid out after the rows on
//! screen before the chat is read again.

use std::collections::HashMap;

use chrono::{Local, TimeZone as _};

use super::{BURST_GAP_SECONDS, Bubble, Item, MediaView, items};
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
/// (accepted, or its echo) settles the local one, matched by its content and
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
    let mut shown_ids: std::collections::HashSet<&str> = shown
        .iter()
        .filter_map(|item| match item {
            Item::Bubble(bubble) => Some(bubble.id.as_ref()),
            Item::Day(_) | Item::PinnedNotice(_) | Item::Note(_) => None,
        })
        .collect();
    // Pictures folded into a shown album are held too, under their
    // own ids inside the head bubble.
    for item in shown {
        if let Item::Bubble(bubble) = item {
            shown_ids.extend(
                bubble
                    .album
                    .iter()
                    .map(|media| media.fetch.message_id.as_str()),
            );
        }
    }
    // One settled candidate per new own message in the read: the
    // bubble itself, and each picture folded into its album, which
    // stands under its own real id inside the head bubble. Without
    // the album pictures, sending two photos kept both local
    // bubbles beside the album, showing every photo twice.
    struct Settled<'a> {
        sent_at: i64,
        caption: Option<&'a str>,
        media: Option<&'a MediaView>,
        free: bool,
        /// Already on screen beside the local bubble: the echo
        /// was read before acceptance filed, both stood shown
        /// and cached, and excluding this candidate (fix216's
        /// previous-message guard) then kept the clock bubble
        /// beside its settled copy forever. It may still answer,
        /// but only at the local bubble's own minute (below), so
        /// a previous same-text message a minute earlier cannot.
        shown_before: bool,
    }
    fn media_of(bubble: &Bubble) -> Option<&MediaView> {
        bubble.media.as_ref().or(bubble.sealed.as_ref())
    }
    let mut settled: Vec<Settled> = Vec::new();
    for bubble in &held {
        if !bubble.from_me
            || bubble.id.starts_with("local-")
            || matches!(bubble.delivery, Delivery::Sending | Delivery::Failed)
        {
            continue;
        }
        {
            let media = media_of(bubble);
            settled.push(Settled {
                shown_before: shown_ids.contains(bubble.id.as_ref()),
                sent_at: bubble.sent_at,
                // An album head carries the last picture's caption
                // as its text; its own picture's caption is the
                // fetch's, which is what the local bubble holds.
                caption: media.map_or(bubble.source_text.as_deref(), |media| {
                    media.fetch.caption.as_deref()
                }),
                media,
                free: true,
            });
        }
        for media in &bubble.album {
            if !media.fetch.message_id.starts_with("local-") {
                settled.push(Settled {
                    shown_before: shown_ids.contains(media.fetch.message_id.as_str()),
                    sent_at: media.fetch.sent_at,
                    caption: media.fetch.caption.as_deref(),
                    media: Some(media),
                    free: true,
                });
            }
        }
    }
    // Whether a settled message is the local bubble accepted: same
    // chat and minute, and the same content. Text matches by its
    // words; media without a caption has no words, so it matches by
    // kind and caption together with a fact of the file itself
    // (size, name, dimensions, length, or preview). Matching media
    // by text alone never answered a captionless photo, so the
    // local bubble was kept beside its accepted copy and the photo
    // showed twice, though only one was sent.
    fn same_content(local: &Bubble, candidate: &Settled) -> bool {
        let local_media = media_of(local);
        let local_caption = local_media.map_or(local.source_text.as_deref(), |media| {
            media.fetch.caption.as_deref()
        });
        if local_caption != candidate.caption {
            return false;
        }
        match (local_media, candidate.media) {
            // No words and no media (a location, a contact, a
            // poll): the new id and the minute are the match.
            // Requiring words left such a bubble on its clock
            // beside its settled copy forever.
            (None, None) => true,
            (Some(local), Some(settled)) => {
                local.fetch.kind == settled.fetch.kind
                    && (matches!(
                        (local.fetch.media.size, settled.fetch.media.size),
                        (Some(a), Some(b)) if a == b
                    ) || matches!(
                        (&local.fetch.media.file_name, &settled.fetch.media.file_name),
                        (Some(a), Some(b)) if a == b
                    ) || matches!(
                        (
                            local.fetch.media.width,
                            local.fetch.media.height,
                            settled.fetch.media.width,
                            settled.fetch.media.height,
                        ),
                        (Some(a), Some(b), Some(c), Some(d)) if a == c && b == d
                    ) || matches!(
                        (local.fetch.media.seconds, settled.fetch.media.seconds),
                        (Some(a), Some(b)) if a == b
                    ) || matches!(
                        (&local.fetch.media.thumbnail, &settled.fetch.media.thumbnail),
                        (Some(a), Some(b)) if !a.is_empty() && a == b
                    ))
            }
            _ => false,
        }
    }
    let mut kept: Vec<Item> = Vec::new();
    // The echo already stood shown beside the local bubble and
    // this read holds only the echo: returning None would keep
    // both on screen forever, so the read itself is the heal.
    let mut healed = false;
    // Local rows the incoming read itself holds beside their
    // settled copy (echo read before acceptance): dropped from
    // the read, or both bubbles enter the screen and the cache
    // and the clock one can never settle again.
    let mut dropped: Vec<&str> = Vec::new();
    // Every local sending bubble either side holds, shown first.
    // A read holding local+echo merged to echo-only and cached;
    // the next refresh read the same pair with only the echo
    // shown, and judging shown locals alone let both back in —
    // some chats (echo beating acceptance, a receipt refresh
    // between) then showed every sent message twice.
    let shown_local_ids: std::collections::HashSet<&str> = shown
        .iter()
        .filter_map(|item| match item {
            Item::Bubble(bubble) => Some(bubble.id.as_ref()),
            _ => None,
        })
        .collect();
    let locals: Vec<&Item> = shown
        .iter()
        .chain(incoming.iter().filter(|item| match item {
            Item::Bubble(bubble) => !shown_local_ids.contains(bubble.id.as_ref()),
            _ => false,
        }))
        .collect();
    for item in locals {
        let Item::Bubble(local) = item else { continue };
        if !local.from_me || !local.id.starts_with("local-") || local.delivery != Delivery::Sending
        {
            continue;
        }
        let in_read = held.iter().any(|bubble| bubble.id == local.id);
        // No chat equality and no upper time bound: the reading
        // is this thread's own, so a settled copy in it belongs
        // here even filed under the chat's other address (LID
        // vs phone — the local bubble carries the open chat's
        // id, the accepted row the address it was filed by),
        // and a slow group send can settle minutes later. Either
        // mismatch kept the local bubble beside its settled
        // copy, on its clock forever: once both stood shown,
        // the settled id was already held and could never
        // answer again. A previous same-content message is
        // still excluded by its old id and by standing before
        // the send.
        let mut answered_shown_before = false;
        let answered = settled.iter_mut().any(|candidate| {
            // A candidate already shown beside the local bubble
            // answers only near its own minute, and never from
            // before it: a previous same-text message stands
            // before the send, while the echo carries the
            // server's second, which a slow send or clock skew
            // puts well past the old ±2s — that left the clock
            // bubble beside its settled copy for good.
            let timely = if candidate.shown_before && !in_read {
                candidate.sent_at >= local.sent_at - 5 && candidate.sent_at <= local.sent_at + 300
            } else {
                candidate.sent_at >= local.sent_at - 5
            };
            let answers = candidate.free && same_content(local, candidate) && timely;
            if answers {
                candidate.free = false;
                answered_shown_before = candidate.shown_before;
            }
            answers
        });
        if in_read {
            if answered {
                dropped.push(local.id.as_ref());
            }
        } else if !answered {
            kept.push(item.clone());
        } else if answered_shown_before {
            healed = true;
        }
    }
    if kept.is_empty() && dropped.is_empty() && !healed {
        return None;
    }
    let mut rows: Vec<Item> = incoming
        .iter()
        .filter(
            |item| !matches!(item, Item::Bubble(bubble) if dropped.contains(&bubble.id.as_ref())),
        )
        .cloned()
        .collect();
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
    for item in kept {
        let at = match &item {
            Item::Bubble(bubble) => bubble.sent_at,
            _ => i64::MAX,
        };
        let place = rows
            .iter()
            .position(|row| {
                matches!(row, Item::Bubble(bubble) if bubble.sent_at > at
                    || (bubble.sent_at == at && !shown_ids.contains(bubble.id.as_ref())))
            })
            .unwrap_or(rows.len());
        rows.insert(place, item);
    }
    Some(rows)
}

#[cfg(test)]
mod tests {
    use super::{keeping_sending, with_sent};
    use crate::items::Item;
    use crate::message::Delivery;
    use natizap_protocol::{ContentKind, Media};

    use crate::message::Message;
    use crate::testing::{chat_items, text_message};

    fn photo_message(id: &str, sent_at: i64, size: u64) -> Message {
        let mut message = text_message(id, sent_at, true, "");
        message.kind = ContentKind::Photo;
        message.text = None;
        message.media = Some(Media {
            mime: Some("image/jpeg".into()),
            size: Some(size),
            width: Some(800),
            height: Some(600),
            ..Media::default()
        });
        message
    }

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
    fn an_accepted_captionless_photo_settles_the_local_one() {
        // A photo with no caption has no text to match by: the
        // accepted copy must still settle the local bubble, or the
        // photo shows twice though only one was sent.
        let earlier = vec![text_message("a", NOON, false, "oi")];
        let mut sent = photo_message("local-1", NOON + 60, 123_456);
        sent.delivery = Delivery::Sending;
        let shown = with_sent(&chat_items(&earlier), &sent, "Ana");
        let mut accepted = earlier.clone();
        accepted.push(photo_message("3EB1", NOON + 60, 123_456));
        assert!(keeping_sending(&shown, &chat_items(&accepted)).is_none());
        // A stale reading without it keeps the sending bubble.
        let kept =
            keeping_sending(&shown, &chat_items(&earlier)).expect("the sending photo is kept");
        assert_eq!(ids(&kept), ["a", "local-1"]);
        // A different photo does not answer for it.
        let mut other = earlier;
        other.push(photo_message("3EB2", NOON + 60, 999));
        // Same dimensions, different size: dimensions alone match,
        // so use a photo of another shape entirely.
        other[1].media.as_mut().unwrap().width = Some(100);
        other[1].media.as_mut().unwrap().height = Some(100);
        let kept =
            keeping_sending(&shown, &chat_items(&other)).expect("another photo does not settle it");
        assert_eq!(ids(&kept), ["a", "local-1", "3EB2"]);
    }

    #[test]
    fn an_accepted_album_settles_both_local_photos() {
        // Two photos fold into one album bubble in the read; both
        // local bubbles settle, the folded one by its own id inside
        // the album.
        let mut first = photo_message("local-1", NOON, 111);
        first.delivery = Delivery::Sending;
        let mut second = photo_message("local-2", NOON + 5, 222);
        second.delivery = Delivery::Sending;
        let shown = with_sent(&with_sent(&[], &first, "Ana"), &second, "Ana");
        let accepted = vec![
            photo_message("3EB1", NOON, 111),
            photo_message("3EB2", NOON + 5, 222),
        ];
        assert!(keeping_sending(&shown, &chat_items(&accepted)).is_none());
    }

    #[test]
    fn a_previous_same_photo_does_not_answer_for_the_new_one() {
        let earlier = vec![photo_message("3EB0", NOON, 123_456)];
        let mut sent = photo_message("local-2", NOON + 60, 123_456);
        sent.delivery = Delivery::Sending;
        let shown = with_sent(&chat_items(&earlier), &sent, "Ana");
        let kept = keeping_sending(&shown, &chat_items(&earlier)).expect("the new photo is kept");
        assert_eq!(ids(&kept), ["3EB0", "local-2"]);
    }

    #[test]
    fn a_slow_settle_under_the_other_address_still_answers() {
        // Accepted minutes later and filed under the chat's
        // other address: the local bubble settles, not stand on
        // its clock beside the settled copy forever.
        let earlier = vec![text_message("a", NOON, false, "oi")];
        let mut sent = text_message("local-1", NOON + 60, true, "olá");
        sent.delivery = Delivery::Sending;
        let shown = with_sent(&chat_items(&earlier), &sent, "Ana");
        let mut accepted = earlier;
        let mut row = text_message("3EB1", NOON + 660, true, "olá");
        row.chat = natizap_protocol::ChatId::new("123@lid");
        accepted.push(row);
        assert!(keeping_sending(&shown, &chat_items(&accepted)).is_none());
    }

    #[test]
    fn an_echo_read_before_acceptance_never_traps_the_clock() {
        // The echo is filed and read before acceptance renames
        // the local row, so one reading holds both. The local
        // clock row drops out of that reading, and if both
        // already stood shown, the settled copy at the send's
        // own second still settles the clock one.
        let earlier = vec![text_message("a", NOON, false, "oi")];
        let mut sent = text_message("local-1", NOON + 60, true, "test");
        sent.delivery = Delivery::Sending;
        let shown = with_sent(&chat_items(&earlier), &sent, "Ana");
        let mut both = earlier.clone();
        both.push(sent.clone());
        both.push(text_message("3EB1", NOON + 61, true, "test"));
        let merged =
            keeping_sending(&shown, &chat_items(&both)).expect("the duplicate local row drops");
        assert_eq!(ids(&merged), ["a", "3EB1"]);
        // Trapped state from before this fix: both shown, then a
        // settled-only reading arrives.
        let shown_both = chat_items(&both);
        let mut settled_only = earlier;
        settled_only.push(text_message("3EB1", NOON + 61, true, "test"));
        let healed = keeping_sending(&shown_both, &chat_items(&settled_only))
            .expect("the trapped clock bubble drops");
        assert_eq!(ids(&healed), ["a", "3EB1"]);
    }

    #[test]
    fn a_refresh_reading_the_pair_again_never_brings_the_clock_back() {
        // Echo read before acceptance merged to the echo alone
        // and cached; a receipt refresh then read local+echo
        // again with only the echo shown. Judging shown locals
        // alone let both back in, and the ±2s heal window
        // (echo second is the server's, 30s after the click
        // here) never dropped the clock copy again.
        let earlier = vec![text_message("a", NOON, false, "oi")];
        let mut sent = text_message("local-1", NOON + 60, true, "test");
        sent.delivery = Delivery::Sending;
        let mut both = earlier.clone();
        both.push(sent);
        both.push(text_message("3EB1", NOON + 90, true, "test"));
        let mut echo_only = earlier.clone();
        echo_only.push(text_message("3EB1", NOON + 90, true, "test"));
        let merged = keeping_sending(&chat_items(&echo_only), &chat_items(&both))
            .expect("the local row drops from the refresh reading");
        assert_eq!(ids(&merged), ["a", "3EB1"]);
        // Already trapped both shown, settled-only reading next.
        let healed = keeping_sending(&chat_items(&both), &chat_items(&echo_only))
            .expect("the trapped clock bubble drops");
        assert_eq!(ids(&healed), ["a", "3EB1"]);
        // A previous same-text message in the read does not
        // answer for the local row beside it.
        let mut previous = vec![text_message("3EB0", NOON, true, "test")];
        let mut resent = text_message("local-2", NOON + 60, true, "test");
        resent.delivery = Delivery::Sending;
        previous.push(resent);
        assert!(keeping_sending(&chat_items(&previous[..1]), &chat_items(&previous)).is_none());
    }

    #[test]
    fn starts_an_empty_chat_with_its_day() {
        let sent = text_message("a", NOON, true, "oi");
        assert_eq!(bursts(&with_sent(&[], &sent, "Ana")), [None, Some(true)]);
    }
}
