use natizap_protocol::ContentKind;

use super::*;
use crate::message::Delivery;

const CHAT: &str = "1@s.whatsapp.net";

fn message(index: usize) -> Message {
    Message {
        chat: ChatId::new(CHAT),
        id: format!("m{index}"),
        from_me: false,
        sender: None,
        author: None,
        sent_at: 1_000 + i64::try_from(index).unwrap_or_default(),
        kind: ContentKind::Text,
        text: Some("hi".into()),
        edited: false,
        deleted: false,
        delivery: Delivery::Sent,
        quote: None,
        media: None,
        media_file: None,
        media_poster: None,
        starred: false,
        pinned_until: None,
        sender_phone: None,
        extra: None,
        forwarding: None,
        link: None,
        secret: None,
        view_once: None,
        local_note: None,
        separate: false,
    }
}

/// A store holding `count` messages of one chat, and that chat opened.
fn chat_of(count: usize) -> rusqlite::Result<(MessageStore, Seat)> {
    let mut store = MessageStore::in_memory()?;
    let changes: Vec<MessageChange> = (0..count)
        .map(|index| MessageChange::Received(message(index)))
        .collect();
    store.apply(&changes)?;
    let chat = OpenChat {
        id: ChatId::new(CHAT),
        verified: false,
        addresses: vec![ChatId::new(CHAT)],
        title: "Ana".into(),
        unread: 0,
        muted: false,
        locked: false,
        last_at: None,
        last_id: None,
        last_from_me: false,
        last_kind: None,
        last_text: None,
        last_author: None,
        last_author_id: None,
        last_deleted: false,
    };
    Ok((store, Seat::new(chat, None, &Arc::default())))
}

/// Reads `seat`'s rows as `show` does, and how many messages they hold.
fn read(store: &MessageStore, seat: &mut Seat) -> usize {
    // A refresh reads the full window; the first paint of an
    // opening seat is its own test below.
    seat.opened = false;
    seat.refresh = true;
    let shown = show(
        store,
        seat,
        &mut Vec::new(),
        &mut HashSet::new(),
        &mut HashSet::new(),
        &mut HashMap::new(),
    );
    shown
        .iter()
        .find_map(|output| match output {
            Output::Thread { items, .. } => Some(
                items
                    .iter()
                    .filter(|item| matches!(item, crate::items::Item::Bubble(_)))
                    .count(),
            ),
            _ => None,
        })
        .unwrap_or_default()
}

#[test]
fn going_back_shows_the_messages_kept_here_before_asking_the_phone() -> rusqlite::Result<()> {
    let (store, mut seat) = chat_of(SHOWN_MESSAGES + 10)?;
    assert_eq!(read(&store, &mut seat), SHOWN_MESSAGES);
    assert_eq!(seat.older, Older::Stored);

    assert!(
        go_back(&mut seat).is_none(),
        "the store has more: no asking"
    );
    assert_eq!(read(&store, &mut seat), SHOWN_MESSAGES + 10);
    assert_eq!(seat.older, Older::OnPhone);
    Ok(())
}

#[test]
fn past_what_is_kept_the_phone_is_asked_for_those_before_the_oldest() -> rusqlite::Result<()> {
    let (mut store, mut seat) = chat_of(3)?;
    read(&store, &mut seat);
    assert_eq!(seat.older, Older::OnPhone);

    match go_back(&mut seat) {
        Some(Output::Resend {
            chat,
            before,
            count,
        }) => {
            assert_eq!(chat, ChatId::new(CHAT));
            assert_eq!(before.id, "m0");
            assert_eq!(count, PHONE_PAGE);
        }
        _ => panic!("the phone should be asked"),
    }
    // What the phone sends back shows without another step.
    store.apply(&[MessageChange::Received(Message {
        id: "older".into(),
        sent_at: 10,
        ..message(0)
    })])?;
    assert_eq!(read(&store, &mut seat), 4);
    Ok(())
}

#[test]
fn a_blank_chat_is_filled_back_from_just_after_its_latest_message() {
    let (_store, mut seat) = chat_of(0).expect("store");
    seat.chat.last_at = Some(1_700_000_000);
    seat.older = Older::OnPhone;
    match go_back(&mut seat) {
        Some(Output::Resend { before, count, .. }) => {
            assert_eq!(
                before.sent_at, 1_700_000_000,
                "exact latest: the anchor names a real message"
            );
            assert_eq!(count, PHONE_PAGE);
        }
        _ => panic!("the phone should be asked"),
    }
}

#[test]
fn an_opening_chat_first_paints_a_screenful_then_asks_for_the_full_window() -> rusqlite::Result<()>
{
    let (store, mut seat) = chat_of(SHOWN_MESSAGES + 10)?;
    assert!(seat.opened);
    let shown = show(
        &store,
        &mut seat,
        &mut Vec::new(),
        &mut HashSet::new(),
        &mut HashSet::new(),
        &mut HashMap::new(),
    );
    let painted = shown
        .iter()
        .find_map(|output| match output {
            Output::Thread { items, .. } => Some(
                items
                    .iter()
                    .filter(|item| matches!(item, crate::items::Item::Bubble(_)))
                    .count(),
            ),
            _ => None,
        })
        .unwrap_or_default();
    assert_eq!(painted, FIRST_PAINT_MESSAGES);
    assert!(seat.refresh, "the full window follows behind it");
    assert_eq!(read(&store, &mut seat), SHOWN_MESSAGES);
    assert!(!seat.refresh);
    Ok(())
}

#[test]
fn a_date_filtered_chat_reads_only_its_span() -> rusqlite::Result<()> {
    // Messages stand at 1000..1009; a custom span far from them
    // shows none and never asks the phone for excluded days.
    let (store, mut seat) = chat_of(10)?;
    seat.filter = Some(DateFilter::Custom {
        from: chrono::NaiveDate::from_ymd_opt(2026, 12, 19).unwrap(),
        to: chrono::NaiveDate::from_ymd_opt(2026, 12, 19).unwrap(),
    });
    assert_eq!(read(&store, &mut seat), 0);
    assert_eq!(seat.older, Older::Stored);
    seat.filter = None;
    assert_eq!(read(&store, &mut seat), 10);
    Ok(())
}

#[test]
fn opening_a_chat_asks_the_phone_once_for_the_recent_page() -> rusqlite::Result<()> {
    // A sent message lost to a rolled-back batch, with newer
    // messages after it: Load earlier never reaches the gap,
    // so opening asks for the recent page ending at the chat
    // list's latest message, once per chat per launch. What
    // is kept dedupes on filing. The worker is the single
    // asker: a preview standing newer than anything filed
    // re-asks on a later opening, where the UI once asked
    // beside it and the duplicate chunk met the chain.
    let (store, mut seat) = chat_of(3)?;
    seat.chat.last_id = Some("m2".into());
    seat.chat.last_at = Some(1_002);
    let mut recovered = HashSet::new();
    let shown = show(
        &store,
        &mut seat,
        &mut Vec::new(),
        &mut HashSet::new(),
        &mut recovered,
        &mut HashMap::new(),
    );
    let asks: Vec<_> = shown
        .iter()
        .filter_map(|output| match output {
            Output::Resend { before, count, .. } => Some((before.id.clone(), *count)),
            _ => None,
        })
        .collect();
    // Anchored just after the latest message, empty id, so
    // the page includes the latest itself: anchoring at "m2"
    // would page before it and exclude a missing latest.
    assert_eq!(asks, [("m2".to_owned(), PHONE_PAGE)]);
    // Reopening the same chat this launch does not ask again.
    seat.opened = true;
    let shown = show(
        &store,
        &mut seat,
        &mut Vec::new(),
        &mut HashSet::new(),
        &mut recovered,
        &mut HashMap::new(),
    );
    assert!(
        !shown
            .iter()
            .any(|output| matches!(output, Output::Resend { .. })),
        "asked once per chat per launch"
    );
    // Preview newer than anything filed: opening asks again.
    seat.chat.last_at = Some(2_000);
    seat.opened = true;
    let shown = show(
        &store,
        &mut seat,
        &mut Vec::new(),
        &mut HashSet::new(),
        &mut recovered,
        &mut HashMap::new(),
    );
    assert!(
        shown
            .iter()
            .any(|output| matches!(output, Output::Resend { .. })),
        "preview newer than filed re-asks"
    );
    Ok(())
}

#[test]
fn a_preview_whose_bubble_is_missing_rebuilds_from_its_text() -> rusqlite::Result<()> {
    // fix560: preview persisted, bubble lost (store-fallback
    // run). Same second as the newest filed row, so the old
    // preview-newer-by-time check alone never saw it.
    let (mut store, mut seat) = chat_of(3)?;
    seat.chat.last_at = Some(1_002);
    seat.chat.last_id = Some("missing".into());
    seat.chat.last_from_me = true;
    seat.chat.last_kind = Some(ContentKind::Text);
    seat.chat.last_text = Some("today text".into());
    let bubble = preview_bubble(&store, &seat.chat).expect("missing preview");
    assert_eq!(bubble.text.as_deref(), Some("today text"));
    store.apply(&[MessageChange::Received(bubble)])?;
    assert!(store.has_message_id("missing"));
    assert!(preview_bubble(&store, &seat.chat).is_none());
    Ok(())
}

#[test]
fn manual_recovery_asks_both_addresses_of_a_contact() -> rusqlite::Result<()> {
    // fix566: the phone keeps the phone-number and LID
    // conversations apart. Asking only the number address
    // answered empty for a contact whose history stands
    // under the LID, so today's messages never recovered.
    let (store, mut seat) = chat_of(3)?;
    seat.chat.addresses = vec![ChatId::new(CHAT), ChatId::new("42@lid")];
    seat.chat.last_id = Some("m2".into());
    seat.chat.last_at = Some(1_002);
    let asks: Vec<_> = manual_pages(&seat, &store)
        .iter()
        .filter_map(|output| match output {
            Output::Resend { chat, before, .. } => {
                Some((chat.as_str().to_owned(), before.id.clone()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        asks,
        [
            (CHAT.to_owned(), "m2".to_owned()),
            ("42@lid".to_owned(), "m2".to_owned()),
        ]
    );
    Ok(())
}

#[test]
fn today_sync_asks_newest_page_both_addresses() -> rusqlite::Result<()> {
    // fix567b: today sync is one full history sync from
    // local midnight for 1 day, not a page before an anchor
    // (fix567 superseded). Recent/entire still page both
    // addresses.
    let (store, mut seat) = chat_of(3)?;
    seat.chat.addresses = vec![ChatId::new(CHAT), ChatId::new("42@lid")];
    seat.chat.last_id = Some("m2".into());
    seat.chat.last_at = Some(1_002);
    let today = manual_recovery(&seat, &store, 1_000);
    // fix570: no full-history ask (refused on a non-SMB
    // primary) and no empty anchor (ignored, no chunk):
    // both addresses anchored at the preview id, present
    // timestamp.
    assert_eq!(today.len(), 2);
    let newest: Vec<_> = today
        .iter()
        .filter_map(|output| match output {
            Output::Resend { chat, before, .. } => {
                assert!(before.sent_at > 1_002);
                Some((chat.as_str().to_owned(), before.id.clone()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        newest,
        [
            (CHAT.to_owned(), "m2".to_owned()),
            ("42@lid".to_owned(), "m2".to_owned()),
        ]
    );
    for floor in [0, -1] {
        let asks = manual_recovery(&seat, &store, floor);
        assert_eq!(asks.len(), 2);
        assert!(
            asks.iter()
                .all(|output| matches!(output, Output::Resend { .. }))
        );
    }
    Ok(())
}
