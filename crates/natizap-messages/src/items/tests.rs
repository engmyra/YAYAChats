use natizap_protocol::PersonName;

use super::*;

fn at(day: u32, hour: u32, minute: u32) -> i64 {
    Local
        .with_ymd_and_hms(2026, 11, day, hour, minute, 0)
        .single()
        .map_or(0, |time| time.timestamp())
}

fn message(sent_at: i64, from_me: bool, sender: Option<&str>) -> Message {
    Message {
        chat: ChatId::new("1@g.us"),
        id: sent_at.to_string(),
        from_me,
        sender: sender.map(ChatId::new),
        author: sender.map(|_| "Ana".to_owned()),
        sent_at,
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

fn layout(items: &[Item]) -> Vec<String> {
    items
        .iter()
        .map(|item| match item {
            Item::Day(day) => format!("[{day}]"),
            Item::PinnedNotice(notice) => {
                format!("[pin {} {}]", notice.message_id, notice.pinned)
            }
            Item::Note(note) => format!("[note {} {}]", note.kind.name(), note.id),
            Item::Bubble(bubble) => {
                let side = if bubble.from_me { "me" } else { "them" };
                let burst = if bubble.starts_burst { "+" } else { "" };
                let author = bubble
                    .author
                    .as_ref()
                    .map_or("", |author| author.name.as_ref());
                format!("{burst}{side}{author}")
            }
        })
        .collect()
}

#[test]
fn names_a_member_as_the_address_book_or_they_did() {
    let mut saved = message(1_000, false, Some("309@lid"));
    saved.author = Some("brunao".into());
    let mut chosen = message(9_000, false, Some("410@lid"));
    chosen.author = None;
    let phone = ChatId::new("5511912345678@s.whatsapp.net");
    let members = Members {
        phones: HashMap::from([(ChatId::new("410@lid"), phone.clone())]),
        names: Arc::new(HashMap::from([
            (
                ChatId::new("309@lid"),
                PersonName {
                    saved: Some("Bruno Lima".into()),
                    chosen: None,
                    business: None,
                    username: None,
                },
            ),
            (
                phone,
                PersonName {
                    saved: None,
                    chosen: Some("Carla".into()),
                    business: None,
                    username: None,
                },
            ),
        ])),
        ..Members::default()
    };
    let names: Vec<String> = items(
        &[saved, chosen],
        &Addons {
            reactions: &HashMap::new(),
            votes: &HashMap::new(),
            pin_notices: &[],
            notes: &[],
        },
        "",
        &members,
    )
    .into_iter()
    .filter_map(|item| match item {
        Item::Bubble(bubble) => bubble.sender.map(|sender| sender.name.to_string()),
        Item::Day(_) | Item::PinnedNotice(_) | Item::Note(_) => None,
    })
    .collect();
    assert_eq!(names, ["Bruno Lima", "~ Carla"]);
}

#[test]
fn names_a_member_from_their_other_messages_and_the_groups_numbers() {
    let lid = ChatId::new("208@lid");
    let mut named = message(1_000, false, Some("208@lid"));
    named.author = Some("Beatriz".into());
    let mut unnamed = message(5_000, false, Some("208@lid"));
    unnamed.author = None;
    let members = Members {
        community_admins: vec![ChatId::new("5511976543210@s.whatsapp.net")],
        phones: HashMap::from([(lid, ChatId::new("5511976543210@s.whatsapp.net"))]),
        ..Members::default()
    };
    let authors: Vec<(String, Option<String>, Option<String>)> = items(
        &[named, unnamed],
        &Addons {
            reactions: &HashMap::new(),
            votes: &HashMap::new(),
            pin_notices: &[],
            notes: &[],
        },
        "",
        &members,
    )
    .into_iter()
    .filter_map(|item| match item {
        Item::Bubble(bubble) => bubble.sender,
        Item::Day(_) | Item::PinnedNotice(_) | Item::Note(_) => None,
    })
    .map(|author| {
        (
            author.name.to_string(),
            author.phone.map(|phone| phone.to_string()),
            author.role.map(ToString::to_string),
        )
    })
    .collect();
    let expected = (
        "~ Beatriz".to_owned(),
        Some("+55 11 97654-3210".to_owned()),
        Some("Community admin".to_owned()),
    );
    assert_eq!(authors, [expected.clone(), expected]);
}

#[test]
fn separates_days_and_groups_bursts_by_sender_and_time() {
    let ana = Some("5511@s.whatsapp.net");
    let messages = [
        message(at(15, 9, 0), false, ana),
        message(at(16, 10, 0), false, ana),
        message(at(16, 10, 1), false, ana),
        message(at(16, 10, 2), true, None),
        message(at(16, 10, 30), true, None),
    ];

    assert_eq!(
        layout(&items(
            &messages,
            &Addons {
                reactions: &HashMap::new(),
                votes: &HashMap::new(),
                pin_notices: &[],
                notes: &[],
            },
            "Ana",
            &Members::default(),
        )),
        [
            "[2026-11-15]",
            "+them~ Ana",
            "[2026-11-16]",
            "+them~ Ana",
            "them",
            "+me",
            "+me"
        ]
    );
}

/// A photo sent `seconds` after 10:00 on the 16th, with `caption`.
fn photo(seconds: i64, caption: Option<&str>) -> Message {
    let mut photo = message(at(16, 10, 0) + seconds, true, None);
    photo.kind = ContentKind::Photo;
    photo.text = caption.map(str::to_owned);
    photo.media = Some(natizap_protocol::Media::default());
    photo
}

/// Each bubble as how many pictures it shows, and its caption.
fn pictures(messages: &[Message]) -> Vec<(usize, Option<String>)> {
    let addons = Addons {
        reactions: &HashMap::new(),
        votes: &HashMap::new(),
        pin_notices: &[],
        notes: &[],
    };
    items(messages, &addons, "Ana", &Members::default())
        .iter()
        .filter_map(|item| match item {
            Item::Bubble(bubble) => Some(bubble),
            Item::Day(_) | Item::PinnedNotice(_) | Item::Note(_) => None,
        })
        .map(|bubble| {
            let caption = match &bubble.body {
                Body::Content { text, .. } => text.as_ref().map(|text| text.text.to_string()),
                _ => None,
            };
            (
                usize::from(bubble.media.is_some()) + bubble.album.len(),
                caption,
            )
        })
        .collect()
}

#[test]
fn folds_two_or_more_pictures_sent_together_into_one_album() {
    let burst: Vec<Message> = (0..5)
        .map(|index| photo(index * 2, (index == 4).then_some("trip")))
        .collect();
    assert_eq!(pictures(&burst), [(5, Some("trip".to_owned()))]);

    let pair: Vec<Message> = (0..2).map(|index| photo(index, None)).collect();
    assert_eq!(pictures(&pair), [(2, None)]);

    assert_eq!(pictures(&[photo(0, None)]), [(1, None)]);

    // Sent separately by choice (fix607): never folded, however
    // close together they stand.
    let mut apart: Vec<Message> = (0..3).map(|index| photo(index, None)).collect();
    for message in &mut apart {
        message.separate = true;
    }
    assert_eq!(pictures(&apart), [(1, None), (1, None), (1, None)]);
}

#[test]
fn forwarding_an_album_sends_every_picture_caption_last() {
    // fix539: forwarding the album bubble sent only its first
    // picture. Every picture goes, in order, and the caption
    // stays on the last one, where the album carries it.
    let burst: Vec<Message> = (0..5)
        .map(|index| photo(index * 2, (index == 4).then_some("trip")))
        .collect();
    let addons = Addons {
        reactions: &HashMap::new(),
        votes: &HashMap::new(),
        pin_notices: &[],
        notes: &[],
    };
    let shown = items(&burst, &addons, "Ana", &Members::default());
    let bubble = shown
        .iter()
        .find_map(|item| match item {
            Item::Bubble(bubble) => Some(bubble),
            Item::Day(_) | Item::PinnedNotice(_) | Item::Note(_) => None,
        })
        .expect("the album bubble");
    let forwarded = bubble.forwarded_all();
    assert_eq!(forwarded.len(), 5);
    let captions: Vec<Option<&str>> = forwarded
        .iter()
        .map(|item| item.forward.text.as_deref())
        .collect();
    assert_eq!(captions, [None, None, None, None, Some("trip")]);
    assert!(
        forwarded
            .iter()
            .all(|item| item.forward.kind == ContentKind::Photo && item.forward.media.is_some())
    );
    // A single picture still forwards as itself alone.
    let shown = items(&[photo(0, Some("one"))], &addons, "Ana", &Members::default());
    let bubble = shown
        .iter()
        .find_map(|item| match item {
            Item::Bubble(bubble) => Some(bubble),
            Item::Day(_) | Item::PinnedNotice(_) | Item::Note(_) => None,
        })
        .expect("the single bubble");
    let forwarded = bubble.forwarded_all();
    assert_eq!(forwarded.len(), 1);
    assert_eq!(forwarded[0].forward.text.as_deref(), Some("one"));
}

#[test]
fn a_caption_or_a_pause_ends_an_album() {
    let messages = [
        photo(0, None),
        photo(1, Some("first")),
        photo(2, None),
        photo(3, None),
        photo(4, None),
        photo(5, None),
        // Over a minute later: a picture of its own.
        photo(200, None),
    ];
    assert_eq!(
        pictures(&messages),
        [(2, Some("first".to_owned())), (4, None), (1, None)]
    );
}

#[test]
fn shows_whom_a_mention_names() {
    let mut mention = message(at(16, 10, 0), false, Some("1@lid"));
    mention.text = Some("@5511912345678 and @424242 come".into());
    let names = HashMap::from([(
        ChatId::new("5511912345678@s.whatsapp.net"),
        PersonName {
            saved: Some("Ana".into()),
            chosen: None,
            business: None,
            username: None,
        },
    )]);
    let members = Members {
        names: Arc::new(names),
        ..Members::default()
    };
    let addons = Addons {
        reactions: &HashMap::new(),
        votes: &HashMap::new(),
        pin_notices: &[],
        notes: &[],
    };
    let shown = items(&[mention], &addons, "Group", &members);
    let text = shown.iter().find_map(|item| match item {
        Item::Bubble(bubble) => match &bubble.body {
            Body::Content { text, .. } => text.clone(),
            _ => None,
        },
        Item::Day(_) | Item::PinnedNotice(_) | Item::Note(_) => None,
    });
    let Some(text) = text else {
        panic!("the mention's bubble shows its text");
    };
    // A LID nobody here knows keeps its digits.
    assert_eq!(text.text.as_ref(), "@Ana and @424242 come");
    // Each mention opens its person's profile, by number when known.
    let opened: Vec<(&str, &str)> = text
        .mentions
        .iter()
        .map(|(range, mentioned)| (&text.text[range.clone()], mentioned.profile.as_str()))
        .collect();
    assert_eq!(
        opened,
        [
            ("@Ana", "5511912345678@s.whatsapp.net"),
            ("@424242", "424242@lid")
        ]
    );
}

#[test]
fn a_file_without_pages_says_only_its_type_and_size() {
    let mut apk = message(1_000, true, None);
    apk.kind = ContentKind::Document;
    apk.media = Some(natizap_protocol::Media {
        file_name: Some("app.apk".into()),
        pages: Some(0),
        size: Some(4_000_000),
        ..natizap_protocol::Media::default()
    });
    let detail = media_view(&apk).and_then(|media| media.detail);
    assert_eq!(detail.as_deref(), Some("APK · 4.0 MB"));
}

#[test]
fn only_content_can_be_forwarded() {
    let text = message(1_000, false, None);
    let mut call = message(2_000, false, None);
    call.kind = ContentKind::MissedVoiceCall;
    call.text = None;
    let mut deleted = message(3_000, false, None);
    deleted.deleted = true;
    let addons = Addons {
        reactions: &HashMap::new(),
        votes: &HashMap::new(),
        pin_notices: &[],
        notes: &[],
    };
    let shown = items(&[text, call, deleted], &addons, "Ana", &Members::default());
    let forwardable: Vec<(String, bool)> = shown
        .iter()
        .filter_map(|item| match item {
            Item::Bubble(bubble) => Some((bubble.id.to_string(), bubble.forwardable())),
            Item::Day(_) | Item::PinnedNotice(_) | Item::Note(_) => None,
        })
        .collect();
    assert_eq!(
        forwardable,
        [
            ("1000".to_owned(), true),
            ("2000".to_owned(), false),
            ("3000".to_owned(), false),
        ]
    );
}

#[test]
fn only_a_pinned_bubble_wears_the_pin_and_its_entry_stands_where_it_happened() {
    let mut pinned = message(at(16, 10, 0), false, None);
    pinned.pinned_until = Some(i64::MAX);
    let mut expired = message(at(16, 10, 1), false, None);
    expired.pinned_until = Some(1);
    let plain = message(at(16, 10, 2), false, None);
    let notice = PinNotice {
        message_id: pinned.id.clone(),
        at: at(16, 10, 3),
        pinned: true,
        by_me: true,
        actor: None,
        target_sent_at: Some(pinned.sent_at),
    };
    let addons = Addons {
        reactions: &HashMap::new(),
        votes: &HashMap::new(),
        pin_notices: std::slice::from_ref(&notice),
        notes: &[],
    };
    let shown = items(
        &[pinned, expired, plain],
        &addons,
        "Ana",
        &Members::default(),
    );
    let marks: Vec<bool> = shown
        .iter()
        .filter_map(|item| match item {
            Item::Bubble(bubble) => Some(bubble.pinned),
            Item::Day(_) | Item::PinnedNotice(_) | Item::Note(_) => None,
        })
        .collect();
    assert_eq!(marks, [true, false, false]);
    // The entry stands after the messages it followed.
    assert!(matches!(shown.last(), Some(Item::PinnedNotice(_))));
}
