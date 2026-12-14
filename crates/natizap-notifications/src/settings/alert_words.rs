//! The alert words section of the notification settings: the words and
//! phrases that notify even in muted chats, a field to add one, and
//! whether they get through Do Not Disturb.

use gpui::prelude::*;
use gpui::{Context, Div, Entity, FontWeight, SharedString, Stateful, div, px, rgb, svg};
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{Icon, Switch, TextInput, Tr as _};

use super::NotificationSettings;
use crate::AlertWords;

impl NotificationSettings {
    /// Applies `change` to the alert words.
    pub(super) fn change_words(
        &self,
        change: impl FnOnce(&mut AlertWords),
        cx: &mut Context<Self>,
    ) {
        self.notifier.update(cx, |notifier, cx| {
            let mut words = notifier.alert_words().clone();
            change(&mut words);
            notifier.set_alert_words(words, cx);
        });
    }

    /// The section: its heading, the words, the field and the switch.
    pub(super) fn alert_words(
        words: &AlertWords,
        field: &Entity<TextInput>,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = *cx.theme();
        let this = cx.weak_entity();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .px_5()
            .py_3()
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("Alert words")),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr(
                        "An incoming message with one of these words or phrases chimes and \
                         notifies even in a muted or archived chat. Snoozed and \
                         locked chats stay silent. Your own sent messages never alert. \
                         Case and accents do not matter.",
                    )),
            )
            .when(!words.words().is_empty(), |section| {
                section.child(
                    div().flex().flex_wrap().gap_2().children(
                        words
                            .words()
                            .iter()
                            .enumerate()
                            .map(|(index, word)| Self::word_chip(index, word, cx)),
                    ),
                )
            })
            .child(
                div()
                    .px_3()
                    .py_1p5()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(theme.line))
                    .child(field.clone()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .pt_1()
                    .child(div().flex_1().child(cx.tr("Get through Do Not Disturb")))
                    .child(
                        Switch::new("alerts-through-focus", words.through_focus()).on_toggle(
                            move |on, _, cx| {
                                let _ = this.update(cx, |this, cx| {
                                    this.change_words(|words| words.set_through_focus(on), cx);
                                });
                            },
                        ),
                    ),
            )
    }

    /// A word the user set, with a button taking it away.
    fn word_chip(index: usize, word: &str, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = *cx.theme();
        let removed = word.to_owned();
        div()
            .id(SharedString::from(format!("alert-word-{index}")))
            .flex()
            .items_center()
            .gap_1p5()
            .pl_3()
            .pr_2()
            .py_1()
            .rounded_full()
            .border_1()
            .border_color(rgb(theme.line))
            .text_size(px(13.0))
            .child(word.to_owned())
            .child(
                div()
                    .id(SharedString::from(format!("alert-word-remove-{index}")))
                    .cursor_pointer()
                    .rounded_full()
                    .p_0p5()
                    .hover(|button| button.bg(rgb(theme.raised)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.change_words(|words| words.remove(&removed), cx);
                    }))
                    .child(
                        svg()
                            .path(Icon::Close.path())
                            .size(px(11.0))
                            .text_color(rgb(theme.muted)),
                    ),
            )
    }
}
