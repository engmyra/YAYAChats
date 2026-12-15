//! The pinned messages over a conversation, as Telegram keeps
//! them: a bar under the header showing one pin at a time, its
//! segments saying which of how many, a click going to the pin
//! shown and moving the bar on to the next older one, round and
//! round; and the list the bar opens, every pin in the chat,
//! newest first, each a click away and unpinnable there.

use gpui::prelude::*;
use gpui::{Context, Div, FontWeight, SharedString, Stateful, div, px, rgb, svg};
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{Button, ButtonSize, ButtonVariant, Icon, Tr as _, fill};

use super::ConversationView;
use super::header::PINNED_HEIGHT;
use crate::day::short_day;
use crate::log::Pinned;

/// Which pin the bar shows after the one at `current` of `count`
/// is gone to: the next older, wrapping from the oldest back to
/// the newest.
fn next_pinned(current: usize, count: usize) -> usize {
    if count == 0 { 0 } else { (current + 1) % count }
}

impl ConversationView {
    /// Goes to the pin the bar shows and moves the bar on to the
    /// next older pin, so repeated clicks cycle through them all.
    fn cycle_pinned(&mut self, cx: &mut Context<Self>) {
        let pinned = self.log.read(cx).pinned(self.pane).to_vec();
        if pinned.is_empty() {
            return;
        }
        let current = self.pinned_index.min(pinned.len() - 1);
        let pin = &pinned[current];
        self.go_to_pinned(&pin.id, Some(pin.sent_at), cx);
        self.pinned_index = next_pinned(current, pinned.len());
        cx.notify();
    }

    /// The pinned bar under the header, when the chat has pins:
    /// the segments, which pin of how many it shows, and that
    /// pin's words. A click cycles; the button at its end opens
    /// the list of them all.
    pub(super) fn pinned_bar(
        &self,
        pinned: &[Pinned],
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let current = self.pinned_index.min(pinned.len().checked_sub(1)?);
        let pin = &pinned[current];
        let theme = *cx.theme();
        let segments = div()
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(2.0))
            .h(px(26.0))
            .flex_none()
            .children((0..pinned.len()).map(|index| {
                div()
                    .w(px(3.0))
                    .flex_1()
                    .min_h(px(4.0))
                    .rounded_full()
                    .bg(rgb(if index == current {
                        theme.accent
                    } else {
                        theme.line
                    }))
            }));
        let title = if pinned.len() == 1 {
            cx.tr("Pinned message").to_owned()
        } else {
            fill(
                cx.tr("Pinned messages · {current}/{count}"),
                &[
                    ("current", &(current + 1).to_string()),
                    ("count", &pinned.len().to_string()),
                ],
            )
        };
        Some(
            div()
                .id("pinned")
                .h(px(PINNED_HEIGHT))
                .flex_none()
                .flex()
                .items_center()
                .gap_3()
                .mx_3()
                .pl_4()
                .pr_1p5()
                .rounded_full()
                .bg(theme.glass_fill())
                .map(|bar| theme.glass(bar))
                .cursor_pointer()
                .hover(|bar| bar.bg(rgb(theme.raised)))
                .on_click(cx.listener(|this, _, _, cx| this.cycle_pinned(cx)))
                .child(segments)
                .child(
                    svg()
                        .path(Icon::Pin.path())
                        .size(px(15.0))
                        .flex_none()
                        .text_color(rgb(theme.muted)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme.accent))
                                .truncate()
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(px(13.5))
                                .text_color(rgb(theme.text))
                                .truncate()
                                .child(pin.text.read(|text| cx.tr(text))),
                        ),
                )
                .child(
                    Button::new("pinned-list-toggle")
                        .icon(if self.pinned_list {
                            Icon::ChevronUp
                        } else {
                            Icon::ChevronDown
                        })
                        .label(pinned.len().to_string())
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Ghost)
                        .round()
                        .selected(self.pinned_list)
                        .tooltip(cx.tr("Pinned messages"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.pinned_list = !this.pinned_list;
                            cx.notify();
                        })),
                ),
        )
    }

    /// Every pin in the chat, newest first, under the bar while
    /// the list is open: a row goes to its pin, and its button
    /// unpins it where it stands.
    pub(super) fn pinned_list_card(
        &self,
        pinned: &[Pinned],
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        if !self.pinned_list || pinned.is_empty() {
            return None;
        }
        let theme = *cx.theme();
        let current = self.pinned_index.min(pinned.len() - 1);
        let rows: Vec<_> = pinned
            .iter()
            .enumerate()
            .map(|(index, pin)| {
                let (id, sent_at) = (pin.id.to_string(), pin.sent_at);
                let (unpin_id, from_me, participant) =
                    (pin.id.to_string(), pin.from_me, pin.participant.clone());
                div()
                    .id(SharedString::from(format!("pinned-row-{index}")))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1p5()
                    .rounded_lg()
                    .cursor_pointer()
                    .when(index == current, |row| row.bg(rgb(theme.raised)))
                    .hover(|row| row.bg(rgb(theme.raised)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.pinned_index = index;
                        this.pinned_list = false;
                        this.go_to_pinned(&id, Some(sent_at), cx);
                        cx.notify();
                    }))
                    .child(
                        svg()
                            .path(Icon::Pin.path())
                            .size(px(14.0))
                            .flex_none()
                            .text_color(rgb(if index == current {
                                theme.accent
                            } else {
                                theme.muted
                            })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.5))
                            .text_color(rgb(theme.text))
                            .truncate()
                            .child(pin.text.read(|text| cx.tr(text))),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(11.5))
                            .text_color(rgb(theme.muted))
                            .child(short_day(pin.sent_at, cx)),
                    )
                    .child(
                        Button::new(SharedString::from(format!("pinned-unpin-{index}")))
                            .icon(Icon::Close)
                            .size(ButtonSize::Small)
                            .variant(ButtonVariant::Ghost)
                            .round()
                            .tooltip(cx.tr("Unpin"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                let pane = this.pane;
                                this.log.update(cx, |log, cx| {
                                    log.set_pinned(
                                        pane,
                                        unpin_id.clone(),
                                        from_me,
                                        participant.as_ref(),
                                        None,
                                        cx,
                                    );
                                });
                                cx.notify();
                            })),
                    )
            })
            .collect();
        Some(
            div()
                .id("pinned-list")
                .mx_3()
                .p_2()
                .flex()
                .flex_col()
                .gap_0p5()
                .max_h(px(320.0))
                .overflow_y_scroll()
                .rounded_xl()
                .bg(theme.glass_fill())
                .map(|card| theme.glass(card))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_2()
                        .py_1()
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme.text))
                                .child(fill(
                                    cx.tr("Pinned messages · {count}"),
                                    &[("count", &pinned.len().to_string())],
                                )),
                        )
                        .child(
                            Button::new("pinned-list-close")
                                .icon(Icon::Close)
                                .size(ButtonSize::Small)
                                .variant(ButtonVariant::Ghost)
                                .round()
                                .tooltip(cx.tr("Close"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.pinned_list = false;
                                    cx.notify();
                                })),
                        ),
                )
                .children(rows),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::next_pinned;

    #[test]
    fn cycling_walks_the_pins_and_wraps() {
        // Newest first: 0, 1, 2, then back to the newest.
        assert_eq!(next_pinned(0, 3), 1);
        assert_eq!(next_pinned(1, 3), 2);
        assert_eq!(next_pinned(2, 3), 0);
        assert_eq!(next_pinned(0, 1), 0);
        assert_eq!(next_pinned(0, 0), 0);
    }
}
