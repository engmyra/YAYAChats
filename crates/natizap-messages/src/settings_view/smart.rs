//! The Translation and Smart replies sections of the chat settings:
//! the language messages translate into, and the templates whose
//! reply is offered when an incoming message holds their word.

use gpui::prelude::*;
use gpui::{Context, Div, Entity, SharedString, Window, div, px, rgb};
use natizap_ui::Tr as _;
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{Button, ButtonVariant, Icon, TextInput};

use super::ChatSettings;
use crate::log::{SmartTemplate, TranslateTarget};

impl ChatSettings {
    /// Buttons choosing the language messages translate into.
    pub(super) fn translate_targets(&self, cx: &mut Context<Self>) -> Div {
        let chosen = self.log.read(cx).translate_target();
        div()
            .flex()
            .flex_wrap()
            .gap_1()
            .children(TranslateTarget::ALL.into_iter().map(|target| {
                let log = self.log.clone();
                Button::new(SharedString::from(format!("translate-{}", target.label())))
                    .label(cx.tr(target.label()))
                    .variant(ButtonVariant::Ghost)
                    .selected(target == chosen)
                    .on_click(move |_, _, cx| {
                        log.update(cx, |log, cx| log.set_translate_target(target, cx));
                    })
            }))
    }

    /// Saves the smart-reply template typed in, and empties the fields.
    fn add_smart_template(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let trigger = self.trigger.read(cx).text().trim().to_owned();
        let reply = self.reply.read(cx).text().trim().to_owned();
        if trigger.is_empty() || reply.is_empty() {
            return;
        }
        let mut templates = self.log.read(cx).smart_templates().to_vec();
        templates.push(SmartTemplate { trigger, reply });
        self.log
            .update(cx, |log, cx| log.set_smart_templates(templates, cx));
        self.trigger.update(cx, |field, cx| field.clear(window, cx));
        self.reply.update(cx, |field, cx| field.clear(window, cx));
    }

    /// The smart-reply templates kept, each with a way to delete it,
    /// then fields to add one.
    pub(super) fn smart_templates(&self, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        let templates = self.log.read(cx).smart_templates().to_vec();
        let field = |input: &Entity<TextInput>| {
            div()
                .px_3()
                .py_1p5()
                .rounded_lg()
                .bg(rgb(theme.raised))
                .text_size(px(13.5))
                .child(input.clone())
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .px_5()
            .py_2()
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr(
                        "When an incoming message holds the word, its reply is offered first.",
                    )),
            )
            .children(templates.into_iter().enumerate().map(|(at, template)| {
                let log = self.log.clone();
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .text_size(px(13.5))
                    .child(
                        div()
                            .flex_none()
                            .text_color(rgb(theme.accent))
                            .child(template.trigger),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(theme.muted))
                            .child(template.reply),
                    )
                    .child(
                        Button::new(SharedString::from(format!("forget-template-{at}")))
                            .icon(Icon::Trash)
                            .variant(ButtonVariant::Ghost)
                            .round()
                            .tooltip(cx.tr("Delete"))
                            .on_click(move |_, _, cx| {
                                log.update(cx, |log, cx| {
                                    let mut templates = log.smart_templates().to_vec();
                                    if at < templates.len() {
                                        templates.remove(at);
                                    }
                                    log.set_smart_templates(templates, cx);
                                });
                            }),
                    )
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().w(px(140.0)).flex_none().child(field(&self.trigger)))
                    .child(div().flex_1().min_w_0().child(field(&self.reply)))
                    .child(
                        Button::new("add-smart-template")
                            .label(cx.tr("Add"))
                            .variant(ButtonVariant::Secondary)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.add_smart_template(window, cx);
                            })),
                    ),
            )
    }
}
