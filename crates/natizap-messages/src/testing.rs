//! Messages and chats made up for tests.

use std::collections::HashMap;

use natizap_protocol::{ChatId, ContentKind, Quote};

use crate::authors::Members;
use crate::items::{Item, items};
use crate::message::{Delivery, Message};
use crate::poll::Addons;

/// A text message in a one-to-one chat, its id `id`, sent at `sent_at`.
pub(crate) fn text_message(id: &str, sent_at: i64, from_me: bool, text: &str) -> Message {
    Message {
        chat: ChatId::new("1@s.whatsapp.net"),
        id: id.to_owned(),
        from_me,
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

/// A text message quoting message `quoted`.
pub(crate) fn quoted_message(
    id: &str,
    sent_at: i64,
    from_me: bool,
    text: &str,
    quoted: &str,
) -> Message {
    Message {
        quote: Some(Quote {
            id: quoted.to_owned(),
            sender: None,
            summary: None,
        }),
        ..text_message(id, sent_at, from_me, text)
    }
}

/// `messages` laid out as a chat with Ana shows them.
pub(crate) fn chat_items(messages: &[Message]) -> Vec<Item> {
    items(
        messages,
        &Addons {
            reactions: &HashMap::new(),
            votes: &HashMap::new(),
            pin_notices: &[],
            notes: &[],
        },
        "Ana",
        &Members::default(),
    )
}
