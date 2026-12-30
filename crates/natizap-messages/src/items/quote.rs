//! A message as another quotes it or a line names it: the block at the
//! top of a reply, and one plain line describing a message.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{App, Image, SharedString};
use natizap_protocol::{ChatId, ContentKind, Extra, Marked};
use natizap_ui::Tr as _;

use crate::authors::{Author, Senders, Tint};
use crate::message::Message;
use crate::preview::preview;

/// The quoted message shown at the top of a reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct QuotePreview {
    /// The quoted message's id, to go to it.
    pub(crate) id: SharedString,
    pub(crate) author: QuoteAuthor,
    /// The author's number beside a chosen name, in groups.
    pub(crate) phone: Option<SharedString>,
    pub(crate) color: Tint,
    /// A line of what it says; `None` when it says nothing, and what it
    /// is ([`ContentKind::label`]) stands in, translated where drawn.
    pub(crate) text: Option<SharedString>,
    /// What the quoted message carries, for its icon.
    pub(crate) kind: ContentKind,
    /// The quoted photo's or video's preview, shown beside the text.
    pub(crate) thumbnail: Option<Arc<Image>>,
}

/// Who wrote a quoted message; named where drawn, in the interface's
/// language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum QuoteAuthor {
    /// This account.
    You,
    /// Someone, by name or number.
    Named(SharedString),
    /// Someone the reply did not say.
    Unknown,
}

impl QuoteAuthor {
    /// What the author is called.
    pub(crate) fn name(&self, cx: &App) -> SharedString {
        match self {
            Self::You => cx.tr("You").into(),
            Self::Named(name) => name.clone(),
            Self::Unknown => cx.tr("Message").into(),
        }
    }
}

/// The block at the top of a reply: the quoted message as loaded, else
/// what the reply carried of it.
pub(super) fn quote_preview(
    message: &Message,
    by_id: &HashMap<&str, &Message>,
    contact: &str,
    senders: &Senders<'_>,
) -> Option<QuotePreview> {
    message
        .quote
        .as_ref()
        .map(|quote| match by_id.get(quote.id.as_str()) {
            Some(quoted) => {
                let (author, color, phone) = match (&quoted.sender, quoted.from_me) {
                    (_, true) => (QuoteAuthor::You, Tint::Accent, None),
                    (Some(sender), false) => {
                        let author = Author::of(quoted, sender, senders);
                        (QuoteAuthor::Named(author.name), author.color, author.phone)
                    }
                    (None, false) => (
                        QuoteAuthor::Named(contact.to_owned().into()),
                        Tint::person(quoted.chat.as_str()),
                        None,
                    ),
                };
                QuotePreview {
                    id: quote.id.clone().into(),
                    author,
                    phone,
                    color,
                    text: quote_text(quoted).map(Into::into),
                    kind: quoted.kind,
                    thumbnail: quoted
                        .media
                        .as_ref()
                        .and_then(|media| media.thumbnail.clone())
                        .filter(|_| {
                            matches!(
                                quoted.kind,
                                ContentKind::Photo | ContentKind::Video | ContentKind::Sticker
                            )
                        })
                        .map(|bytes| preview(quoted.kind, bytes)),
                }
            }
            // The quoted message is older than what is loaded, or was never
            // synced: fall back to what the reply carried.
            None => QuotePreview {
                id: quote.id.clone().into(),
                author: quote
                    .sender
                    .as_ref()
                    .and_then(ChatId::phone_number)
                    .map_or(QuoteAuthor::Unknown, |phone| {
                        QuoteAuthor::Named(phone.into())
                    }),
                phone: None,
                color: Tint::Muted,
                text: Some(
                    quote
                        .summary
                        .as_deref()
                        .map_or_default(|text| Marked::parse(text).text)
                        .into(),
                ),
                kind: ContentKind::Text,
                thumbnail: None,
            },
        })
}

/// The quoted message's line: its caption or text, or a voice note's
/// length; `None` when what it is says it. The icon beside it already
/// says it is a photo, so a caption stands alone.
fn quote_text(message: &Message) -> Option<String> {
    let caption = message.text.as_deref().map(|text| Marked::parse(text).text);
    let length = message
        .media
        .as_ref()
        .and_then(|media| media.seconds)
        .map(|seconds| format!("{}:{:02}", seconds / 60, seconds % 60));
    match (caption, message.kind) {
        (Some(text), _) => Some(text),
        (None, ContentKind::VoiceMessage | ContentKind::Audio) => length,
        (None, _) => None,
    }
}

/// One plain line describing a message, what it is named in a language
/// only when read ([`Summary::read`]): built off the UI thread, it may be
/// drawn in any language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Summary {
    kind: ContentKind,
    text: Option<String>,
}

impl Summary {
    pub(crate) fn of(message: &Message) -> Self {
        Self {
            kind: message.kind,
            // A private group invitation (fix445) is named as its
            // preview names it, never as plain "Text" -- a row kept
            // without its text line still says which group.
            text: match &message.extra {
                Some(Extra::GroupInvite(invite)) if !invite.name.is_empty() => {
                    Some(format!("Group invite: {}", invite.name))
                }
                Some(Extra::GroupInvite(_)) => Some("Group invite".to_owned()),
                _ => message.text.as_deref().map(|text| Marked::parse(text).text),
            },
        }
    }

    /// The line, what the message is named read through `tr`.
    pub(crate) fn read(&self, tr: impl Fn(&'static str) -> &'static str) -> String {
        match (&self.text, self.kind) {
            (Some(text), ContentKind::Text) => text.clone(),
            (Some(caption), kind) => format!("{}: {caption}", tr(kind.label())),
            (None, kind) => tr(kind.label()).to_owned(),
        }
    }
}

/// One plain line describing a message, in English, as a reply carries
/// it to WhatsApp.
pub(crate) fn summary(message: &Message) -> String {
    Summary::of(message).read(|text| text)
}
