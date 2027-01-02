//! Quick replies in the composer: a slash and part of a word list the
//! texts saved under it; Enter or Tab puts the lit one in the field.

use gpui::prelude::*;
use gpui::{
    Context, Div, Focusable as _, KeyDownEvent, SharedString, Stateful, Window, deferred, div, px,
    relative, rgb,
};
use natizap_ui::motion::rise_in;
use natizap_ui::text_input::{Down, Submit, Up};
use natizap_ui::theme::ActiveTheme as _;

use super::ConversationView;
use crate::store::QuickReply;

/// How many quick replies the list shows at most.
const SHOWN: usize = 6;

impl ConversationView {
    /// The quick replies the composer's text calls up: those whose word
    /// starts with what follows a leading slash, before any space.
    fn quick_matches(&self, cx: &gpui::App) -> Vec<QuickReply> {
        matching(
            self.log.read(cx).quick_replies(),
            self.composer.read(cx).text(),
        )
    }

    /// Puts quick reply `reply`'s text in the field in place of the slash
    /// and word.
    fn use_quick_reply(&mut self, reply: &QuickReply, window: &mut Window, cx: &mut Context<Self>) {
        let text = reply.text.clone();
        self.composer.update(cx, |composer, cx| {
            composer.clear(window, cx);
            composer.insert(&text, window, cx);
        });
        self.quick_lit = 0;
        window.focus(&self.composer.focus_handle(cx), cx);
    }

    /// The composer's keys while quick replies are listed: the arrows move
    /// through them, Enter and Tab use the lit one. Caught on their way
    /// down to the field, and stopped there.
    pub(super) fn with_quick_keys(
        composer: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        composer
            .capture_action(cx.listener(|this, _: &Up, _, cx| this.step_quick(false, cx)))
            .capture_action(cx.listener(|this, _: &Down, _, cx| this.step_quick(true, cx)))
            .capture_action(cx.listener(|this, _: &Submit, window, cx| {
                this.pick_quick(window, cx);
            }))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "tab" && !event.keystroke.modifiers.shift {
                    this.pick_quick(window, cx);
                }
            }))
    }

    fn step_quick(&mut self, down: bool, cx: &mut Context<Self>) {
        let count = self.quick_matches(cx).len().min(SHOWN);
        if count == 0 {
            return;
        }
        let lit = self.quick_lit.min(count - 1);
        self.quick_lit = match down {
            true if lit + 1 < count => lit + 1,
            true => 0,
            false => lit.checked_sub(1).unwrap_or(count - 1),
        };
        cx.stop_propagation();
        cx.notify();
    }

    fn pick_quick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let matches = self.quick_matches(cx);
        let Some(reply) = matches.get(self.quick_lit.min(matches.len().saturating_sub(1))) else {
            return;
        };
        let reply = reply.clone();
        self.use_quick_reply(&reply, window, cx);
        cx.stop_propagation();
    }

    /// The quick replies the composer's text calls up, over the composer.
    pub(super) fn quick_list(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let theme = *cx.theme();
        let matches = self.quick_matches(cx);
        if matches.is_empty() {
            return None;
        }
        let lit = self.quick_lit.min(matches.len().min(SHOWN) - 1);
        let rows = matches
            .into_iter()
            .take(SHOWN)
            .enumerate()
            .map(|(index, reply)| {
                let chosen = reply.clone();
                div()
                    .id(("quick-reply", index))
                    .mx_1()
                    .h(px(40.0))
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_3()
                    .rounded_md()
                    .cursor_pointer()
                    .when(index == lit, |row| row.bg(rgb(theme.raised)))
                    .hover(|row| row.bg(rgb(theme.raised)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.use_quick_reply(&chosen, window, cx);
                    }))
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(14.0))
                            .text_color(rgb(theme.accent))
                            .child(SharedString::from(format!("/{}", reply.word))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.5))
                            .text_color(rgb(theme.muted))
                            .child(reply.text),
                    )
            });
        Some(deferred(
            div()
                .absolute()
                .bottom(relative(1.0))
                .left_4()
                .right_4()
                .mb_2()
                .occlude()
                .child(rise_in(
                    "quick-replies",
                    div()
                        .max_w(px(480.0))
                        .py_1()
                        .rounded_xl()
                        .bg(rgb(theme.panel))
                        .map(|list| theme.glass(list))
                        .children(rows),
                    6.0,
                )),
        ))
    }
}

/// Among `replies`, those `text` calls up: a slash then the start of
/// their word, with no space yet.
pub(crate) fn matching(replies: &[QuickReply], text: &str) -> Vec<QuickReply> {
    let Some(typed) = text
        .strip_prefix('/')
        .filter(|typed| !typed.contains(char::is_whitespace))
    else {
        return Vec::new();
    };
    let typed = typed.to_lowercase();
    replies
        .iter()
        .filter(|reply| reply.word.to_lowercase().starts_with(&typed))
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn replies() -> Vec<QuickReply> {
        ["addr", "pix", "pizza"]
            .into_iter()
            .map(|word| QuickReply {
                word: word.into(),
                text: format!("{word} text"),
            })
            .collect()
    }

    fn words(text: &str) -> Vec<String> {
        matching(&replies(), text)
            .into_iter()
            .map(|reply| reply.word)
            .collect()
    }

    #[test]
    fn a_slash_and_the_start_of_a_word_call_up_replies() {
        assert_eq!(words("/pi"), ["pix", "pizza"]);
        assert_eq!(words("/PIX"), ["pix"]);
        assert_eq!(words("/"), ["addr", "pix", "pizza"]);
    }

    #[test]
    fn plain_text_or_a_finished_word_calls_up_none() {
        assert_eq!(words("pix"), Vec::<String>::new());
        assert_eq!(words("/pix now"), Vec::<String>::new());
        assert_eq!(words(""), Vec::<String>::new());
    }
}
