//! Being reminded of a message: its menu asks when, a bell beside its time
//! says one waits, and the app is told when it rings.

use chrono::{DateTime, Datelike as _, Duration, Local, NaiveDateTime, TimeZone as _};
use gpui::prelude::*;
use gpui::{App, Context, WeakEntity, div, px, rgb};
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{AlertDialog, ButtonVariant, Icon, Menu, Tr as _, fill};

use super::ConversationView;
use super::message_menu::MessagePopup;
use super::scheduling::{later_choices, when};
use crate::items::{Body, Bubble};

impl ConversationView {
    /// Remind me, or Cancel reminder once one waits, at `waiting`.
    pub(super) fn with_reminder(
        menu: Menu,
        bubble: &Bubble,
        waiting: Option<i64>,
        view: &WeakEntity<Self>,
        cx: &App,
    ) -> Menu {
        let view = view.clone();
        let id = bubble.id.clone();
        if let Some(at) = waiting {
            let label = fill(
                cx.tr("Cancel reminder ({when})"),
                &[("when", &when(at, Local::now(), |text| cx.tr(text)))],
            );
            return menu.action(Icon::Bell, label, move |_, cx| {
                let _ = view.update(cx, |view, cx| {
                    view.close_message_popup(cx);
                    view.log.update(cx, |log, cx| log.forget_reminder(&id, cx));
                });
            });
        }
        menu.action(Icon::Bell, cx.tr("Remind me"), move |_, cx| {
            let _ = view.update(cx, |view, cx| {
                view.message_popup = Some(MessagePopup::Reminding(id.clone()));
                cx.notify();
            });
        })
    }

    /// Add to Tasks: the message becomes a task linked to this chat.
    pub(super) fn with_task(
        menu: Menu,
        bubble: &Bubble,
        view: &WeakEntity<Self>,
        cx: &App,
    ) -> Menu {
        let view = view.clone();
        let id = bubble.id.to_string();
        let title = summary(bubble, cx);
        menu.action(Icon::Tasks, cx.tr("Add to Tasks"), move |_, cx| {
            let _ = view.update(cx, |view, cx| {
                view.close_message_popup(cx);
                let pane = view.pane;
                view.log.update(cx, |log, cx| {
                    log.request_task(pane, id.clone(), title.clone(), cx);
                });
            });
        })
    }

    /// When to be reminded: the times offered to send a message later.
    pub(super) fn remind_dialog(&self, bubble: &Bubble, cx: &mut Context<Self>) -> AlertDialog {
        let view = cx.weak_entity();
        let close = {
            let view = view.clone();
            move |_: &mut gpui::Window, cx: &mut App| {
                let _ = view.update(cx, ConversationView::close_message_popup);
            }
        };
        let summary = summary(bubble, cx);
        let theme = *cx.theme();
        let hint = if self.reminder_bad {
            "That is not a future date and time. Pick one on the calendar, or write it like 2026-12-31 09:00."
        } else {
            "Pick a day and time, or write one like 2026-12-31 09:00, then pick Custom."
        };
        let mut dialog = AlertDialog::new(cx.tr("Remind me of this message"), close.clone())
            .description(cx.tr("YAYAChats tells you, even with the window closed."))
            .body(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(self.reminder_picker.clone())
                    .child(
                        div()
                            .px_3()
                            .h(px(36.0))
                            .flex()
                            .items_center()
                            .rounded_full()
                            .bg(rgb(theme.raised))
                            .text_size(px(14.0))
                            .child(div().flex_1().min_w_0().child(self.reminder_at.clone())),
                    )
                    .child(
                        div()
                            .px_2()
                            .text_size(px(12.5))
                            .text_color(rgb(if self.reminder_bad {
                                theme.alert
                            } else {
                                theme.muted
                            }))
                            .child(cx.tr(hint)),
                    )
                    .child(crate::manager::repeat_selector(self.reminder_repeat, cx, {
                        let view = view.clone();
                        move |repeat, _: &mut gpui::Window, cx: &mut App| {
                            let _ = view.update(cx, |this, cx| {
                                this.reminder_repeat = repeat;
                                cx.notify();
                            });
                        }
                    })),
            )
            .action(cx.tr("Cancel"), ButtonVariant::Ghost, close);
        for (label, at) in later_choices(Local::now()) {
            let (view, id, summary) = (view.clone(), bubble.id.to_string(), summary.clone());
            dialog = dialog.action(cx.tr(label), ButtonVariant::Secondary, move |_, cx| {
                let _ = view.update(cx, |view, cx| {
                    view.close_message_popup(cx);
                    let (pane, repeat) = (view.pane, view.reminder_repeat);
                    view.log.update(cx, |log, cx| {
                        log.remind(pane, id.clone(), summary.clone(), at, repeat, cx);
                    });
                });
            });
        }
        let (view, id) = (view.clone(), bubble.id.to_string());
        dialog.action(cx.tr("Custom…"), ButtonVariant::Primary, move |_, cx| {
            let _ = view.update(cx, |view, cx| {
                let typed = view.reminder_at.read(cx).text().trim().to_owned();
                let picked = if typed.is_empty() {
                    view.reminder_picker
                        .read(cx)
                        .timestamp()
                        .filter(|at| *at > Local::now().timestamp())
                } else {
                    custom_time(&typed, Local::now())
                };
                match picked {
                    Some(at) => {
                        view.reminder_bad = false;
                        view.close_message_popup(cx);
                        let (pane, repeat) = (view.pane, view.reminder_repeat);
                        view.log.update(cx, |log, cx| {
                            log.remind(pane, id.clone(), summary.clone(), at, repeat, cx);
                        });
                    }
                    None => {
                        view.reminder_bad = true;
                        cx.notify();
                    }
                }
            });
        })
    }
}

/// The future time `typed` names: `2026-12-31 09:00`, `31/12/2026 09:00`,
/// `31/12 09:00` (this year, else next) or `09:00` (today, else tomorrow).
fn custom_time(typed: &str, now: DateTime<Local>) -> Option<i64> {
    let naive = ["%Y-%m-%d %H:%M", "%d/%m/%Y %H:%M", "%Y-%m-%d %H:%M:%S"]
        .into_iter()
        .find_map(|format| NaiveDateTime::parse_from_str(typed, format).ok())
        .or_else(|| {
            NaiveDateTime::parse_from_str(&format!("{} {typed}", now.year()), "%Y %d/%m %H:%M")
                .ok()
                .filter(|time| *time > now.naive_local())
                .or_else(|| {
                    NaiveDateTime::parse_from_str(
                        &format!("{} {typed}", now.year() + 1),
                        "%Y %d/%m %H:%M",
                    )
                    .ok()
                })
        })
        .or_else(|| {
            let time = chrono::NaiveTime::parse_from_str(typed, "%H:%M").ok()?;
            let today = now.date_naive().and_time(time);
            Some(if today > now.naive_local() {
                today
            } else {
                today + Duration::days(1)
            })
        })?;
    let at = Local.from_local_datetime(&naive).earliest()?.timestamp();
    (at > now.timestamp()).then_some(at)
}

/// What a reminder says of `bubble`: its text, else what it is.
fn summary(bubble: &Bubble, cx: &App) -> String {
    match &bubble.body {
        Body::Content {
            text: Some(text), ..
        } => text.text.to_string(),
        Body::Content {
            media: Some(media), ..
        } => cx.tr(media).to_owned(),
        _ => cx.tr("Message").to_owned(),
    }
}
