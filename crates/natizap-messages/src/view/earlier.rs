//! The way to messages older than those the chat shows: the next ones
//! kept here load as the list reaches its top, and past them a button
//! over the first message asks the phone for more.

use gpui::prelude::*;
use gpui::{AnyElement, App, Context, WeakEntity, div};
use natizap_ui::{Button, ButtonVariant, Tr as _};

use super::ConversationView;
use crate::log::{Blank, Earlier};

impl ConversationView {
    /// The list reached its top: the messages kept here before those
    /// shown load on their own; the phone is asked only with a click.
    pub(super) fn reached_top(&mut self, cx: &mut Context<Self>) {
        let pane = self.pane;
        if self.log.read(cx).earlier(pane) == Some(Earlier::Stored) {
            self.log.update(cx, |log, cx| log.go_back(pane, cx));
        }
    }
}

/// `first`, the list's first row when `earlier` is given, under a button asking the phone for
/// older messages once this computer keeps none, or word that it was
/// asked. It scrolls with the messages, so it never covers one.
pub(super) fn above_first(
    first: AnyElement,
    earlier: Option<Earlier>,
    view: &WeakEntity<ConversationView>,
    cx: &App,
) -> AnyElement {
    let asking = match earlier {
        None | Some(Earlier::Stored) => return first,
        Some(Earlier::OnPhone) => false,
        Some(Earlier::Asking) => true,
    };
    let label = if asking {
        "Asking your phone…"
    } else {
        "Load earlier messages from your phone"
    };
    // Asking, it stays the same size, so the rows under it do not move.
    let control = Button::new("earlier-from-phone")
        .label(cx.tr(label))
        .variant(ButtonVariant::Secondary)
        .round()
        .on_click({
            let view = view.clone();
            move |_, _, cx| {
                let _ = view.update(cx, |view, cx| {
                    let pane = view.pane;
                    view.log.update(cx, |log, cx| log.go_back(pane, cx));
                });
            }
        });
    div()
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .child(div().pt_2().pb_1().child(control))
        .child(first)
        .into_any_element()
}

/// What a chat with nothing to show says instead of standing blank:
/// that it is loading, or that no messages are kept here, with the
/// button that asks the phone for its history.
pub(super) fn blank_pane(
    blank: Blank,
    view: &WeakEntity<ConversationView>,
    cx: &App,
) -> AnyElement {
    let theme = *natizap_ui::theme::ActiveTheme::theme(cx);
    let stuck = matches!(blank, Blank::Stuck(_));
    let empty = matches!(blank, Blank::Empty(..));
    let (title, note, button): (&str, Option<gpui::SharedString>, Option<&str>) = match blank {
        Blank::Loading => ("Loading messages…", None, None),
        Blank::Stuck(diag) => (
            "Messages are taking long to load",
            Some(diag.unwrap_or_else(|| {
                cx.tr("The local message store has not answered yet. Your messages are kept in the natizap data folder; retrying reads them again.")
                    .into()
            })),
            Some("Retry"),
        ),
        Blank::Empty(Earlier::Asking, diag) => (
            "No messages yet",
            Some(diag.unwrap_or_else(|| {
                cx.tr("Asking your phone for this chat's history…").into()
            })),
            None,
        ),
        Blank::Empty(_, diag) => (
            "No messages yet",
            Some(diag.unwrap_or_else(|| {
                cx.tr("Nothing from this chat is kept on this computer yet.")
                    .into()
            })),
            Some("Load earlier history"),
        ),
    };
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap_2()
                .max_w(gpui::px(360.0))
                .px_6()
                .py_5()
                .rounded_xl()
                .bg(gpui::rgb(theme.panel))
                .border_1()
                .border_color(gpui::rgb(theme.line))
                .child(
                    div()
                        .text_base()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(gpui::rgb(theme.text))
                        .child(cx.tr(title)),
                )
                .children(note.map(|note| {
                    div()
                        .text_sm()
                        .text_center()
                        .text_color(gpui::rgb(theme.muted))
                        .child(note)
                }))
                .children(button.map(|label| {
                    Button::new("blank-load-history")
                        .label(cx.tr(label))
                        .variant(ButtonVariant::Primary)
                        .round()
                        .on_click({
                            let view = view.clone();
                            move |_, _, cx| {
                                let _ = view.update(cx, |view, cx| {
                                    let pane = view.pane;
                                    view.log.update(cx, |log, cx| {
                                        if stuck {
                                            log.reopen(pane, cx);
                                        } else {
                                            log.go_back(pane, cx);
                                        }
                                    });
                                });
                            }
                        })
                }))
                .children((stuck || empty).then(|| {
                    let view = view.clone();
                    Button::new("blank-copy-diagnostics")
                        .label(cx.tr("Copy diagnostics"))
                        .variant(ButtonVariant::Secondary)
                        .round()
                        .on_click(move |_, _, cx| {
                            let _ = view.update(cx, |view, cx| {
                                let pane = view.pane;
                                let report = view.log.read(cx).diagnostics(pane, cx);
                                cx.spawn(async move |_, cx| {
                                    let report = report.await;
                                    let _ = cx.update(|cx| {
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                            report,
                                        ));
                                    });
                                })
                                .detach();
                            });
                        })
                }))
                .children(stuck.then(|| {
                    let view = view.clone();
                    Button::new("blank-open-data-folder")
                        .label(cx.tr("Open data folder"))
                        .variant(ButtonVariant::Secondary)
                        .round()
                        .on_click(move |_, _, cx| {
                            let _ = view.update(cx, |view, cx| {
                                let dir = view.log.read(cx).store_dir();
                                cx.reveal_path(&dir);
                            });
                        })
                })),
        )
        .into_any_element()
}
