use super::*;
use crate::text_search::{Case, Kind};
use std::path::PathBuf;

use natizap_protocol::{
    CallDetails, CallOutcome, ContentKind, Extra, HdThumbnail, LinkPreview, Poll,
};

fn message(chat: &str, id: &str, sent_at: i64, text: &str) -> Message {
    Message {
        chat: ChatId::new(chat),
        id: id.into(),
        from_me: false,
        sender: None,
        author: None,
        sent_at,
        kind: ContentKind::Text,
        text: Some(text.into()),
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

fn texts(messages: &[Message]) -> Vec<Option<&str>> {
    messages.iter().map(|m| m.text.as_deref()).collect()
}

#[test]
fn returns_the_newest_messages_of_every_address_oldest_first() -> rusqlite::Result<()> {
    let mut store = MessageStore::in_memory()?;
    store.apply(&[
        MessageChange::Received(message("1@lid", "a", 10, "old")),
        MessageChange::Received(message("1@s.whatsapp.net", "b", 20, "middle")),
        MessageChange::Received(message("1@lid", "c", 30, "new")),
        MessageChange::Received(message("2@lid", "d", 40, "other chat")),
    ])?;

    let chats = [ChatId::new("1@lid"), ChatId::new("1@s.whatsapp.net")];
    assert_eq!(
        texts(&store.latest(&chats, 2)?),
        [Some("middle"), Some("new")]
    );
    Ok(())
}

#[test]
fn a_received_group_message_files_and_its_alias_copy_merges() -> rusqlite::Result<()> {
    // Regression: merge_elsewhere passed four parameters to a
    // three-placeholder query, so every received message was
    // dropped ("Wrong number of parameters... Got 4, needed 3")
    // and each drop rebuilt the search index, leaving chats
    // opening blank behind the rebuilds.
    let mut store = MessageStore::in_memory()?;
    store.apply(&[MessageChange::Received(message(
        "120363@g.us",
        "a",
        10,
        "group hello",
    ))])?;
    store.apply(&[
        MessageChange::Received(message("1@lid", "b", 20, "alias hello")),
        MessageChange::Received(message("1@s.whatsapp.net", "b", 20, "alias hello")),
    ])?;

    let group = store.latest(&[ChatId::new("120363@g.us")], 10)?;
    assert_eq!(texts(&group), [Some("group hello")]);
    let chats = [ChatId::new("1@lid"), ChatId::new("1@s.whatsapp.net")];
    assert_eq!(texts(&store.latest(&chats, 10)?), [Some("alias hello")]);
    Ok(())
}

#[test]
fn pages_back_through_a_chat_before_a_given_time() -> rusqlite::Result<()> {
    let mut store = MessageStore::in_memory()?;
    store.apply(&[
        MessageChange::Received(message("1@lid", "a", 10, "first")),
        MessageChange::Received(message("1@lid", "b", 20, "second")),
        MessageChange::Received(message("1@lid", "c", 30, "third")),
    ])?;

    let chats = [ChatId::new("1@lid")];
    assert_eq!(
        texts(&store.history(&chats, Some(30), 1)?),
        [Some("second")]
    );
    assert_eq!(
        texts(&store.history(&chats, None, 10)?),
        [Some("first"), Some("second"), Some("third")]
    );
    Ok(())
}

#[test]
fn keeps_the_first_copy_and_applies_edits_and_deletions() -> rusqlite::Result<()> {
    let mut store = MessageStore::in_memory()?;
    let chat = ChatId::new("1@lid");
    store.apply(&[
        MessageChange::Received(message("1@lid", "a", 10, "hello")),
        MessageChange::Received(message("1@lid", "a", 10, "duplicate")),
        MessageChange::Edited {
            chat: chat.clone(),
            id: "a".into(),
            text: Some("hi".into()),
        },
        MessageChange::Received(message("1@lid", "b", 20, "oops")),
        MessageChange::Deleted {
            chat: chat.clone(),
            id: "b".into(),
        },
    ])?;

    let messages = store.latest(&[chat], 10)?;
    assert_eq!(texts(&messages), [Some("hi"), None]);
    assert!(messages[0].edited && messages[1].deleted);
    Ok(())
}

#[test]
fn receipts_only_move_a_sent_message_forward() -> rusqlite::Result<()> {
    let mut store = MessageStore::in_memory()?;
    let chat = ChatId::new("1@lid");
    let mut sent = message("1@lid", "a", 10, "hi");
    sent.from_me = true;
    store.apply(&[MessageChange::Received(sent)])?;

    let progressed = |delivery| MessageChange::Progressed {
        chat: ChatId::new("1@lid"),
        ids: vec!["a".into()],
        delivery,
        by: ChatId::new("1@lid"),
        at: 100,
    };
    store.apply(&[progressed(Delivery::Read), progressed(Delivery::Delivered)])?;

    let delivery = store.latest(std::slice::from_ref(&chat), 1)?[0].delivery;
    assert_eq!(delivery, Delivery::Read);
    Ok(())
}

#[test]
fn keeps_one_reaction_per_person_and_drops_retracted_ones() -> rusqlite::Result<()> {
    let mut store = MessageStore::in_memory()?;
    let chat = ChatId::new("1@g.us");
    let react = |reactor: Option<&str>, emoji: Option<&str>| MessageChange::Reacted {
        chat: chat.clone(),
        message_id: "a".into(),
        reactor: reactor.map(ChatId::new),
        emoji: emoji.map(str::to_owned),
    };
    store.apply(&[
        MessageChange::Received(message("1@g.us", "a", 10, "hi")),
        react(Some("2@lid"), Some("👍")),
        react(Some("2@lid"), Some("❤️")),
        react(None, Some("😂")),
        react(Some("3@lid"), Some("😮")),
        react(Some("3@lid"), None),
    ])?;

    let messages = store.latest(std::slice::from_ref(&chat), 10)?;
    let mut reactions = store.reactions(&messages)?.remove("a").unwrap_or_default();
    reactions.sort_by(|a, b| a.emoji.cmp(&b.emoji));
    let summary: Vec<(&str, bool)> = reactions
        .iter()
        .map(|r| (r.emoji.as_str(), r.mine))
        .collect();
    assert_eq!(summary, [("❤️", false), ("😂", true)]);
    Ok(())
}

#[test]
fn keeps_the_link_a_file_was_uploaded_again_to() -> rusqlite::Result<()> {
    let mut store = MessageStore::in_memory()?;
    let chat = ChatId::new("1@lid");
    let mut sticker = message("1@lid", "s", 10, "");
    sticker.kind = ContentKind::Sticker;
    sticker.media = Some(Media {
        direct_path: "/v/old?oe=5F000000".into(),
        media_key: vec![1],
        ..Media::default()
    });
    store.apply(&[MessageChange::Received(sticker)])?;
    store.apply(&[MessageChange::MediaSaved {
        message_id: "s".into(),
        file: PathBuf::from("/tmp/s.webp"),
        direct_path: Some("/v/fresh".into()),
    }])?;

    let stored = store.latest(std::slice::from_ref(&chat), 1)?.remove(0);
    assert_eq!(
        stored.media.map(|media| media.direct_path).as_deref(),
        Some("/v/fresh")
    );
    assert_eq!(stored.media_file, Some(PathBuf::from("/tmp/s.webp")));
    Ok(())
}

#[test]
fn keeps_media_details_and_where_the_file_was_saved() -> rusqlite::Result<()> {
    let mut store = MessageStore::in_memory()?;
    let chat = ChatId::new("1@lid");
    let mut photo = message("1@lid", "p", 10, "beach");
    photo.kind = ContentKind::Photo;
    photo.media = Some(Media {
        width: Some(800),
        thumbnail: Some(vec![0xff, 0xd8]),
        waveform: Some(vec![0, 50, 100]),
        hd_thumbnail: Some(HdThumbnail {
            direct_path: "/v/1-thumb".into(),
            sha256: vec![2],
            enc_sha256: vec![3],
        }),
        direct_path: "/v/1".into(),
        media_key: vec![1],
        size: Some(5_000_000_000),
        ..Media::default()
    });
    store.apply(&[MessageChange::Received(photo.clone())])?;
    store.apply(&[MessageChange::MediaSaved {
        message_id: "p".into(),
        file: PathBuf::from("/tmp/p.jpg"),
        direct_path: None,
    }])?;
    store.apply(&[MessageChange::PosterSaved {
        message_id: "p".into(),
        file: PathBuf::from("/tmp/p-poster.jpg"),
    }])?;

    let stored = store.latest(std::slice::from_ref(&chat), 1)?.remove(0);
    assert_eq!(stored.media, photo.media);
    assert_eq!(stored.media_file, Some(PathBuf::from("/tmp/p.jpg")));
    assert_eq!(
        stored.media_poster,
        Some(PathBuf::from("/tmp/p-poster.jpg"))
    );
    Ok(())
}

#[test]
fn a_sent_message_takes_its_real_id_once_accepted() -> rusqlite::Result<()> {
    let mut store = MessageStore::in_memory()?;
    let chat = ChatId::new("1@lid");
    let mut outgoing = message("1@lid", "local-1", 10, "hey");
    outgoing.from_me = true;
    outgoing.delivery = Delivery::Sending;
    store.apply(&[MessageChange::Sending(outgoing)])?;
    store.apply(&[MessageChange::Accepted {
        chat: chat.clone(),
        local_id: "local-1".into(),
        id: "3EB0".into(),
        media: None,
        secret: None,
    }])?;

    let messages = store.latest(std::slice::from_ref(&chat), 10)?;
    assert_eq!(
        (messages[0].id.as_str(), messages[0].delivery),
        ("3EB0", Delivery::Sent)
    );
    assert_eq!(store.latest_incoming(&[chat], 5)?, []);
    Ok(())
}

#[test]
fn an_echo_under_the_alias_does_not_block_acceptance() -> rusqlite::Result<()> {
    // Sent to the LID, echoed back filed under the phone address
    // with the real id, then Accepted renames the local row: one
    // row, sent, under either address — never a key clash that
    // fails the batch and leaves the bubble unsettled.
    let mut store = MessageStore::in_memory()?;
    let mut outgoing = message("1@lid", "local-9", 10, "hey");
    outgoing.from_me = true;
    outgoing.delivery = Delivery::Sending;
    store.apply(&[MessageChange::Sending(outgoing)])?;
    let mut echo = message("1@s.whatsapp.net", "3EB9", 10, "hey");
    echo.from_me = true;
    store.apply(&[MessageChange::Received(echo)])?;
    store.apply(&[MessageChange::Accepted {
        chat: ChatId::new("1@lid"),
        local_id: "local-9".into(),
        id: "3EB9".into(),
        media: None,
        secret: None,
    }])?;
    let both = [ChatId::new("1@lid"), ChatId::new("1@s.whatsapp.net")];
    let messages = store.latest(&both, 10)?;
    assert_eq!(messages.len(), 1);
    assert_eq!(
        (messages[0].id.as_str(), messages[0].delivery),
        ("3EB9", Delivery::Sent)
    );
    Ok(())
}

#[test]
fn a_server_nack_turns_the_sent_bubble_failed_whenever_it_lands() -> rusqlite::Result<()> {
    // The send answers Ok on transport write, before the server's
    // ack: a group stanza nacked 479 stood sent and never arrived.
    // The nack names the real id and can land before acceptance
    // renames the local row onto it, or after; either way the row
    // settles failed, never sent.
    for nack_first in [true, false] {
        let mut store = MessageStore::in_memory()?;
        let group = ChatId::new("120363000000000000@g.us");
        let mut outgoing = message(group.as_str(), "local-7", 10, "hey");
        outgoing.from_me = true;
        outgoing.delivery = Delivery::Sending;
        store.apply(&[MessageChange::Sending(outgoing)])?;
        let nacked = MessageChange::Nacked {
            chat: group.clone(),
            id: "3EB7".into(),
            code: "479".into(),
        };
        let accepted = MessageChange::Accepted {
            chat: group.clone(),
            local_id: "local-7".into(),
            id: "3EB7".into(),
            media: None,
            secret: None,
        };
        if nack_first {
            store.apply(&[nacked, accepted])?;
        } else {
            store.apply(&[accepted, nacked])?;
        }
        let messages = store.latest(std::slice::from_ref(&group), 10)?;
        assert_eq!(messages.len(), 1, "nack_first={nack_first}");
        assert_eq!(
            (messages[0].id.as_str(), messages[0].delivery),
            ("3EB7", Delivery::Failed),
            "nack_first={nack_first}"
        );
    }
    Ok(())
}

#[test]
fn a_sent_file_records_where_it_was_uploaded() -> rusqlite::Result<()> {
    let mut store = MessageStore::in_memory()?;
    let chat = ChatId::new("1@lid");
    let mut outgoing = message("1@lid", "local-2", 10, "");
    outgoing.from_me = true;
    outgoing.kind = ContentKind::Photo;
    outgoing.delivery = Delivery::Sending;
    outgoing.media = Some(Media {
        width: Some(400),
        thumbnail: Some(vec![0xff, 0xd8]),
        ..Media::default()
    });
    store.apply(&[MessageChange::Sending(outgoing)])?;
    let uploaded = Media {
        direct_path: "/v/up".into(),
        media_key: vec![9],
        file_sha256: vec![8],
        file_enc_sha256: vec![7],
        size: Some(1234),
        ..Media::default()
    };
    store.apply(&[MessageChange::Accepted {
        chat: chat.clone(),
        local_id: "local-2".into(),
        id: "3EB1".into(),
        media: Some(uploaded),
        secret: None,
    }])?;

    let stored = store.latest(std::slice::from_ref(&chat), 1)?.remove(0);
    let media = stored.media.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    assert_eq!(
        (
            media.direct_path.as_str(),
            media.media_key,
            media.size,
            media.width
        ),
        ("/v/up", vec![9], Some(1234), Some(400))
    );
    Ok(())
}

fn pin_change(chat: &str, id: &str, until: Option<i64>, at: i64) -> MessageChange {
    MessageChange::Pinned {
        chat: ChatId::new(chat),
        message_id: id.into(),
        until,
        at,
        by_me: true,
        actor: None,
    }
}

#[test]
fn shows_every_pin_newest_first_until_it_runs_out_or_is_undone() -> rusqlite::Result<()> {
    let mut store = MessageStore::in_memory()?;
    let chat = ChatId::new("1@lid");
    store.apply(&[
        MessageChange::Received(message("1@lid", "a", 10, "plan")),
        MessageChange::Received(message("1@lid", "b", 20, "list")),
    ])?;
    let pinned_ids = |store: &MessageStore, now| {
        store
            .pinned_messages(std::slice::from_ref(&chat), now)
            .map(|pinned| {
                pinned
                    .iter()
                    .map(|message| message.id.clone())
                    .collect::<Vec<_>>()
            })
    };
    // Two pins at once: the newer pin first, though it runs out
    // sooner — the order the bar cycles them in.
    store.apply(&[pin_change("1@lid", "a", Some(1_000), 100)])?;
    store.apply(&[pin_change("1@lid", "b", Some(900), 200)])?;
    assert_eq!(pinned_ids(&store, 500)?, ["b", "a"]);
    // Each runs out on its own; the other stays.
    assert_eq!(pinned_ids(&store, 950)?, ["a"]);
    assert_eq!(pinned_ids(&store, 1_500)?, Vec::<String>::new());
    // Unpinning one leaves the other standing.
    store.apply(&[pin_change("1@lid", "b", None, 300)])?;
    assert_eq!(pinned_ids(&store, 500)?, ["a"]);
    // A stale replay of the pin b already lost changes nothing.
    store.apply(&[pin_change("1@lid", "b", Some(900), 200)])?;
    assert_eq!(pinned_ids(&store, 500)?, ["a"]);
    Ok(())
}

#[test]
fn a_pin_that_arrives_before_its_message_reaches_it() -> rusqlite::Result<()> {
    let mut store = MessageStore::in_memory()?;
    let chat = ChatId::new("1@lid");
    store.apply(&[pin_change("1@lid", "a", Some(1_000), 100)])?;
    store.apply(&[MessageChange::Received(message("1@lid", "a", 10, "plan"))])?;
    let pinned = store.pinned_messages(std::slice::from_ref(&chat), 500)?;
    assert_eq!(pinned.len(), 1);
    assert!(store.latest(std::slice::from_ref(&chat), 1)?[0].is_pinned(500));
    Ok(())
}

#[test]
fn a_pin_leaves_one_system_entry_however_often_it_is_heard() -> rusqlite::Result<()> {
    let mut store = MessageStore::in_memory()?;
    let chat = ChatId::new("1@lid");
    store.apply(&[MessageChange::Received(message("1@lid", "a", 10, "plan"))])?;
    store.apply(&[pin_change("1@lid", "a", Some(1_000), 100)])?;
    // This computer's own pin echoed back a minute later, and a
    // history replay of the same pin: still one entry.
    store.apply(&[pin_change("1@lid", "a", Some(1_000), 160)])?;
    store.apply(&[pin_change("1@lid", "a", Some(1_000), 100)])?;
    let notices = store.pin_notices(std::slice::from_ref(&chat), 0)?;
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].message_id, "a");
    assert!(notices[0].pinned && notices[0].by_me);
    assert_eq!(notices[0].target_sent_at, Some(10));
    // The unpin leaves its own entry after it.
    store.apply(&[pin_change("1@lid", "a", None, 400)])?;
    let notices = store.pin_notices(std::slice::from_ref(&chat), 0)?;
    assert_eq!(notices.len(), 2);
    assert!(!notices[1].pinned);
    // Entries older than the window shown wait outside it.
    assert_eq!(
        store.pin_notices(std::slice::from_ref(&chat), 200)?.len(),
        1
    );
    Ok(())
}

#[test]
fn counts_a_chats_media_and_starred_messages() -> rusqlite::Result<()> {
    let mut store = MessageStore::in_memory()?;
    let chat = ChatId::new("1@lid");
    let mut photo = message("1@lid", "p", 10, "");
    photo.kind = ContentKind::Photo;
    let mut video = message("1@lid", "v", 20, "");
    video.kind = ContentKind::Video;
    let mut document = message("1@lid", "d", 30, "");
    document.kind = ContentKind::Document;
    store.apply(&[
        MessageChange::Received(photo),
        MessageChange::Received(video),
        MessageChange::Received(document),
        MessageChange::Received(message("1@lid", "t", 40, "hi")),
        MessageChange::Starred {
            message_id: "t".into(),
            starred: true,
        },
    ])?;
    let (count, recent) = store.media(std::slice::from_ref(&chat), 4)?;
    let ids: Vec<&str> = recent.iter().map(|message| message.id.as_str()).collect();
    assert_eq!((count, ids), (3, vec!["v", "p"]));
    assert_eq!(store.starred_count(std::slice::from_ref(&chat))?, 1);
    Ok(())
}

#[test]
fn keeps_which_messages_are_starred() -> rusqlite::Result<()> {
    let mut store = MessageStore::in_memory()?;
    let chat = ChatId::new("1@lid");
    store.apply(&[MessageChange::Received(message("1@lid", "a", 10, "keep"))])?;
    store.apply(&[MessageChange::Starred {
        message_id: "a".into(),
        starred: true,
    }])?;
    assert!(store.latest(std::slice::from_ref(&chat), 1)?[0].starred);
    store.apply(&[MessageChange::Starred {
        message_id: "a".into(),
        starred: false,
    }])?;
    assert!(!store.latest(std::slice::from_ref(&chat), 1)?[0].starred);
    Ok(())
}

#[test]
fn a_local_note_stays_searches_and_deletes() -> rusqlite::Result<()> {
    let mut store = MessageStore::in_memory()?;
    let chat = ChatId::new("1@lid");
    let mut document = message("1@lid", "d", 10, "");
    document.kind = ContentKind::Document;
    store.apply(&[MessageChange::Received(document.clone())])?;
    store.apply(&[MessageChange::LocalNote {
        message_id: "d".into(),
        note: Some("Site T0053 checked".into()),
    }])?;
    // A resent copy of the message does not wipe the note.
    store.apply(&[MessageChange::Received(document)])?;
    assert_eq!(
        store.latest(std::slice::from_ref(&chat), 1)?[0]
            .local_note
            .as_deref(),
        Some("Site T0053 checked")
    );
    assert_eq!(
        store.search(None, "t0053", Case::Insensitive, Kind::Any, 10)?[0].id,
        "d"
    );
    // Notes filter (fix463): the note's words in any order find
    // it; a word only in the message text does not.
    assert_eq!(
        store.search(None, "checked site", Case::Insensitive, Kind::Notes, 10)?[0].id,
        "d"
    );
    store.apply(&[MessageChange::Received(message(
        "1@lid",
        "plain",
        20,
        "checked site in text",
    ))])?;
    let notes = store.search(None, "checked site", Case::Insensitive, Kind::Notes, 10)?;
    assert_eq!(
        notes.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["d"],
        "text-only hits stay out of Notes"
    );
    store.apply(&[MessageChange::LocalNote {
        message_id: "d".into(),
        note: None,
    }])?;
    assert!(
        store.latest(std::slice::from_ref(&chat), 1)?[0]
            .local_note
            .is_none()
    );
    Ok(())
}

#[test]
fn a_resent_copy_fills_in_the_media_the_first_lacked() -> rusqlite::Result<()> {
    let mut store = MessageStore::in_memory()?;
    let chat = ChatId::new("1@lid");
    let mut bare = message("1@lid", "s", 10, "first");
    bare.kind = ContentKind::Sticker;
    bare.text = None;
    let mut resent = bare.clone();
    resent.text = Some("second".into());
    resent.media = Some(Media {
        direct_path: "/v/sticker".into(),
        media_key: vec![4],
        ..Media::default()
    });
    store.apply(&[MessageChange::Received(bare)])?;
    store.apply(&[MessageChange::Received(resent)])?;

    let stored = store.latest(std::slice::from_ref(&chat), 1)?.remove(0);
    assert_eq!(stored.text, None);
    assert_eq!(
        stored.media.map(|media| media.direct_path),
        Some("/v/sticker".to_owned())
    );
    Ok(())
}

#[test]
fn a_resent_copy_fills_in_the_link_preview_the_first_lacked() -> rusqlite::Result<()> {
    let mut store = MessageStore::in_memory()?;
    let chat = ChatId::new("1@lid");
    let preview = LinkPreview {
        url: Some("https://natizap.dev".into()),
        title: Some("natizap".into()),
        description: Some("A WhatsApp client".into()),
        thumbnail: Some(vec![0xff, 0xd8]),
    };
    let mut with_preview = message("1@lid", "a", 10, "see https://natizap.dev");
    with_preview.link = Some(preview.clone());
    store.apply(&[
        MessageChange::Received(message("1@lid", "a", 10, "see https://natizap.dev")),
        MessageChange::Received(with_preview),
    ])?;

    let stored = store.library(std::slice::from_ref(&chat))?;
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].link, Some(preview));
    Ok(())
}

#[test]
fn counts_how_far_back_a_message_lies() -> rusqlite::Result<()> {
    let mut store = MessageStore::in_memory()?;
    store.apply(&[
        MessageChange::Received(message("1@lid", "a", 10, "old")),
        MessageChange::Received(message("1@s.whatsapp.net", "b", 20, "middle")),
        MessageChange::Received(message("1@lid", "c", 30, "new")),
        MessageChange::Received(message("2@lid", "d", 40, "other chat")),
    ])?;
    let chats = [ChatId::new("1@lid"), ChatId::new("1@s.whatsapp.net")];
    assert_eq!(store.count_since(&chats, 20)?, 2);
    assert_eq!(store.count_since(&chats, 0)?, 3);
    Ok(())
}

#[test]
fn keeps_each_voters_latest_vote_on_a_poll() -> rusqlite::Result<()> {
    let mut store = MessageStore::in_memory()?;
    let mut poll = message("1@g.us", "poll", 10, "");
    poll.kind = ContentKind::Poll;
    poll.extra = Some(Extra::Poll(Poll {
        question: "Lunch?".into(),
        options: vec!["Pizza".into(), "Sushi".into()],
        multiple: false,
    }));
    poll.secret = Some(vec![7; 32]);
    let vote = |voter: Option<&str>, options: &[&str], cast_at| MessageChange::Voted {
        poll_id: "poll".into(),
        voter: voter.map(ChatId::new),
        options: options.iter().map(|&option| option.to_owned()).collect(),
        cast_at,
    };
    store.apply(&[
        MessageChange::Received(poll.clone()),
        vote(Some("2@lid"), &["Pizza"], 100),
        vote(Some("2@lid"), &["Sushi"], 200),
        // Delivered late: older than the vote it would replace.
        vote(Some("2@lid"), &["Pizza"], 150),
        vote(Some("3@lid"), &["Pizza"], 100),
        vote(Some("3@lid"), &[], 300),
        vote(None, &["Sushi"], 100),
    ])?;

    let mut votes = store.votes(&[poll])?.remove("poll").unwrap_or_default();
    votes.sort_by_key(Vote::mine);
    assert_eq!(
        votes,
        [
            Vote {
                options: vec!["Sushi".into()],
                voter: Some(ChatId::new("2@lid")),
            },
            Vote {
                options: vec!["Sushi".into()],
                voter: None,
            },
        ]
    );
    Ok(())
}

fn ids(messages: &[Message]) -> Vec<&str> {
    messages.iter().map(|m| m.id.as_str()).collect()
}

#[test]
fn finds_text_mid_word_newest_first_in_one_chat_or_all() -> rusqlite::Result<()> {
    let mut store = MessageStore::in_memory()?;
    store.apply(&[
        MessageChange::Received(message("1@lid", "a", 10, "Finalizamos seu atendimento")),
        MessageChange::Received(message("1@lid", "b", 20, "quero ATENDIMENTO agora")),
        MessageChange::Received(message("2@lid", "c", 30, "outro atendimento")),
        MessageChange::Received(message("status@broadcast", "s", 40, "atendimento")),
        MessageChange::Received(message("1@lid", "d", 50, "nada a ver")),
    ])?;
    let one = [ChatId::new("1@lid")];
    assert_eq!(
        ids(&store.search(Some(&one), "tendim", Case::Insensitive, Kind::Any, 10)?),
        ["b", "a"]
    );
    assert_eq!(
        ids(&store.search(None, "atendimento", Case::Insensitive, Kind::Any, 10)?),
        ["c", "b", "a"]
    );
    assert_eq!(
        ids(&store.search(None, "atendimento", Case::Insensitive, Kind::Any, 2)?),
        ["c", "b"]
    );
    Ok(())
}

#[test]
fn tells_capitals_apart_only_when_asked() -> rusqlite::Result<()> {
    let mut store = MessageStore::in_memory()?;
    store.apply(&[
        MessageChange::Received(message("1@lid", "a", 10, "Ação marcada")),
        MessageChange::Received(message("1@lid", "b", 20, "AÇÃO MARCADA")),
    ])?;
    assert_eq!(
        ids(&store.search(None, "ação", Case::Insensitive, Kind::Any, 10)?),
        ["b", "a"]
    );
    assert_eq!(
        ids(&store.search(None, "Ação", Case::Sensitive, Kind::Any, 10)?),
        ["a"]
    );
    // Shorter than the index reads, still folded beyond ASCII.
    assert_eq!(
        ids(&store.search(None, "çã", Case::Insensitive, Kind::Any, 10)?),
        ["b", "a"]
    );
    assert_eq!(
        ids(&store.search(None, "ÇÃ", Case::Sensitive, Kind::Any, 10)?),
        ["b"]
    );
    Ok(())
}

#[test]
fn forgets_old_text_once_edited_or_deleted() -> rusqlite::Result<()> {
    let mut store = MessageStore::in_memory()?;
    let chat = ChatId::new("1@lid");
    store.apply(&[
        MessageChange::Received(message("1@lid", "a", 10, "primeira versão")),
        MessageChange::Received(message("1@lid", "b", 20, "vai sumir")),
        MessageChange::Received(message("1@lid", "c", 30, "vai sair do aparelho")),
        MessageChange::Edited {
            chat: chat.clone(),
            id: "a".into(),
            text: Some("segunda versão".into()),
        },
        MessageChange::Deleted {
            chat: chat.clone(),
            id: "b".into(),
        },
        MessageChange::Removed {
            chat,
            id: "c".into(),
        },
    ])?;
    assert_eq!(
        ids(&store.search(None, "primeira", Case::Insensitive, Kind::Any, 10)?),
        Vec::<&str>::new()
    );
    assert_eq!(
        ids(&store.search(None, "segunda", Case::Insensitive, Kind::Any, 10)?),
        ["a"]
    );
    assert_eq!(
        ids(&store.search(None, "vai", Case::Insensitive, Kind::Any, 10)?),
        Vec::<&str>::new()
    );
    assert_eq!(
        ids(&store.search(None, "   ", Case::Insensitive, Kind::Any, 10)?),
        Vec::<&str>::new()
    );
    Ok(())
}

#[test]
fn a_star_that_arrives_before_its_message_reaches_it() -> rusqlite::Result<()> {
    let mut store = MessageStore::in_memory()?;
    let chat = ChatId::new("5511@s.whatsapp.net");
    store.apply(&[MessageChange::Starred {
        message_id: "M1".into(),
        starred: true,
    }])?;
    store.apply(&[MessageChange::Received(message(
        chat.as_str(),
        "M1",
        1,
        "hi",
    ))])?;
    assert!(store.latest(std::slice::from_ref(&chat), 1)?[0].starred);
    Ok(())
}

#[test]
fn clearing_a_chat_keeps_its_starred_messages_and_deleting_it_does_not() -> rusqlite::Result<()> {
    let mut store = MessageStore::in_memory()?;
    let chat = ChatId::new("1@lid");
    store.apply(&[
        MessageChange::Received(message("1@lid", "a", 10, "plain")),
        MessageChange::Received(message("1@lid", "b", 20, "starred")),
        MessageChange::Received(message("2@lid", "c", 30, "other chat")),
        MessageChange::Starred {
            message_id: "b".into(),
            starred: true,
        },
    ])?;

    store.apply(&[MessageChange::Forgotten {
        chat: chat.clone(),
        keep_starred: true,
    }])?;
    assert_eq!(
        texts(&store.latest(std::slice::from_ref(&chat), 10)?),
        [Some("starred")]
    );

    store.apply(&[MessageChange::Forgotten {
        chat: chat.clone(),
        keep_starred: false,
    }])?;
    assert_eq!(store.latest(std::slice::from_ref(&chat), 10)?.len(), 0);
    assert_eq!(
        texts(&store.latest(&[ChatId::new("2@lid")], 10)?),
        [Some("other chat")]
    );
    Ok(())
}

#[test]
fn a_new_store_opened_twice_at_once_migrates_once() {
    let dir = std::env::temp_dir().join(format!("natizap-store-race-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap_or_default();
    let path = dir.join("messages.db");
    // As the log and its backlog do on a first run.
    let openings: Vec<_> = (0..4)
        .map(|_| {
            let path = path.clone();
            std::thread::spawn(move || MessageStore::open(&path).map(drop))
        })
        .collect();
    for opening in openings {
        let opened = opening.join().map_err(|_| "a thread panicked");
        assert!(matches!(opened, Ok(Ok(()))), "{opened:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn call_lengths_filed_in_milliseconds_become_seconds() -> rusqlite::Result<()> {
    let connection = Connection::open_in_memory()?;
    // The store as it was just before the repair.
    let repair = MIGRATIONS
        .iter()
        .position(|migration| migration.contains("'call' || char(9)"))
        .unwrap_or(MIGRATIONS.len());
    for migration in &MIGRATIONS[..repair] {
        connection.execute_batch(migration)?;
    }
    connection.execute_batch(&format!("PRAGMA user_version = {repair};"))?;
    connection.execute_batch(
        "INSERT INTO messages (chat, id, from_me, sent_at, kind, edited, deleted, delivery, extra)
         VALUES ('1@lid', 'rang', 0, 20, 'voice_call', 0, 0, 'sent',
                 'call' || char(9) || '1' || char(9) || 'answered' || char(9) || '1798038'),
                ('1@lid', 'made', 1, 10, 'voice_call', 0, 0, 'sent',
                 'call' || char(9) || '0' || char(9) || 'answered' || char(9) || '346');",
    )?;
    let store = MessageStore::init(connection)?;
    let extra = |id: &str| -> rusqlite::Result<String> {
        store
            .connection
            .query_row("SELECT extra FROM messages WHERE id = ?1", [id], |row| {
                row.get(0)
            })
    };
    assert_eq!(extra("rang")?, "call\t1\tanswered\t1798");
    assert_eq!(extra("made")?, "call\t0\tanswered\t346");
    Ok(())
}

#[test]
fn finds_a_document_by_its_file_name_and_narrows_by_kind() -> rusqlite::Result<()> {
    let mut store = MessageStore::in_memory()?;
    let mut document = message("1@lid", "doc", 10, "");
    document.text = None;
    document.kind = ContentKind::Document;
    document.media = Some(Media {
        file_name: Some("boleto-novembro.pdf".into()),
        ..Media::default()
    });
    let said = message("1@lid", "said", 20, "o boleto chegou");
    let link = message("1@lid", "link", 30, "veja https://boleto.example");
    store.apply(&[
        MessageChange::Received(document),
        MessageChange::Received(said),
        MessageChange::Received(link),
    ])?;
    let found = |kind| -> rusqlite::Result<Vec<String>> {
        Ok(store
            .search(None, "boleto", Case::Insensitive, kind, 10)?
            .into_iter()
            .map(|message| message.id)
            .collect())
    };
    assert_eq!(found(Kind::Any)?, ["link", "said", "doc"]);
    assert_eq!(found(Kind::Documents)?, ["doc"]);
    assert_eq!(found(Kind::Links)?, ["link"]);
    Ok(())
}

#[test]
fn keeps_a_video_note_round() -> rusqlite::Result<()> {
    let mut store = MessageStore::in_memory()?;
    let mut note = message("a@s.whatsapp.net", "note", 10, "");
    note.kind = ContentKind::Video;
    note.media = Some(Media {
        round: true,
        direct_path: "/v/note".into(),
        ..Media::default()
    });
    store.apply(&[MessageChange::Received(note)])?;
    let kept = store.latest(&[ChatId::new("a@s.whatsapp.net")], 1)?;
    assert!(kept[0].media.as_ref().is_some_and(|media| media.round));
    Ok(())
}

#[test]
fn owner_migrations_append_and_claim_guards_history() -> rusqlite::Result<()> {
    // No batch6 reserved `into` column, ever: the translations
    // table that exists names it `into_lang`.
    assert!(!MIGRATIONS.iter().any(|m| m.contains(" into ")));
    assert!(MIGRATIONS.iter().any(|m| m.contains("into_lang")));
    let mut store = MessageStore::in_memory()?;
    let chat = ChatId::new("1@lid");
    store.apply(&[MessageChange::Received(message("1@lid", "a", 10, "hi"))])?;
    // Legacy unnamed non-empty store: pairing claims only via backup+clear.
    let claim = store.claim_owner("111@s.whatsapp.net", false, |s| {
        let dir = std::env::temp_dir().join(format!("natizap-p1a-{}", std::process::id()));
        std::fs::create_dir_all(&dir)
            .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
        let backup = dir.join("backup.db");
        let _ = std::fs::remove_file(&backup);
        s.backup_to(&backup)?;
        // Backup holds the row before clear.
        let kept = MessageStore::open_readonly(&backup)?;
        assert_eq!(kept.latest(std::slice::from_ref(&chat), 10)?.len(), 1);
        Ok(backup)
    })?;
    assert!(matches!(
        claim,
        super::OwnerClaim::Claimed { cleared: Some(_) }
    ));
    assert_eq!(store.latest(std::slice::from_ref(&chat), 10)?.len(), 0);
    assert_eq!(store.owner_jid()?.as_deref(), Some("111@s.whatsapp.net"));
    // Same-account relink keeps everything, no backup taken.
    store.apply(&[MessageChange::Received(message("1@lid", "b", 20, "again"))])?;
    let claim = store.claim_owner("111@s.whatsapp.net", false, |_| {
        panic!("same account must not back up or clear")
    })?;
    assert!(matches!(
        claim,
        super::OwnerClaim::Claimed { cleared: None }
    ));
    assert_eq!(store.latest(std::slice::from_ref(&chat), 10)?.len(), 1);
    // Failed backup: rows + old owner kept, claim blocked for retry.
    let claim = store.claim_owner("222@s.whatsapp.net", false, |_| {
        Err(rusqlite::Error::InvalidQuery)
    })?;
    assert!(matches!(claim, super::OwnerClaim::Kept { .. }));
    assert_eq!(store.latest(std::slice::from_ref(&chat), 10)?.len(), 1);
    assert_eq!(store.owner_jid()?.as_deref(), Some("111@s.whatsapp.net"));
    assert_eq!(store.blocked_jid()?.as_deref(), Some("222@s.whatsapp.net"));
    // Seeding never names over a blocked claim.
    assert!(!store.seed_owner("222@s.whatsapp.net")?);
    // An explicit log out clears whoever links next — even the
    // same account — and takes no backup copy at all.
    let claim = store.claim_owner("111@s.whatsapp.net", true, |_| {
        panic!("an explicit log out makes no .bak copy")
    })?;
    assert!(matches!(
        claim,
        super::OwnerClaim::Claimed {
            cleared: Some(None)
        }
    ));
    assert_eq!(store.latest(std::slice::from_ref(&chat), 10)?.len(), 0);
    assert_eq!(store.owner_jid()?.as_deref(), Some("111@s.whatsapp.net"));
    Ok(())
}

#[test]
fn old_store_migrates_forward_keeping_rows() -> rusqlite::Result<()> {
    // Store at version before owner migrations, with a row: init
    // appends owner tables and keeps the row (never rebuilt).
    let connection = Connection::open_in_memory()?;
    let upto = MIGRATIONS
        .iter()
        .position(|migration| migration.contains("CREATE TABLE IF NOT EXISTS owner"))
        .unwrap_or(MIGRATIONS.len());
    for migration in &MIGRATIONS[..upto] {
        connection.execute_batch(migration)?;
    }
    connection.execute_batch(&format!("PRAGMA user_version = {upto};"))?;
    connection.execute_batch(
        "INSERT INTO messages (chat, id, from_me, sent_at, kind, edited, deleted, delivery, text)
         VALUES ('1@lid', 'old', 0, 10, 'Text', 0, 0, 'sent', 'kept');",
    )?;
    let store = MessageStore::init(connection)?;
    assert_eq!(store.latest(&[ChatId::new("1@lid")], 10)?.len(), 1);
    assert_eq!(store.owner_jid()?, None);
    Ok(())
}

#[test]
fn owner_table_already_exists_opens_and_keeps_rows() -> rusqlite::Result<()> {
    // Live bug: a differently numbered build created `owner`
    // while user_version still pointed before it, so init died
    // with "table owner already exists" and chats looked empty.
    let connection = Connection::open_in_memory()?;
    let upto = MIGRATIONS
        .iter()
        .position(|migration| migration.contains("CREATE TABLE IF NOT EXISTS owner"))
        .unwrap_or(MIGRATIONS.len());
    for migration in &MIGRATIONS[..upto] {
        connection.execute_batch(migration)?;
    }
    connection.execute_batch(
        "CREATE TABLE owner (jid TEXT PRIMARY KEY);
         INSERT INTO owner VALUES ('111@s.whatsapp.net');
         INSERT INTO messages (chat, id, from_me, sent_at, kind, edited, deleted, delivery, text)
         VALUES ('1@lid', 'old', 0, 10, 'Text', 0, 0, 'sent', 'kept');",
    )?;
    connection.execute_batch(&format!("PRAGMA user_version = {upto};"))?;
    let store = MessageStore::init(connection)?;
    assert_eq!(store.latest(&[ChatId::new("1@lid")], 10)?.len(), 1);
    assert_eq!(store.owner_jid()?.as_deref(), Some("111@s.whatsapp.net"));
    Ok(())
}

#[test]
fn deleting_for_everyone_removes_the_file_unless_a_forward_shares_it() -> rusqlite::Result<()> {
    let dir = std::env::temp_dir().join(format!("natizap-delete-everyone-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let shared = dir.join("shared.jpg");
    let own = dir.join("own.jpg");
    std::fs::write(&shared, b"shared").expect("shared file");
    std::fs::write(&own, b"own").expect("own file");

    let mut store = MessageStore::in_memory()?;
    let chat = ChatId::new("1@lid");
    let mut first = message("1@lid", "a", 10, "photo");
    first.kind = ContentKind::Photo;
    first.media_file = Some(shared.clone());
    let mut forward = message("1@lid", "b", 20, "photo");
    forward.kind = ContentKind::Photo;
    forward.media_file = Some(shared.clone());
    let mut second = message("1@lid", "c", 30, "photo");
    second.kind = ContentKind::Photo;
    second.media_file = Some(own.clone());
    store.apply(&[
        MessageChange::Received(first),
        MessageChange::Received(forward),
        MessageChange::Received(second),
    ])?;

    store.apply(&[MessageChange::Deleted {
        chat: chat.clone(),
        id: "a".into(),
    }])?;
    assert!(shared.exists(), "the forward still names the file");

    store.apply(&[MessageChange::Deleted {
        chat: chat.clone(),
        id: "c".into(),
    }])?;
    assert!(!own.exists(), "no live message names the file");

    let messages = store.latest(&[chat], 10)?;
    assert!(messages[0].deleted && messages[0].media_file.is_none());
    assert!(!messages[1].deleted && messages[1].media_file.is_some());
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn a_stored_note_never_shows_a_raw_address() {
    assert_eq!(note_name("123456789012345@lid"), "Unknown contact");
    assert!(note_name("5511999999999@s.whatsapp.net").starts_with('+'));
    assert_eq!(note_name("Saved Name"), "Saved Name");
}

#[test]
fn thumbnail_cleanup_keeps_recent_previews_and_clears_dead_ones() -> rusqlite::Result<()> {
    let mut store = MessageStore::in_memory()?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| i64::try_from(since.as_secs()).unwrap_or(0));
    let day = 24 * 60 * 60;
    let expired_link = format!("/v/t62/x.enc?oe={:x}", now - 60 * day);
    let live_link = format!("/v/t62/x.enc?oe={:x}", now + 60 * day);
    // A downloaded photo whose file is here: preview remade.
    let file = std::env::temp_dir().join(format!("yaya-thumb-{}", std::process::id()));
    std::fs::write(&file, [0]).unwrap();
    let rows: [(&str, &str, i64, i64, Option<String>, Option<String>); 5] = [
        // Downloaded photo, file here.
        (
            "a",
            "Photo",
            now - day,
            0,
            Some(file.to_string_lossy().into_owned()),
            None,
        ),
        // Old, never downloaded, link long expired.
        ("b", "Photo", now - 200 * day, 0, None, Some(expired_link)),
        // Recent, never downloaded, link still live: preview kept.
        ("c", "Photo", now - day, 0, None, Some(live_link)),
        // Old but link still live: preview kept.
        (
            "d",
            "Video",
            now - 200 * day,
            0,
            None,
            Some(format!("/v/t62/x.enc?oe={:x}", now + day)),
        ),
        // Deleted for everyone.
        ("e", "Photo", now - day, 1, None, None),
    ];
    for (id, kind, sent_at, deleted, media_file, direct_path) in rows {
        store.connection.execute(
            "INSERT INTO messages (chat, id, from_me, sent_at, kind, edited, \
             deleted, delivery, media_file, media_direct_path, media_thumbnail) \
             VALUES ('1@lid', ?1, 0, ?2, ?3, 0, ?4, 'sent', ?5, ?6, x'010203')",
            params![id, sent_at, kind, deleted, media_file, direct_path],
        )?;
    }
    store.connection.execute_batch("DELETE FROM thumb_trim;")?;
    trim_thumbnails(&mut store.connection)?;
    let kept: Vec<String> = {
        let mut statement = store
            .connection
            .prepare("SELECT id FROM messages WHERE media_thumbnail IS NOT NULL ORDER BY id")?;
        let kept = statement
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        kept
    };
    assert_eq!(kept, ["c", "d"]);
    let _ = std::fs::remove_file(&file);
    Ok(())
}

#[test]
fn undownloaded_media_pages_newest_first_and_skips_settled_rows() -> rusqlite::Result<()> {
    let mut store = MessageStore::in_memory()?;
    let photo = |id: &str, sent_at: i64| {
        let mut photo = message("1@lid", id, sent_at, "");
        photo.kind = ContentKind::Photo;
        photo.media = Some(Media {
            direct_path: format!("/v/{id}"),
            media_key: vec![1],
            ..Media::default()
        });
        photo
    };
    let mut downloaded = photo("done", 50);
    downloaded.media_file = Some(PathBuf::from("/tmp/done.jpg"));
    let mut deleted = photo("gone", 60);
    deleted.deleted = true;
    let mut view_once = photo("once", 70);
    view_once.view_once = Some(ViewOnce::Sealed);
    let mut status = photo("status", 90);
    status.chat = ChatId::new("status@broadcast");
    let mut channel = photo("channel", 95);
    channel.chat = ChatId::new("123@newsletter");
    store.apply(&[
        MessageChange::Received(status),
        MessageChange::Received(channel),
        MessageChange::Received(photo("old", 10)),
        MessageChange::Received(photo("new", 30)),
        MessageChange::Received(photo("mid", 20)),
        MessageChange::Received(downloaded),
        MessageChange::Received(deleted),
        MessageChange::Received(view_once),
        MessageChange::Received(message("1@lid", "text", 80, "hi")),
    ])?;

    assert_eq!(store.undownloaded_media_count()?, 3);
    let first = store.undownloaded_media(None, 2)?;
    assert_eq!(
        first.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["new", "mid"]
    );
    let cursor = (first[1].sent_at, first[1].id.clone());
    let rest = store.undownloaded_media(Some(&cursor), 2)?;
    assert_eq!(
        rest.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["old"]
    );

    // Gone for good and resting between retries: the scan never
    // offers either again until the rest is due; a landed file
    // clears both marks.
    store.apply(&[
        MessageChange::MediaGone {
            message_id: "new".into(),
        },
        MessageChange::MediaRest {
            message_id: "mid".into(),
            attempts: 2,
            next_at: i64::MAX,
        },
    ])?;
    assert_eq!(store.undownloaded_media_count()?, 1);
    assert!(store.media_gone_ids()?.contains("new"));
    assert_eq!(store.media_resting()?.get("mid"), Some(&(2, i64::MAX)));
    store.apply(&[MessageChange::MediaSaved {
        message_id: "new".into(),
        file: PathBuf::from("/tmp/new.jpg"),
        direct_path: None,
    }])?;
    assert!(!store.media_gone_ids()?.contains("new"));
    Ok(())
}

#[test]
fn one_refused_change_does_not_roll_back_the_batch() -> rusqlite::Result<()> {
    // A constraint the store refuses on one change used to roll
    // back the whole batch: the received message beside it never
    // filed (preview in the chat list, no bubble on the right)
    // and the acceptance beside it never settled (sent bubble on
    // its clock though delivered). The refused change is dropped
    // alone; the rest land.
    let mut store = MessageStore::in_memory()?;
    store.apply(&[MessageChange::Received(message(
        "1@lid",
        "dup",
        10,
        "first copy",
    ))])?;
    // Stand in for whatever constraint the live store refused:
    // the same message id under another chat cannot land.
    store
        .connection
        .execute_batch("CREATE UNIQUE INDEX test_unique_id ON messages (id)")?;
    let mut sending = message("1@lid", "local-1", 30, "mine");
    sending.from_me = true;
    sending.delivery = Delivery::Sending;
    store.apply(&[
        MessageChange::Received(message("2@lid", "dup", 20, "refused copy")),
        MessageChange::Received(message("1@lid", "good", 25, "received beside it")),
        MessageChange::Sending(sending),
        MessageChange::Accepted {
            chat: ChatId::new("1@lid"),
            local_id: "local-1".into(),
            id: "real-1".into(),
            media: None,
            secret: None,
        },
    ])?;

    let chats = [ChatId::new("1@lid"), ChatId::new("2@lid")];
    let kept = store.latest(&chats, 10)?;
    assert_eq!(
        texts(&kept),
        [Some("first copy"), Some("received beside it"), Some("mine")]
    );
    assert_eq!(kept[2].id, "real-1");
    assert_eq!(kept[2].delivery, Delivery::Sent);
    Ok(())
}

#[test]
fn a_recovered_sent_copy_settles_its_stale_local_row() -> rusqlite::Result<()> {
    // The rolled-back rounds: the local Sending row landed, its
    // Accepted and echo rolled back, and the bubble stood on its
    // clock. The phone's history, asked back on opening the
    // chat, files the real copy under the chat's other address:
    // one row stands, sent, and nothing is resent. A previous
    // same-text message a minute earlier is not the match.
    let mut store = MessageStore::in_memory()?;
    let mut earlier = message("1@lid", "3EB0", 9_940, "test");
    earlier.from_me = true;
    store.apply(&[MessageChange::Received(earlier)])?;
    let mut outgoing = message("1@lid", "local-1", 10_000, "test");
    outgoing.from_me = true;
    outgoing.delivery = Delivery::Sending;
    store.apply(&[MessageChange::Sending(outgoing)])?;
    let mut recovered = message("1@s.whatsapp.net", "3EB1", 10_000, "test");
    recovered.from_me = true;
    recovered.delivery = Delivery::Delivered;
    store.apply(&[MessageChange::Received(recovered)])?;

    let both = [ChatId::new("1@lid"), ChatId::new("1@s.whatsapp.net")];
    let messages = store.latest(&both, 10)?;
    assert_eq!(messages.len(), 2, "earlier copy plus recovered copy");
    assert_eq!(
        (messages[1].id.as_str(), messages[1].delivery),
        ("3EB1", Delivery::Delivered)
    );
    Ok(())
}

#[test]
fn a_live_echo_settles_the_local_row_and_acceptance_lands_on_it() -> rusqlite::Result<()> {
    // A live echo beating acceptance settles the local row at
    // once (no pair standing in some chats), and the Accepted
    // that follows lands delivery and secret on the real row
    // by id alone, here under the chat's other address.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_secs()).unwrap_or_default()
        });
    let mut store = MessageStore::in_memory()?;
    let mut outgoing = message("1@lid", "local-1", now, "hey");
    outgoing.from_me = true;
    outgoing.delivery = Delivery::Sending;
    store.apply(&[MessageChange::Sending(outgoing)])?;
    let mut echo = message("1@s.whatsapp.net", "3EB1", now + 2, "hey");
    echo.from_me = true;
    store.apply(&[MessageChange::Received(echo)])?;
    store.apply(&[MessageChange::Accepted {
        chat: ChatId::new("1@lid"),
        local_id: "local-1".into(),
        id: "3EB1".into(),
        media: None,
        secret: Some(vec![7, 8, 9]),
    }])?;
    let both = [ChatId::new("1@lid"), ChatId::new("1@s.whatsapp.net")];
    let messages = store.latest(&both, 10)?;
    assert_eq!(messages.len(), 1, "one row, not local plus echo");
    assert_eq!(
        (messages[0].id.as_str(), messages[0].delivery),
        ("3EB1", Delivery::Sent)
    );
    assert_eq!(messages[0].secret, Some(vec![7, 8, 9]));
    // A healed chat naming itself as its own alias repeats its
    // address in the reading list; each message still reads once.
    let repeated = [
        ChatId::new("1@s.whatsapp.net"),
        ChatId::new("1@s.whatsapp.net"),
        ChatId::new("1@lid"),
    ];
    assert_eq!(store.latest(&repeated, 10)?.len(), 1);
    Ok(())
}

#[test]
fn a_received_copy_under_the_alias_merges_its_file_into_one_row() -> rusqlite::Result<()> {
    // The same received photo filed under the LID and then the
    // phone address (history under one, index rebuild under
    // the other): one bubble, carrying the file and details
    // either copy brought — not two bubbles crowding the chat.
    let mut store = MessageStore::in_memory()?;
    let mut photo = message("1@lid", "p1", 10, "beach");
    photo.kind = ContentKind::Photo;
    photo.media = Some(Media {
        direct_path: "/v/1".into(),
        media_key: vec![1],
        ..Media::default()
    });
    store.apply(&[MessageChange::Received(photo)])?;
    let mut rebuilt = message("1@s.whatsapp.net", "p1", 10, "beach");
    rebuilt.kind = ContentKind::Photo;
    rebuilt.media = Some(Media {
        file_name: Some("beach.jpg".into()),
        size: Some(123),
        ..Media::default()
    });
    rebuilt.media_file = Some(PathBuf::from("/tmp/beach.jpg"));
    store.apply(&[MessageChange::Received(rebuilt)])?;

    let both = [ChatId::new("1@lid"), ChatId::new("1@s.whatsapp.net")];
    let messages = store.latest(&both, 10)?;
    assert_eq!(messages.len(), 1, "one row for both addresses");
    assert_eq!(
        messages[0].media_file,
        Some(PathBuf::from("/tmp/beach.jpg"))
    );
    let media = messages[0].media.as_ref().expect("media details");
    assert_eq!(media.direct_path, "/v/1");
    assert_eq!(media.file_name.as_deref(), Some("beach.jpg"));
    Ok(())
}

#[test]
fn a_legit_repeat_same_second_stands_beside_the_first() -> rusqlite::Result<()> {
    // "ok" sent twice in one second, both receipt-proven:
    // the second is its own message, not a twin to merge away.
    let mut store = MessageStore::in_memory()?;
    let chat = ChatId::new("1@lid");
    let mut first = message("1@lid", "a1", 10, "ok");
    first.from_me = true;
    first.delivery = Delivery::Read;
    store.apply(&[MessageChange::Received(first)])?;
    let mut second = message("1@lid", "a2", 10, "ok");
    second.from_me = true;
    second.delivery = Delivery::Read;
    store.apply(&[MessageChange::Received(second)])?;
    assert_eq!(store.latest(std::slice::from_ref(&chat), 10)?.len(), 2);

    // The accepted/echo pair still merges: standing row only
    // 'sent' (accepted, no receipt proof), echo under a
    // second id with the same words and second.
    let mut store = MessageStore::in_memory()?;
    let mut accepted = message("1@lid", "b1", 10, "ok");
    accepted.from_me = true;
    accepted.delivery = Delivery::Sent;
    store.apply(&[MessageChange::Received(accepted)])?;
    let mut echo = message("1@lid", "b2", 10, "ok");
    echo.from_me = true;
    echo.delivery = Delivery::Read;
    store.apply(&[MessageChange::Received(echo)])?;
    let messages = store.latest(std::slice::from_ref(&chat), 10)?;
    assert_eq!(messages.len(), 1, "accepted/echo pair merges");
    assert_eq!(messages[0].delivery, Delivery::Read);

    // A repeat still sending from this computer: its echo
    // settles the local row and stands, never twin-merged
    // into the earlier send.
    let mut store = MessageStore::in_memory()?;
    let mut first = message("1@lid", "c1", 10, "ok");
    first.from_me = true;
    first.delivery = Delivery::Sent;
    store.apply(&[MessageChange::Received(first)])?;
    let mut local = message("1@lid", "local-2", 10, "ok");
    local.from_me = true;
    local.delivery = Delivery::Sending;
    store.apply(&[MessageChange::Sending(local)])?;
    let mut echo = message("1@lid", "c2", 10, "ok");
    echo.from_me = true;
    store.apply(&[MessageChange::Received(echo)])?;
    let messages = store.latest(std::slice::from_ref(&chat), 10)?;
    assert_eq!(messages.len(), 2, "the repeat stands as its own row");
    Ok(())
}

#[test]
fn recovered_media_and_history_copy_show_one_bubble() -> rusqlite::Result<()> {
    // Boss's old chat: each recovered lost file doubled —
    // the index rebuild under the id the index recorded,
    // the phone's history under its own id, same media.
    let both = [ChatId::new("1@lid"), ChatId::new("1@s.whatsapp.net")];
    let history = |chat: &str, id: &str| {
        let mut photo = message(chat, id, 10, "beach");
        photo.kind = ContentKind::Photo;
        photo.media = Some(Media {
            direct_path: "/v/1".into(),
            media_key: vec![1],
            size: Some(123),
            ..Media::default()
        });
        photo
    };
    let rebuilt = |chat: &str, id: &str| {
        let mut photo = message(chat, id, 10, "beach");
        photo.kind = ContentKind::Photo;
        photo.media = Some(Media {
            file_name: Some("2026-12-01-beach.jpg".into()),
            size: Some(123),
            ..Media::default()
        });
        photo.media_file = Some(PathBuf::from("/tmp/beach.jpg"));
        photo
    };

    // History first, rebuild second: one bubble with the file.
    let mut store = MessageStore::in_memory()?;
    store.apply(&[MessageChange::Received(history("1@lid", "h1"))])?;
    store.apply(&[MessageChange::Received(rebuilt("1@lid", "r1"))])?;
    let messages = store.latest(&both, 10)?;
    assert_eq!(messages.len(), 1, "rebuild merges into history bubble");
    assert_eq!(
        messages[0].media_file,
        Some(PathBuf::from("/tmp/beach.jpg"))
    );

    // Rebuild first, history second: still one bubble.
    let mut store = MessageStore::in_memory()?;
    store.apply(&[MessageChange::Received(rebuilt("1@lid", "r1"))])?;
    store.apply(&[MessageChange::Received(history("1@lid", "h1"))])?;
    assert_eq!(
        store.latest(&both, 10)?.len(),
        1,
        "history merges into rebuild"
    );

    // Doubles already filed under the two addresses before
    // this collapse on reading — opening or recovering the
    // chat shows one bubble, with file and history details.
    let mut store = MessageStore::in_memory()?;
    store.apply(&[MessageChange::Received(history("1@lid", "h1"))])?;
    store.apply(&[MessageChange::Received(rebuilt("1@s.whatsapp.net", "r1"))])?;
    let messages = store.latest(&both, 10)?;
    assert_eq!(messages.len(), 1, "existing alias double collapses on open");
    assert_eq!(
        messages[0].media_file,
        Some(PathBuf::from("/tmp/beach.jpg"))
    );
    assert_eq!(
        messages[0]
            .media
            .as_ref()
            .map(|media| media.direct_path.as_str()),
        Some("/v/1")
    );

    // The same file forwarded at another second is its own
    // bubble, never collapsed into the first.
    let mut store = MessageStore::in_memory()?;
    store.apply(&[MessageChange::Received(rebuilt("1@lid", "r1"))])?;
    let mut forward = rebuilt("1@lid", "r2");
    forward.sent_at = 20;
    store.apply(&[MessageChange::Received(forward)])?;
    assert_eq!(store.latest(&both, 10)?.len(), 2, "forward stands");
    Ok(())
}

#[test]
fn repeated_recover_files_nothing_new() -> rusqlite::Result<()> {
    // Recover asks the phone for the recent page and rebuilds
    // indexed media; pressing it again, or reopening, must
    // not duplicate what already stands — under either
    // address, and however the copy's second rounds.
    let mut store = MessageStore::in_memory()?;
    let both = [ChatId::new("1@lid"), ChatId::new("1@s.whatsapp.net")];
    let page = |chat: &str, at: i64| {
        vec![
            MessageChange::Received(message(chat, "m1", at, "one")),
            MessageChange::Received(message(chat, "m2", at + 10, "two")),
            MessageChange::Received({
                let mut own = message(chat, "m3", at + 20, "mine");
                own.from_me = true;
                own
            }),
            MessageChange::Received({
                let mut photo = message(chat, "m4", at + 30, "beach");
                photo.kind = ContentKind::Photo;
                photo.media = Some(Media {
                    direct_path: "/v/1".into(),
                    media_key: vec![1],
                    size: Some(123),
                    ..Media::default()
                });
                photo
            }),
        ]
    };
    store.apply(&page("1@s.whatsapp.net", 100))?;
    assert_eq!(store.latest(&both, 10)?.len(), 4);
    // Recover again: same page, then the same page filed
    // under the other address, then with rounded seconds.
    store.apply(&page("1@s.whatsapp.net", 100))?;
    store.apply(&page("1@lid", 100))?;
    store.apply(&page("1@lid", 101))?;
    // Index rebuild of the photo, twice, under its other id.
    for _ in 0..2 {
        let mut rebuilt = message("1@lid", "r4", 130, "beach");
        rebuilt.kind = ContentKind::Photo;
        rebuilt.media = Some(Media {
            file_name: Some("beach.jpg".into()),
            size: Some(123),
            ..Media::default()
        });
        rebuilt.media_file = Some(PathBuf::from("/tmp/beach.jpg"));
        store.apply(&[MessageChange::Received(rebuilt)])?;
    }
    let messages = store.latest(&both, 10)?;
    assert_eq!(messages.len(), 4, "recover is idempotent, no duplicates");
    assert_eq!(
        messages[3].media_file,
        Some(PathBuf::from("/tmp/beach.jpg")),
        "the rebuilt file lands on the standing bubble"
    );
    Ok(())
}

fn downloaded_file(name: &str) -> PathBuf {
    let file = std::env::temp_dir().join(format!(
        "yayachats-library-page-{}-{name}",
        std::process::id()
    ));
    std::fs::write(&file, b"downloaded").expect("write downloaded file");
    file
}

fn shelved(
    chat: &str,
    id: &str,
    sent_at: i64,
    kind: ContentKind,
    file: Option<PathBuf>,
) -> Message {
    let mut message = message(chat, id, sent_at, "");
    message.kind = kind;
    message.media = Some(Media {
        direct_path: format!("/v/{id}"),
        file_name: Some(format!("{id}.bin")),
        ..Media::default()
    });
    message.media_file = file;
    message
}

fn page_query(shelf: Shelf) -> LibraryQuery {
    LibraryQuery {
        shelf,
        kind: None,
        search: String::new(),
        chats: Vec::new(),
        from: None,
        until: None,
        page: 0,
        page_size: 2,
        index: true,
    }
}

#[test]
fn a_page_and_its_contacts_cover_all_dates_without_the_missing() -> rusqlite::Result<()> {
    let file = downloaded_file("all-dates");
    let mut store = MessageStore::in_memory()?;
    let mut changes = vec![
        // The older contact: downloaded, long before the rest.
        MessageChange::Received(shelved(
            "old@s.whatsapp.net",
            "old-photo",
            100,
            ContentKind::Photo,
            Some(file.clone()),
        )),
        MessageChange::Received(shelved(
            "new@s.whatsapp.net",
            "new-photo",
            900,
            ContentKind::Photo,
            Some(file.clone()),
        )),
        MessageChange::Received(shelved(
            "new@s.whatsapp.net",
            "new-video",
            950,
            ContentKind::Video,
            Some(file.clone()),
        )),
        // Locked and channel media never count or show.
        MessageChange::Received(shelved(
            "locked@s.whatsapp.net",
            "locked-photo",
            990,
            ContentKind::Photo,
            Some(file.clone()),
        )),
        MessageChange::Received(shelved(
            "news@newsletter",
            "channel-photo",
            995,
            ContentKind::Photo,
            Some(file.clone()),
        )),
    ];
    // Newer noise that used to crowd the older photo out of
    // the one capped read: links, and media never downloaded
    // or whose file is gone.
    for at in 0..20 {
        changes.push(MessageChange::Received(message(
            "new@s.whatsapp.net",
            &format!("link-{at}"),
            1_000 + at,
            "see example.com/page",
        )));
        changes.push(MessageChange::Received(shelved(
            "new@s.whatsapp.net",
            &format!("missing-{at}"),
            2_000 + at,
            ContentKind::Photo,
            None,
        )));
        changes.push(MessageChange::Received(shelved(
            "new@s.whatsapp.net",
            &format!("gone-{at}"),
            3_000 + at,
            ContentKind::Photo,
            Some(PathBuf::from("/no/such/downloaded/file.jpg")),
        )));
    }
    store.apply(&changes)?;
    let excluded = [ChatId::new("locked@s.whatsapp.net")];
    let titles = |chat: &ChatId| match chat.as_str() {
        "old@s.whatsapp.net" => Some("Old Contact".to_owned()),
        _ => None,
    };

    let first = store.library_page(&excluded, &page_query(Shelf::Media), &titles)?;
    assert_eq!(first.total, 3, "downloaded media only, all dates");
    assert_eq!(ids(&first.messages), ["new-video", "new-photo"]);
    let totals = first.totals.expect("index totals");
    assert_eq!((totals.media, totals.links), (3, 20));
    let contacts = first.contacts.expect("index contacts");
    assert_eq!(contacts.len(), 2, "locked and channel contacts absent");
    let old = contacts
        .iter()
        .find(|contact| contact.chat.as_str() == "old@s.whatsapp.net")
        .expect("the older contact is listed from the first page");
    assert_eq!(old.count, 1);

    // The older photo is one page on, and ticking its contact
    // reads it directly.
    let mut second = page_query(Shelf::Media);
    second.page = 1;
    second.index = false;
    let second = store.library_page(&excluded, &second, &titles)?;
    assert_eq!(ids(&second.messages), ["old-photo"]);
    assert!(second.contacts.is_none() && second.totals.is_none());
    let mut ticked = page_query(Shelf::Media);
    ticked.chats = vec![ChatId::new("old@s.whatsapp.net")];
    ticked.index = false;
    let ticked = store.library_page(&excluded, &ticked, &titles)?;
    assert_eq!(
        (ticked.total, ids(&ticked.messages)),
        (1, vec!["old-photo"])
    );

    // Kind and dates narrow the contacts and totals too.
    let mut videos = page_query(Shelf::Media);
    videos.kind = Some(ContentKind::Video);
    let videos = store.library_page(&excluded, &videos, &titles)?;
    assert_eq!(videos.total, 1);
    assert_eq!(videos.contacts.expect("contacts").len(), 1);
    let mut recent = page_query(Shelf::Media);
    recent.from = Some(500);
    recent.until = Some(2_000);
    let recent = store.library_page(&excluded, &recent, &titles)?;
    assert_eq!(recent.total, 2);
    assert!(
        recent
            .contacts
            .expect("contacts")
            .iter()
            .all(|contact| contact.chat.as_str() != "old@s.whatsapp.net"),
        "outside the dates, the older contact is not listed"
    );
    let _ = std::fs::remove_file(&file);
    Ok(())
}

#[test]
fn links_page_by_link_and_search_and_starred_and_status_page_too() -> rusqlite::Result<()> {
    let file = downloaded_file("links");
    let mut store = MessageStore::in_memory()?;
    let mut starred = message("ana@s.whatsapp.net", "star", 500, "keep this");
    starred.starred = true;
    let mut status = shelved(
        "status@broadcast",
        "status-photo",
        600,
        ContentKind::Photo,
        None,
    );
    status.sender = Some(ChatId::new("ana@s.whatsapp.net"));
    status.author = Some("Ana".into());
    let mut locked_status = shelved(
        "status@broadcast",
        "locked-status",
        700,
        ContentKind::Photo,
        None,
    );
    locked_status.sender = Some(ChatId::new("locked@s.whatsapp.net"));
    let mut caption = shelved(
        "ana@s.whatsapp.net",
        "beach",
        800,
        ContentKind::Photo,
        Some(file.clone()),
    );
    caption.text = Some("Beach day".into());
    store.apply(&[
        MessageChange::Received(message(
            "ana@s.whatsapp.net",
            "two-links",
            200,
            "github.com/natizap and https://gpui.rs/docs",
        )),
        MessageChange::Received(message(
            "bob@s.whatsapp.net",
            "one-link",
            100,
            "example.com",
        )),
        MessageChange::Received(starred),
        MessageChange::Received(status),
        MessageChange::Received(locked_status),
        MessageChange::Received(caption),
    ])?;
    let excluded = [ChatId::new("locked@s.whatsapp.net")];
    let no_titles = |_: &ChatId| None;

    // Three links in all; a one-link page can start among one
    // message's links.
    let mut links = page_query(Shelf::Links);
    links.page_size = 1;
    links.page = 1;
    let links = store.library_page(&excluded, &links, &no_titles)?;
    assert_eq!(links.total, 3);
    assert_eq!(ids(&links.messages), ["two-links"]);
    assert_eq!(links.skip_first, 1);
    let contacts = links.contacts.expect("link contacts");
    assert_eq!(contacts.len(), 2);
    assert_eq!(
        contacts
            .iter()
            .find(|contact| contact.chat.as_str() == "ana@s.whatsapp.net")
            .map(|contact| contact.count),
        Some(2)
    );

    // Search is applied in the store, by caption and by title.
    let mut search = page_query(Shelf::Media);
    search.search = "beach".into();
    search.index = false;
    let found = store.library_page(&excluded, &search, &no_titles)?;
    assert_eq!(ids(&found.messages), ["beach"]);
    search.search = "ana".into();
    let by_title = store.library_page(&excluded, &search, &|chat: &ChatId| {
        (chat.as_str() == "ana@s.whatsapp.net").then(|| "Ana".to_owned())
    })?;
    assert_eq!(by_title.total, 1);

    let starred = store.library_page(&excluded, &page_query(Shelf::Starred), &no_titles)?;
    assert_eq!((starred.total, ids(&starred.messages)), (1, vec!["star"]));
    // Status shows downloaded or not, by sender; a locked
    // sender's status stays out.
    let status = store.library_page(&excluded, &page_query(Shelf::Status), &no_titles)?;
    assert_eq!(
        (status.total, ids(&status.messages)),
        (1, vec!["status-photo"])
    );
    let contacts = status.contacts.expect("status contacts");
    assert_eq!(contacts.len(), 1);
    assert_eq!(contacts[0].chat.as_str(), "ana@s.whatsapp.net");
    assert_eq!(contacts[0].author.as_deref(), Some("Ana"));
    let _ = std::fs::remove_file(&file);
    Ok(())
}

#[test]
fn a_call_answered_on_the_phone_corrects_its_missed_bubble() -> rusqlite::Result<()> {
    // Filed missed first (stale offer replay), then the later word:
    // answered on another device. The bubble must take the
    // correction, and a later missed copy must not downgrade it.
    let mut store = MessageStore::in_memory()?;
    let call = |outcome| {
        let mut message = message("1@s.whatsapp.net", "CALL1", 10, "");
        message.kind = ContentKind::VoiceCall;
        message.extra = Some(Extra::Call(CallDetails {
            incoming: true,
            outcome,
            seconds: None,
        }));
        MessageChange::Received(message)
    };
    store.apply(&[call(CallOutcome::Missed)])?;
    store.apply(&[call(CallOutcome::AnsweredElsewhere)])?;
    let chats = [ChatId::new("1@s.whatsapp.net")];
    let kept = store.latest(&chats, 1)?;
    assert!(matches!(
        kept[0].extra,
        Some(Extra::Call(CallDetails {
            outcome: CallOutcome::AnsweredElsewhere,
            ..
        }))
    ));
    store.apply(&[call(CallOutcome::Missed)])?;
    let kept = store.latest(&chats, 1)?;
    assert!(matches!(
        kept[0].extra,
        Some(Extra::Call(CallDetails {
            outcome: CallOutcome::AnsweredElsewhere,
            ..
        }))
    ));
    Ok(())
}

#[test]
fn a_locked_store_retries_instead_of_dropping_the_change() -> rusqlite::Result<()> {
    // Regression: "database is locked" dropped a sending
    // photo's row, and its acceptance then had no local row
    // to settle. Another connection (wallet/topics, backup)
    // holding the write lock briefly must only delay the
    // batch, never lose it.
    let path =
        std::env::temp_dir().join(format!("yayachats-locked-store-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let mut store = MessageStore::open(&path)?;
    // Short busy wait, so the retry loop is what carries the
    // batch past the holder, not one long queue.
    store
        .connection
        .busy_timeout(std::time::Duration::from_millis(50))?;
    let holder = Connection::open(&path)?;
    super::apply_key(&holder, &path)?;
    holder.execute_batch("BEGIN IMMEDIATE")?;
    let releaser = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(400));
        let _ = holder.execute_batch("COMMIT");
    });
    let mut sending = message("1@lid", "local-8", 10, "photo");
    sending.from_me = true;
    store.apply(&[MessageChange::Sending(sending)])?;
    releaser.join().expect("releaser thread");
    let chats = [ChatId::new("1@lid")];
    assert_eq!(texts(&store.latest(&chats, 10)?), [Some("photo")]);
    drop(store);
    let _ = std::fs::remove_file(&path);
    Ok(())
}
