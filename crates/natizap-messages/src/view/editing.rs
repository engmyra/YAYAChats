//! Changing a message already sent: its text goes back into the composer,
//! under a bar saying so, and sending puts the new text in its place.
//! What was being written before — draft text and the reply it quoted —
//! is kept aside (fix443) and put back when the edit is cancelled or
//! sent, so starting an edit never throws a draft away; an edit
//! WhatsApp refuses reopens here with its text, the draft still aside.

use gpui::prelude::*;
use gpui::{Context, Div, Focusable as _, MouseButton, SharedString, Window, div, px, rgb, svg};
use natizap_protocol::{ContentKind, EDITABLE_FOR_SECONDS};
use natizap_ui::Icon;
use natizap_ui::Tr as _;
use natizap_ui::text_input::Up;
use natizap_ui::theme::ActiveTheme as _;

use super::{ConversationView, Replying};
use crate::items::{Body, Bubble, Item};
use crate::message::Delivery;

/// What the composer held before an edit took it over (fix443): the
/// draft being written and the message it quoted, put back whole when
/// the edit ends, however it ends.
#[derive(Debug, Clone, Default)]
pub(super) struct PriorComposer {
    text: String,
    replying: Option<Replying>,
}

/// The message being edited in the composer.
#[derive(Debug, Clone)]
pub(super) struct Editing {
    id: String,
    /// Its text before the edit, shown above the composer.
    original: String,
    /// What was being written before this edit, restored after it.
    prior: PriorComposer,
    /// The edit's text to load into the composer at the next draw:
    /// set when a refused edit reopens without a window at hand.
    pending_text: Option<String>,
}

/// Where editing stands in the composer.
#[derive(Debug, Clone, Default)]
pub(super) enum EditState {
    #[default]
    Idle,
    Editing(Editing),
    /// Given up: the composer still holds the edit's text until the next
    /// draw, which has the window refilling it with what was there
    /// before the edit needs.
    GivenUp(PriorComposer),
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
            Self::Idle | Self::GivenUp(_) => None,
        }
    }

    /// Whether an edit is under way in the composer.
    pub(super) fn is_editing(&self) -> bool {
        matches!(self, Self::Editing(_) | Self::GivenUp(_))
    }

    /// Ends any edit at once, leaving the composer as it is (the chat
    /// is being left; its draft keeping still holds what was written
    /// before the edit). Returns whether one was under way.
    pub(super) fn end(&mut self) -> bool {
        matches!(std::mem::take(self), Self::Editing(_))
    }

    /// The text the composer is to be refilled with at this draw, if
    /// any: what was written before an edit given up, or a refused
    /// edit's own text as it reopens. The reply that went with a
    /// given-up edit is restored by `cancel_edit` itself, which needs
    /// no window for it.
    pub(super) fn take_refill(&mut self) -> Option<String> {
        match self {
            Self::GivenUp(_) => match std::mem::take(self) {
                Self::GivenUp(prior) => Some(prior.text),
                _ => None,
            },
            Self::Editing(editing) => editing.pending_text.take(),
            Self::Idle => None,
        }
    }

    /// What was being written before the edit under way — or before
    /// one just given up, its refill still pending — taken out as a
    /// new edit takes the composer over, so cancelling that one
    /// restores the same draft rather than the first edit's text.
    fn take_prior(&mut self) -> Option<PriorComposer> {
        match std::mem::take(self) {
            Self::Editing(editing) => Some(editing.prior),
            Self::GivenUp(prior) => Some(prior),
            Self::Idle => None,
        }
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
    /// Puts `bubble`'s text in the composer to edit it. What was
    /// being written — draft and reply alike — is kept aside and
    /// restored when the edit ends (fix443), instead of being
    /// cleared away as it was.
    pub(crate) fn edit(&mut self, bubble: &Bubble, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = bubble.source_text.clone() else {
            return;
        };
        let prior = self.editing.take_prior().unwrap_or_else(|| PriorComposer {
            text: self.composer.read(cx).text().to_owned(),
            replying: self.replying.take(),
        });
        self.replying = None;
        self.editing = EditState::Editing(Editing {
            id: bubble.id.to_string(),
            original: text.clone(),
            prior,
            pending_text: None,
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
    /// message's own, unless it is the same. Either way what was
    /// being written before the edit goes back into the composer,
    /// draft and reply (fix443): a sent edit is no reason to lose
    /// them. Returns whether an edit was under way; the composer is
    /// already restored, so the caller must not clear it.
    pub(super) fn finish_edit(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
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
                Some(bubble) => {
                    // WhatsApp refusing the edit reopens it here
                    // (`edit_failed`), unless the composer has been
                    // touched since; the bubble itself is put back
                    // by the log either way.
                    let view = cx.weak_entity();
                    let shown = self.shown_chat.clone();
                    let failed = editing.clone();
                    let attempted = text.clone();
                    let on_failed = move |cx: &mut gpui::App| {
                        let _ = view.update(cx, |this, cx| {
                            this.edit_failed(shown, failed, attempted, cx);
                        });
                    };
                    match bubble.media {
                        Some(media)
                            if matches!(
                                media.fetch.kind,
                                ContentKind::Photo | ContentKind::Video | ContentKind::Document
                            ) && !media.fetch.view_once =>
                        {
                            let kind = media.fetch.kind;
                            let media = media.fetch.media;
                            self.log.update(cx, |log, cx| {
                                log.edit_caption(
                                    self.pane,
                                    editing.id.clone(),
                                    editing.original.clone(),
                                    kind,
                                    media,
                                    text,
                                    on_failed,
                                    cx,
                                );
                            });
                        }
                        _ => {
                            self.log.update(cx, |log, cx| {
                                log.edit_text(
                                    self.pane,
                                    editing.id.clone(),
                                    editing.original.clone(),
                                    text,
                                    on_failed,
                                    cx,
                                );
                            });
                        }
                    }
                }
                None => self.show_media_notice("Could not edit the message", cx),
            }
        }
        self.restore_prior(editing.prior, window, cx);
        true
    }

    /// Puts what was being written before an edit back in the
    /// composer, reply bar and all (fix443).
    fn restore_prior(&mut self, prior: PriorComposer, window: &mut Window, cx: &mut Context<Self>) {
        self.replying = prior.replying;
        self.composer.update(cx, |composer, cx| {
            composer.clear(window, cx);
            if !prior.text.is_empty() {
                composer.insert(&prior.text, window, cx);
            }
        });
        cx.notify();
    }

    /// WhatsApp refused the edit of `editing`'s message to
    /// `attempted`: the log has already put the bubble's original
    /// text back. When this chat is still shown and the composer
    /// still holds exactly what the edit restored — untouched since
    /// — the edit reopens with `attempted` in it and the same draft
    /// kept aside, so sending retries and cancelling still gives
    /// the draft back. Anything typed since is never overwritten;
    /// then only the notice says the edit did not go through.
    fn edit_failed(
        &mut self,
        shown: Option<SharedString>,
        editing: Editing,
        attempted: String,
        cx: &mut Context<Self>,
    ) {
        let untouched = self.shown_chat == shown
            && matches!(self.editing, EditState::Idle)
            && self.composer.read(cx).text() == editing.prior.text
            && match (&self.replying, &editing.prior.replying) {
                (None, None) => true,
                (Some(now), Some(prior)) => now.reply.id == prior.reply.id,
                _ => false,
            };
        if untouched {
            self.replying = None;
            self.editing = EditState::Editing(Editing {
                pending_text: Some(attempted),
                ..editing
            });
            self.refocus = true;
        }
        self.show_media_notice("Could not edit the message", cx);
        cx.notify();
    }

    /// Drops the edit being written: what was being written before
    /// it comes back, the reply at once and the draft text at the
    /// next draw, which has the window refilling it needs
    /// (fix443). Returns whether one was under way.
    pub(super) fn cancel_edit(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(editing) = self.editing.take() else {
            return false;
        };
        self.replying = editing.prior.replying.clone();
        self.editing = EditState::GivenUp(editing.prior);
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

    fn prior(text: &str) -> PriorComposer {
        PriorComposer {
            text: text.to_owned(),
            replying: None,
        }
    }

    #[test]
    fn a_given_up_edit_refills_the_draft_from_before_it() {
        let mut state = EditState::GivenUp(prior("see you at 8"));
        assert!(state.is_editing());
        assert_eq!(state.take_refill().as_deref(), Some("see you at 8"));
        assert!(!state.is_editing());
        assert_eq!(state.take_refill(), None);
    }

    #[test]
    fn a_refused_edit_reopens_with_its_text_and_keeps_the_draft_aside() {
        let mut state = EditState::Editing(Editing {
            id: "1".into(),
            original: "hello".into(),
            prior: prior("see you at 8"),
            pending_text: Some("hello there".into()),
        });
        assert_eq!(state.take_refill().as_deref(), Some("hello there"));
        // Still editing, and a second edit started over it carries
        // the same draft aside, not this edit's text.
        assert!(state.is_editing());
        assert_eq!(state.take_prior().unwrap().text, "see you at 8");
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
