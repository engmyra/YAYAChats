//! The Contacts picker under the filter bar: search, everyone who
//! wrote with a checkbox and their count, Select all and Clear.

use gpui::prelude::*;
use gpui::{Context, Div, KeyDownEvent, SharedString, Stateful, div, px, rgb, svg};
use natizap_ui::Tr as _;
use natizap_ui::theme::{ActiveTheme as _, Theme};
use natizap_ui::{Button, ButtonVariant, Icon, fill};

use super::super::ConversationView;
use super::super::header::FIND_HEIGHT;
use super::{PICKER_ROWS, ROW_HEIGHT};

impl ConversationView {
    /// The Contacts picker under the bar: search, everyone who
    /// wrote with a checkbox and their count, Select all and Clear.
    pub(in super::super) fn contact_picker(
        &self,
        title: &SharedString,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let theme = *cx.theme();
        let filter = self.contact_filter.as_ref()?;
        if !filter.picker {
            return None;
        }
        let shown = self.shown_senders(title, cx);
        let rows: Vec<Stateful<Div>> = shown
            .iter()
            .map(|sender| {
                let chosen = sender.chosen(&filter.chosen);
                let keys = sender.keys.clone();
                let count = if sender.count == 1 {
                    cx.tr("1 message").to_owned()
                } else {
                    fill(
                        cx.tr("{count} messages"),
                        &[("count", &sender.count.to_string())],
                    )
                };
                div()
                    .id(SharedString::from(format!(
                        "contact-filter-{}",
                        sender.key()
                    )))
                    .h(px(ROW_HEIGHT))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .cursor_pointer()
                    .hover(|row| row.bg(rgb(theme.raised)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_sender(keys.clone(), cx);
                    }))
                    .child(check_box(chosen, theme))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(14.0))
                            .text_color(rgb(theme.text))
                            .child(sender.name.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(12.5))
                            .text_color(rgb(theme.muted))
                            .child(count),
                    )
            })
            .collect();
        // Every address of everyone shown: ticking them all holds
        // a merged person's LID and number alike.
        let shown_keys: Vec<Vec<String>> = shown.iter().map(|sender| sender.keys.clone()).collect();
        Some(
            div()
                .flex_none()
                .mx_3()
                .flex()
                .flex_col()
                .rounded(px(16.0))
                .bg(theme.glass_fill())
                .map(|panel: Div| theme.glass(panel))
                .capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                    if event.keystroke.key == "escape" {
                        this.contact_filter_back(cx);
                        cx.stop_propagation();
                    }
                }))
                .child(
                    div()
                        .h(px(FIND_HEIGHT))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .child(
                            svg()
                                .path(Icon::Search.path())
                                .size(px(15.0))
                                .flex_none()
                                .text_color(rgb(theme.muted)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(14.0))
                                .child(filter.search.clone()),
                        ),
                )
                .child(
                    div()
                        .id("contact-filter-list")
                        .max_h(px(PICKER_ROWS as f32 * ROW_HEIGHT))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .when(rows.is_empty(), |list| {
                            list.child(
                                div()
                                    .h(px(ROW_HEIGHT))
                                    .flex()
                                    .items_center()
                                    .px_3()
                                    .text_size(px(13.0))
                                    .text_color(rgb(theme.muted))
                                    .child(cx.tr("Nobody matches").to_owned()),
                            )
                        })
                        .children(rows),
                )
                .child(
                    div()
                        .h(px(44.0))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .child(
                            Button::new("contact-filter-all")
                                .label(cx.tr("Select all").to_owned())
                                .variant(ButtonVariant::Ghost)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(filter) = this.contact_filter.as_mut() {
                                        for keys in &shown_keys {
                                            if !keys.iter().any(|key| filter.chosen.contains(key)) {
                                                filter.people += 1;
                                            }
                                            filter.chosen.extend(keys.iter().cloned());
                                        }
                                    }
                                    this.refill_filtered(cx);
                                })),
                        )
                        .child(
                            Button::new("contact-filter-none")
                                .label(cx.tr("Clear").to_owned())
                                .variant(ButtonVariant::Ghost)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(filter) = this.contact_filter.as_mut() {
                                        filter.chosen.clear();
                                        filter.people = 0;
                                    }
                                    this.refill_filtered(cx);
                                })),
                        ),
                ),
        )
    }
}

/// A picker's checkbox, ticked in the accent.
fn check_box(chosen: bool, theme: Theme) -> Div {
    div()
        .size(px(22.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.0))
        .border_1()
        .map(|box_| {
            if chosen {
                box_.bg(rgb(theme.accent))
                    .border_color(rgb(theme.accent))
                    .text_color(rgb(theme.accent_ink))
                    .child(svg().path(Icon::Check.path()).size(px(14.0)))
            } else {
                box_.bg(theme.scrim).border_color(rgb(theme.line))
            }
        })
}
