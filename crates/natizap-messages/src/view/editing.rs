//! Changing a message already sent: its text goes back into the composer,
//! under a bar saying so, and sending puts the new text in its place.

use gpui::prelude::*;
use gpui::{Context, Div, Focusable as _, MouseButton, SharedString, Window, div, px, rgb, svg};
use natizap_protocol::{ContentKind, EDITABLE_FOR_SECONDS};
use natizap_ui::Icon;
use natizap_ui::Tr as _;
use natizap_ui::text_input::Up;
use natizap_ui::theme::ActiveTheme as _;

use super::ConversationView;
use crate::items::{Body, Bubble, Item};
use crate::message::Delivery;

/// The message being edited in the composer.
#[derive(Debug, Clone)]
pub(super) struct Editing {
    id: String,
    /// Its text before the edit, shown above the composer.
    original: String,
}

/// Where editing stands in the composer.
#[derive(Debug, Clone, Default)]
pub(super) enum EditState {
    #[default]
    Idle,
    Editing(Editing),
    /// Given up: the composer still holds the edit's text until the next
    /// draw, which has the window emptying it needs.
    GivenUp,
}

impl EditState {
    /// The edit under way, ending it.
    fn take(&mut self) -> Option<Editing> {
        match std::mem::take(self) {
            Self::Editing(editing) => Some(editing),
            other => {
                *self = other;
                None
            }
        }
    }

    fn current(&self) -> Option<&Editing> {
        match self {
            Self::Editing(editing) => Some(editing),
            Self::Idle | Self::GivenUp => None,
        }
    }

    /// Ends any edit at once, leaving the composer as it is. Returns
    /// whether one was under way.
    /// Whether an edit is under way in the composer.
    pub(super) fn is_editing(&self) -> bool {
        matches!(self, Self::Editing(_) | Self::GivenUp)
    }

    pub(super) fn end(&mut self) -> bool {
        matches!(std::mem::take(self), Self::Editing(_))
    }

    /// Whether the composer is to be emptied of an edit given up, and
    /// done with it.
    pub(super) fn take_given_up(&mut self) -> bool {
        let given_up = matches!(self, Self::GivenUp);
        if given_up {
            *self = Self::Idle;
        }
        given_up
    }
}

/// Whether `bubble` can still be edited at `now`, in seconds since the
/// epoch: this account's own text, or the caption of its own photo,
/// video or document, accepted by WhatsApp, as it lets it be edited
/// only for a while after sending. A caption edit rebuilds that same
/// kind of message from the stored attachment, so what opens only
/// once and an album head (whose folded pictures are other messages)
/// stay out, as do stickers and voice notes, which carry no caption
/// to change.
pub(super) fn editable(bubble: &Bubble, now: i64) -> bool {
    let text_only = matches!(
        &bubble.body,
        Body::Content {
            text: Some(_),
            media: None,
            extra: None,
            ..
        }
    ) && bubble.media.is_none();
    let caption = matches!(
        &bubble.body,
        Body::Content {
            text: Some(_),
            media: Some(_),
            extra: None,
            ..
        }
    ) && bubble.album.is_empty()
        && bubble.sealed.is_none()
        && bubble.media.as_ref().is_some_and(|media| {
            !media.fetch.view_once
                && matches!(
                    media.fetch.kind,
                    ContentKind::Photo | ContentKind::Video | ContentKind::Document
                )
        });
    let accepted = !matches!(bubble.delivery, Delivery::Failed | Delivery::Sending);
    bubble.from_me
        && (text_only || caption)
        && bubble.poll.is_none()
        && accepted
        && now - bubble.sent_at < EDITABLE_FOR_SECONDS
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

impl ConversationView {
    /// Puts `bubble`'s text in the composer to edit it, in place of any
    /// reply being written.
    pub(crate) fn edit(&mut self, bubble: &Bubble, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = bubble.source_text.clone() else {
            return;
        };
        self.replying = None;
        self.editing = EditState::Editing(Editing {
            id: bubble.id.to_string(),
            original: text.clone(),
        });
        self.composer.update(cx, |composer, cx| {
            composer.clear(window, cx);
            composer.insert(&text, window, cx);
        });
        window.focus(&self.composer.focus_handle(cx), cx);
        cx.notify();
    }

    /// Whether `bubble` can be edited now.
    pub(super) fn can_edit(bubble: &Bubble) -> bool {
        editable(bubble, now())
    }

    /// Sends the edit being written, if one is: `text` replaces the
    /// message's own, unless it is the same. Returns whether an edit was
    /// under way.
    pub(super) fn finish_edit(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let Some(editing) = self.editing.take() else {
            return false;
        };
        if text != editing.original.trim() {
            let text = text.to_owned();
            // A photo, video or document is edited as that same kind
            // of message with the new caption; sending it as text
            // would replace the attachment with a text bubble. The
            // bubble is read again here, so the attachment fields
            // sent are the ones stored for it now. A bubble no longer
            // there sends nothing, rather than guessing its kind.
            let bubble = self.bubble(&SharedString::from(editing.id.clone()), cx);
            match bubble {
                Some(bubble) => match bubble.media {
                    Some(media)
                        if matches!(
                            media.fetch.kind,
                            ContentKind::Photo | ContentKind::Video | ContentKind::Document
                        ) && !media.fetch.view_once =>
                    {
                        let kind = media.fetch.kind;
                        let media = media.fetch.media;
                        self.log.update(cx, |log, cx| {
                            log.edit_caption(self.pane, editing.id, kind, media, text, cx);
                        });
                    }
                    _ => {
                        self.log.update(cx, |log, cx| {
                            log.edit_text(self.pane, editing.id, text, cx);
                        });
                    }
                },
                None => {}
            }
        }
        true
    }

    /// Drops the edit being written, and its text with it at the next
    /// draw. Returns whether one was under way.
    pub(super) fn cancel_edit(&mut self, cx: &mut Context<Self>) -> bool {
        if self.editing.take().is_none() {
            return false;
        }
        self.editing = EditState::GivenUp;
        cx.notify();
        true
    }

    /// Up in an empty composer edits this account's last message, when it
    /// can still be edited, as in Slack and Telegram; otherwise the key
    /// goes on to the field.
    pub(super) fn with_edit_key(
        composer: gpui::Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        composer.capture_action(cx.listener(|this, _: &Up, window, cx| {
            let last = this
                .composer
                .read(cx)
                .text()
                .is_empty()
                .then(|| this.last_editable(cx))
                .flatten();
            // Caught on its way down, the key would still reach the field
            // and move its caret, unless stopped here.
            if let Some(bubble) = last {
                this.edit(&bubble, window, cx);
                cx.stop_propagation();
            }
        }))
    }

    /// This account's last message, when it can still be edited.
    fn last_editable(&self, cx: &Context<Self>) -> Option<Bubble> {
        let now = now();
        self.log
            .read(cx)
            .items(self.pane)
            .iter()
            .rev()
            .find_map(|item| match item {
                Item::Bubble(bubble) if bubble.from_me => Some(bubble),
                _ => None,
            })
            .filter(|bubble| editable(bubble, now))
            .map(|bubble| bubble.as_ref().clone())
    }

    /// The bar above the composer while a message is edited: what it said,
    /// and a button to give up.
    pub(super) fn edit_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        let theme = *cx.theme();
        let editing = self.editing.current()?;
        Some(
            div()
                .flex()
                .items_center()
                .gap_3()
                .pl_3()
                .border_l_2()
                .border_color(rgb(theme.accent))
                .child(
                    svg()
                        .path(Icon::Edit.path())
                        .size(px(16.0))
                        .flex_none()
                        .text_color(rgb(theme.accent)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(rgb(theme.accent))
                                .child(cx.tr("Editing message")),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(13.0))
                                .text_color(rgb(theme.muted))
                                .child(editing.original.clone()),
                        ),
                )
                .child(
                    div()
                        .id("cancel-edit")
                        .size(px(28.0))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(theme.raised)))
                        // Acts on press, as the reply bar's close does.
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.cancel_edit(cx);
                            }),
                        )
                        .child(
                            svg()
                                .path(Icon::Close.path())
                                .size(px(16.0))
                                .text_color(rgb(theme.muted)),
                        ),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::testing::{chat_items, text_message};

    fn bubble(from_me: bool) -> Bubble {
        bubble_of(text_message("1", 1_000, from_me, "hello"))
    }

    fn bubble_of(message: crate::message::Message) -> Bubble {
        let items = chat_items(&[message]);
        items
            .into_iter()
            .find_map(|item| match item {
                Item::Bubble(bubble) => Some(*bubble),
                Item::Day(_) | Item::PinnedNotice(_) | Item::Note(_) => None,
            })
            .unwrap_or_else(|| panic!("a text message lays out as a bubble"))
    }

    #[test]
    fn only_a_fresh_text_of_ones_own_can_be_edited() {
        let mine = bubble(true);
        assert!(editable(&mine, 1_000 + 60));
        assert!(!editable(&mine, 1_000 + EDITABLE_FOR_SECONDS));
        assert!(!editable(&bubble(false), 1_000 + 60));
    }

    fn captioned(kind: ContentKind) -> Bubble {
        let mut message = text_message("1", 1_000, true, "before");
        message.kind = kind;
        message.media = Some(natizap_protocol::Media {
            direct_path: "/v/media".into(),
            ..natizap_protocol::Media::default()
        });
        bubble_of(message)
    }

    #[test]
    fn a_fresh_photo_video_or_document_caption_can_be_edited() {
        for kind in [
            ContentKind::Photo,
            ContentKind::Video,
            ContentKind::Document,
        ] {
            assert!(editable(&captioned(kind), 1_000 + 60), "{kind:?}");
            assert!(
                !editable(&captioned(kind), 1_000 + EDITABLE_FOR_SECONDS),
                "{kind:?}"
            );
        }
        // A sticker carries no caption to change.
        assert!(!editable(&captioned(ContentKind::Sticker), 1_000 + 60));
    }

    #[test]
    fn a_view_once_caption_cannot_be_edited() {
        let mut message = text_message("1", 1_000, true, "before");
        message.kind = ContentKind::Photo;
        message.media = Some(natizap_protocol::Media {
            direct_path: "/v/media".into(),
            ..natizap_protocol::Media::default()
        });
        message.view_once = Some(crate::message::ViewOnce::Sent);
        assert!(!editable(&bubble_of(message), 1_000 + 60));
    }

    #[test]
    fn a_message_whatsapp_never_took_cannot_be_edited() {
        let mut failed = text_message("1", 1_000, true, "hello");
        failed.delivery = Delivery::Failed;
        assert!(!editable(&bubble_of(failed), 1_000 + 60));
    }
}
