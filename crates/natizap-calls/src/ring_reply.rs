//! Replying to a ringing call by message, as a phone offers: a small
//! box over the floating ringing box, with quick replies to tap and a
//! field to write one's own. Sending one declines the call; closing
//! the box leaves it ringing. The binary opens it, sends what it
//! emits to the call's chat and declines the call then, since sending
//! is the messages' work, not the calls'.

use gpui::prelude::*;
use gpui::{
    Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, KeyDownEvent, SharedString,
    Window, div, px, rgb,
};
use natizap_ui::theme::{ActiveTheme as _, base_font};
use natizap_ui::{
    Button, ButtonSize, ButtonVariant, Icon, Submitted, TextInput, Tr as _, bare_window_frame,
};

/// The quick replies offered, in English; the one tapped is sent in
/// the interface's language, as it reads on the box.
const QUICK_REPLIES: [&str; 4] = [
    "Can't talk right now. What's up?",
    "I'll call you right back.",
    "I'll call you later.",
    "Can't talk now. Call me later.",
];

/// The user sent a reply, tapped or typed: send it, then decline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RingReplySent(pub String);

/// The user closed the reply box without sending; the call rings on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RingReplyDismissed;

/// The reply box's content: who is being answered, the quick replies
/// and a field for one's own.
pub struct RingReply {
    title: SharedString,
    input: Entity<TextInput>,
    focus: FocusHandle,
}

impl std::fmt::Debug for RingReply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RingReply").finish_non_exhaustive()
    }
}

impl EventEmitter<RingReplySent> for RingReply {}
impl EventEmitter<RingReplyDismissed> for RingReply {}

impl RingReply {
    /// Answers the call from `title`, the field taking the keyboard
    /// so typing and Enter send at once.
    pub fn new(title: SharedString, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextInput::new("Write your own…", cx));
        cx.subscribe(&input, |reply, _, _: &Submitted, cx| reply.send_typed(cx))
            .detach();
        window.focus(&input.focus_handle(cx), cx);
        Self {
            title,
            input,
            focus: cx.focus_handle(),
        }
    }

    /// Sends what is typed, unless nothing is.
    fn send_typed(&self, cx: &mut Context<Self>) {
        self.send(self.input.read(cx).text().to_owned(), cx);
    }

    /// Sends `text`, unless it is blank.
    fn send(&self, text: String, cx: &mut Context<Self>) {
        let text = text.trim().to_owned();
        if !text.is_empty() {
            cx.emit(RingReplySent(text));
        }
    }
}

impl Focusable for RingReply {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for RingReply {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let quick = QUICK_REPLIES.iter().enumerate().map(|(at, reply)| {
            let sent = cx.tr(reply).to_owned();
            div()
                .id(SharedString::from(format!("ring-reply-quick-{at}")))
                .px_3()
                .py_2p5()
                .rounded_lg()
                .bg(rgb(theme.raised))
                .text_size(px(14.0))
                .cursor_pointer()
                .hover(|row| row.bg(theme.hover))
                .on_click(cx.listener(move |reply, _, _, cx| reply.send(sent.clone(), cx)))
                .child(cx.tr(reply).to_owned())
        });
        let content = div()
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .px_4()
            .py_3()
            .font(base_font())
            .text_color(rgb(theme.text))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(15.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(self.title.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(12.5))
                                    .text_color(rgb(theme.muted))
                                    .child(cx.tr("Sending declines the call").to_owned()),
                            ),
                    )
                    .child(
                        Button::new("ring-reply-close")
                            .icon(Icon::Close)
                            .variant(ButtonVariant::Ghost)
                            .size(ButtonSize::Small)
                            .round()
                            .tooltip(cx.tr("Close"))
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(RingReplyDismissed);
                            })),
                    ),
            )
            .children(quick)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(px(38.0))
                            .px_4()
                            .flex()
                            .items_center()
                            .rounded_full()
                            .bg(rgb(theme.raised))
                            .text_size(px(14.0))
                            .child(self.input.clone()),
                    )
                    .child(
                        Button::new("ring-reply-send")
                            .icon(Icon::Send)
                            .round()
                            .tooltip(cx.tr("Send and decline"))
                            .on_click(cx.listener(|reply, _, _, cx| reply.send_typed(cx))),
                    ),
            );
        div()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.emit(RingReplyDismissed);
                }
            }))
            .child(bare_window_frame(window, content, theme))
    }
}
