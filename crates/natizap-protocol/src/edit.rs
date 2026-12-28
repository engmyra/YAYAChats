//! Changing the text of a message this account sent.

use std::sync::Arc;

use gpui::{App, Task};
use whatsapp_rust::prelude::{Client, MessageBuilderExt as _, wa};
use whatsapp_rust::{EditOptions, Jid};

use crate::actions::{self, ActionError};
use crate::{ChatId, ContentKind, Media, Protocol};

/// How long after sending WhatsApp lets a message be edited.
pub const EDITABLE_FOR_SECONDS: i64 = 15 * 60;

impl Protocol {
    /// Puts `text` in place of the text of this account's message
    /// `message_id` in `chat`. WhatsApp refuses edits made more than
    /// [`EDITABLE_FOR_SECONDS`] after sending.
    pub fn edit_text(
        &self,
        chat: &ChatId,
        message_id: String,
        text: String,
        cx: &App,
    ) -> Task<Result<(), ActionError>> {
        let to = match actions::jid(chat) {
            Ok(to) => to,
            Err(error) => return Task::ready(Err(error)),
        };
        self.connection
            .run(cx, move |client| edit_text(client, to, message_id, text))
    }

    /// Puts `caption` in place of the caption of this account's photo,
    /// video or document `message_id` in `chat`, rebuilding that same
    /// kind of message from `media` so the attachment itself is neither
    /// re-uploaded nor turned into a text bubble. WhatsApp refuses
    /// edits made more than [`EDITABLE_FOR_SECONDS`] after sending.
    pub fn edit_caption(
        &self,
        chat: &ChatId,
        message_id: String,
        kind: ContentKind,
        media: Media,
        caption: String,
        cx: &App,
    ) -> Task<Result<(), ActionError>> {
        let to = match actions::jid(chat) {
            Ok(to) => to,
            Err(error) => return Task::ready(Err(error)),
        };
        self.connection.run(cx, move |client| {
            edit_caption(client, to, message_id, kind, media, caption)
        })
    }
}

async fn edit_text(
    client: Arc<Client>,
    to: Jid,
    message_id: String,
    text: String,
) -> Result<(), ActionError> {
    client
        .edit_message_raw(
            to,
            message_id,
            wa::Message::text(text),
            EditOptions::default(),
        )
        .await
        .map(drop)
        .map_err(|error| ActionError::Rejected(error.to_string()))
}

async fn edit_caption(
    client: Arc<Client>,
    to: Jid,
    message_id: String,
    kind: ContentKind,
    media: Media,
    caption: String,
) -> Result<(), ActionError> {
    // The edited content must stay the same kind of message: a text
    // content here would replace the photo, video or document with a
    // plain text bubble. `media_message` rebuilds it from the fields
    // already stored for the attachment, with the new caption and no
    // fresh upload link, exactly as a forwarded attachment is sent.
    let content = crate::outgoing::media_message(kind, &media, Some(caption), None);
    client
        .edit_message_raw(to, message_id, content, EditOptions::default())
        .await
        .map(drop)
        .map_err(|error| ActionError::Rejected(error.to_string()))
}
