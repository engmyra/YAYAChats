//! The Calls place: the call history, newest first, missed calls in the
//! alert colour, back-to-back calls with the same person as one row.

use std::collections::HashSet;

use chrono::{Local, TimeZone as _};
use gpui::prelude::*;
use gpui::{
    App, Context, Entity, EventEmitter, FontWeight, SharedString, Window, div, px, rgb, svg,
};
use natizap_profiles::ProfilePictures;
use natizap_protocol::{CallOutcome, CallRecord, ChatId};
use natizap_ui::theme::{ActiveTheme as _, DISPLAY_FONT};
use natizap_ui::{
    AlertDialog, Button, ButtonVariant, Icon, Tr as _, avatar, call_length, dialog, fill,
};

use crate::group::CallGroup;
use crate::log::CallLog;
use crate::schedule_composer::{ScheduleComposer, ScheduleDropped, ScheduleWritten};

const AVATAR: f32 = 44.0;

/// The user picked a call: the app opens its chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallChatRequested(pub ChatId);

/// The user asked to call someone back from the history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallBackRequested {
    /// Who to call.
    pub peer: ChatId,
    /// With the camera on, as the call being returned was.
    pub video: bool,
}

/// The call history, in place of the chat list.
pub struct CallsPane {
    log: Entity<CallLog>,
    pictures: Entity<ProfilePictures>,
    /// Rows opened to show each call, by their newest call's id.
    open: HashSet<String>,
    /// The scheduled call being written, while the dialog shows.
    scheduling: Option<Entity<ScheduleComposer>>,
    /// The removal being confirmed, while its dialog shows
    /// (fix426).
    confirming: Option<Removal>,
}

/// A removal from Calls awaiting its confirmation (fix426): what
/// goes, and the words that name its scope before it happens.
#[derive(Clone)]
struct Removal {
    /// Records to remove; empty when `clear` takes them all.
    ids: Vec<String>,
    clear: bool,
    title: SharedString,
    description: SharedString,
    action: SharedString,
}

impl std::fmt::Debug for CallsPane {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CallsPane").finish_non_exhaustive()
    }
}

impl EventEmitter<CallChatRequested> for CallsPane {}
impl EventEmitter<CallBackRequested> for CallsPane {}
impl EventEmitter<ScheduleWritten> for CallsPane {}
impl EventEmitter<ScheduledJoinRequested> for CallsPane {}

/// The user pressed Join on an Upcoming scheduled call (fix382).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledJoinRequested {
    /// Who the call is with, as its row names them.
    pub peer: ChatId,
    /// The call link to join.
    pub link: String,
    /// With the camera on.
    pub video: bool,
    /// Joiners wait for approval (fix400), as this account's own
    /// Upcoming row remembers choosing.
    pub approval_required: bool,
}

impl CallsPane {
    /// Shows `log`'s calls.
    pub fn new(
        log: Entity<CallLog>,
        pictures: Entity<ProfilePictures>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&log, |_, _, cx| cx.notify()).detach();
        cx.observe(&pictures, |_, _, cx| cx.notify()).detach();
        Self {
            log,
            pictures,
            open: HashSet::new(),
            scheduling: None,
            confirming: None,
        }
    }

    /// The trash button on a row (fix426): asks first, naming
    /// what removal does and does not do, in `removal`'s words.
    fn remove_button(
        &self,
        id: String,
        tooltip: SharedString,
        removal: Removal,
        cx: &mut Context<Self>,
    ) -> Button {
        Button::new(SharedString::from(id))
            .icon(Icon::Trash)
            .variant(ButtonVariant::Ghost)
            .round()
            .tooltip(tooltip)
            .on_click(cx.listener(move |pane, _, _, cx| {
                // The row behind opens the chat.
                cx.stop_propagation();
                pane.confirming = Some(removal.clone());
                cx.notify();
            }))
    }

    /// The removal confirmation, while it shows (fix426).
    fn remove_dialog(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let removal = self.confirming.clone()?;
        let view = cx.weak_entity();
        let dismissing = view.clone();
        let cancel = view.clone();
        Some(
            AlertDialog::new(removal.title.clone(), move |_, cx| {
                let _ = dismissing.update(cx, |pane, cx| {
                    pane.confirming = None;
                    cx.notify();
                });
            })
            .over()
            .description(removal.description.clone())
            .action(cx.tr("Cancel"), ButtonVariant::Ghost, move |_, cx| {
                let _ = cancel.update(cx, |pane, cx| {
                    pane.confirming = None;
                    cx.notify();
                });
            })
            .action(
                removal.action.clone(),
                ButtonVariant::Danger,
                move |_, cx| {
                    let _ = view.update(cx, |pane, cx| {
                        pane.confirming = None;
                        if removal.clear {
                            pane.open.clear();
                            pane.log.update(cx, |log, cx| log.clear(cx));
                        } else {
                            pane.log.update(cx, |log, cx| log.remove(&removal.ids, cx));
                        }
                        cx.notify();
                    });
                },
            )
            .into_any_element(),
        )
    }

    /// One Upcoming scheduled call (fix382): its title, who it is
    /// with and when, and Join while it carries a link to join by.
    fn upcoming_row(&self, call: &CallRecord, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = *cx.theme();
        let chat = call.group.clone().unwrap_or_else(|| call.peer.clone());
        let organizer = self.log.read(cx).title(&chat);
        let picture = self
            .pictures
            .update(cx, |pictures, cx| pictures.picture(&chat, cx));
        let scheduled = call.scheduled.clone();
        let title = scheduled
            .as_ref()
            .map(|scheduled| scheduled.title.clone())
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| format!("{organizer}'s call"));
        let opening = chat.clone();
        let join = scheduled
            .as_ref()
            .and_then(|scheduled| scheduled.join_link.clone())
            .filter(|_| !scheduled.as_ref().is_some_and(|s| s.canceled))
            .map(|link| {
                let (peer, video) = (chat.clone(), call.video);
                let approval_required = scheduled
                    .as_ref()
                    .is_some_and(|scheduled| scheduled.approval_required);
                Button::new(SharedString::from(format!("join-{}", call.id)))
                    .label(cx.tr("Join"))
                    .icon(if video { Icon::Video } else { Icon::Call })
                    .variant(ButtonVariant::Primary)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.stop_propagation();
                        cx.emit(ScheduledJoinRequested {
                            peer: peer.clone(),
                            link: link.clone(),
                            video,
                            approval_required,
                        });
                    }))
            });
        let trash = self.remove_button(
            format!("upcoming-remove-{}", call.id),
            cx.tr("Remove this meeting").into(),
            Removal {
                ids: vec![call.id.clone()],
                clear: false,
                title: cx.tr("Remove this meeting?").into(),
                description: fill(
                    cx.tr(
                        "{name} is removed from Calls in this app only. The meeting \
                         is not cancelled for anyone else and stays on your phone, \
                         and this app stops watching for people waiting to join it.",
                    ),
                    &[("name", &title)],
                )
                .into(),
                action: cx.tr("Remove").into(),
            },
            cx,
        );
        div()
            .id(SharedString::from(format!("upcoming-{}", call.id)))
            .mx_2()
            .px_3()
            .py_2()
            .flex()
            .items_center()
            .gap_3()
            .rounded_lg()
            .cursor_pointer()
            .hover(|row| row.bg(theme.hover))
            .on_click(cx.listener(move |_, _, _, cx| {
                if opening.is_conversation() {
                    cx.emit(CallChatRequested(opening.clone()));
                }
            }))
            .child(avatar(chat.as_str(), &organizer, picture, px(AVATAR)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(title),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.5))
                            .text_color(rgb(theme.muted))
                            .child(
                                if scheduled
                                    .as_ref()
                                    .is_some_and(|scheduled| scheduled.approval_required)
                                {
                                    format!(
                                        "{organizer} \u{b7} {} \u{b7} {}",
                                        upcoming_when(call, cx),
                                        cx.tr("Need approval to join")
                                    )
                                } else {
                                    format!("{organizer} \u{b7} {}", upcoming_when(call, cx))
                                },
                            ),
                    ),
            )
            .children(join)
            .child(trash)
    }

    /// The schedule dialog, while it shows.
    fn schedule_dialog(&self, window: &Window, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let theme = *cx.theme();
        let composer = self.scheduling.clone()?;
        let view = cx.weak_entity();
        Some(
            dialog(
                window,
                composer,
                move |_, cx| {
                    let _ = view.update(cx, |pane, cx| {
                        pane.scheduling = None;
                        cx.notify();
                    });
                },
                theme,
            )
            .into_any_element(),
        )
    }

    fn row(&self, group: &CallGroup, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = *cx.theme();
        let call = group.latest().clone();
        let chat = call.group.clone().unwrap_or_else(|| call.peer.clone());
        let title = self.log.read(cx).title(&chat);
        let picture = self
            .pictures
            .update(cx, |pictures, cx| pictures.picture(&chat, cx));
        let count = group.calls.len();
        let opened = self.open.contains(&call.id);
        let missed = call.outcome == CallOutcome::Missed;
        let name = if count > 1 {
            format!("{title} ({count})")
        } else {
            title.to_string()
        };
        let (key, opening) = (call.id.clone(), chat.clone());
        let back = call_back(&call, cx);
        // The row's trash takes every call the row gathers
        // (fix426); opened, each call also has its own below.
        let group_removal = Removal {
            ids: group.calls.iter().map(|call| call.id.clone()).collect(),
            clear: false,
            title: if count > 1 {
                fill(
                    cx.tr("Remove {count} call records?"),
                    &[("count", &count.to_string())],
                )
                .into()
            } else {
                cx.tr("Remove this call record?").into()
            },
            description: if count > 1 {
                fill(
                    cx.tr(
                        "{count} calls with {name} are removed from Calls in this app \
                         only. They stay on your phone and in the chat.",
                    ),
                    &[("count", &count.to_string()), ("name", &title)],
                )
                .into()
            } else {
                fill(
                    cx.tr(
                        "{name} is removed from Calls in this app only. It stays on \
                         your phone and in the chat.",
                    ),
                    &[("name", &title)],
                )
                .into()
            },
            action: cx.tr("Remove").into(),
        };
        let group_trash = self.remove_button(
            format!("call-group-remove-{}", call.id),
            cx.tr(if count > 1 {
                "Remove these calls"
            } else {
                "Remove"
            })
            .into(),
            group_removal,
            cx,
        );
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .id(SharedString::from(format!("call-{}", call.id)))
                    .mx_2()
                    .px_3()
                    .py_2()
                    .flex()
                    .items_center()
                    .gap_3()
                    .rounded_lg()
                    .cursor_pointer()
                    .hover(|row| row.bg(theme.hover))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        if opening.is_conversation() {
                            cx.emit(CallChatRequested(opening.clone()));
                        }
                    }))
                    .child(avatar(chat.as_str(), &title, picture, px(AVATAR)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .when(missed && call.incoming, |name| {
                                        name.text_color(rgb(theme.alert))
                                    })
                                    .child(name),
                            )
                            .child(summary(&call, cx)),
                    )
                    .children(back)
                    .child(group_trash)
                    .when(count > 1, |row| {
                        row.child(
                            Button::new(SharedString::from(format!("call-more-{}", call.id)))
                                .icon(if opened {
                                    Icon::ChevronUp
                                } else {
                                    Icon::ChevronDown
                                })
                                .variant(ButtonVariant::Ghost)
                                .round()
                                .tooltip(cx.tr(if opened {
                                    "Show less"
                                } else {
                                    "Show each call"
                                }))
                                .on_click(cx.listener(move |pane, _, _, cx| {
                                    cx.stop_propagation();
                                    if !pane.open.remove(&key) {
                                        pane.open.insert(key.clone());
                                    }
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .when(opened, |row| {
                row.children(group.calls.iter().map(|call| {
                    let trash = self.remove_button(
                        format!("call-remove-{}", call.id),
                        cx.tr("Remove").into(),
                        Removal {
                            ids: vec![call.id.clone()],
                            clear: false,
                            title: cx.tr("Remove this call record?").into(),
                            description: fill(
                                cx.tr("{name} is removed from Calls in this app only. It \
                                     stays on your phone and in the chat."),
                                &[("name", &title)],
                            )
                            .into(),
                            action: cx.tr("Remove").into(),
                        },
                        cx,
                    );
                    div()
                        .pl(px(AVATAR + 40.0))
                        .pr_2()
                        .pb_1()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().flex_1().min_w_0().child(summary(call, cx)))
                        .child(trash)
                }))
            })
    }
}

/// The button that calls `call`'s person back, the way they called; none
/// for a group call, which is answered on the phone for now.
fn call_back(call: &CallRecord, cx: &mut Context<CallsPane>) -> Option<Button> {
    if call.group.is_some() || !call.peer.is_conversation() {
        return None;
    }
    let (peer, video) = (call.peer.clone(), call.video);
    Some(
        Button::new(SharedString::from(format!("call-back-{}", call.id)))
            .icon(if video { Icon::Video } else { Icon::Call })
            .variant(ButtonVariant::Ghost)
            .round()
            .tooltip(cx.tr(if video { "Video call" } else { "Voice call" }))
            .on_click(cx.listener(move |_, _, _, cx| {
                // The row behind opens the chat.
                cx.stop_propagation();
                cx.emit(CallBackRequested {
                    peer: peer.clone(),
                    video,
                });
            })),
    )
}

impl Render for CallsPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let upcoming: Vec<_> = self
            .log
            .read(cx)
            .upcoming()
            .iter()
            .map(|call| self.upcoming_row(call, cx).into_any_element())
            .collect();
        let groups = self.log.read(cx).groups();
        let rows: Vec<_> = groups
            .iter()
            .map(|group| self.row(group, cx).into_any_element())
            .collect();
        let empty = rows.is_empty() && upcoming.is_empty();
        let dialog = self.schedule_dialog(window, cx);
        let remove_dialog = self.remove_dialog(cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .text_color(rgb(theme.text))
            .child(
                div()
                    .px_5()
                    .pt_4()
                    .pb_2()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .font_family(DISPLAY_FONT)
                            .text_size(px(24.0))
                            .font_weight(FontWeight::BOLD)
                            .child(cx.tr("Calls")),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .when(!empty, |buttons| {
                                buttons.child(
                                    Button::new("clear-calls")
                                        .label(cx.tr("Clear all"))
                                        .icon(Icon::Trash)
                                        .variant(ButtonVariant::Ghost)
                                        .on_click(cx.listener(|pane, _, _, cx| {
                                            pane.confirming = Some(Removal {
                                                ids: Vec::new(),
                                                clear: true,
                                                title: cx.tr("Clear all call records?").into(),
                                                description: cx
                                                    .tr("Every call and meeting record is \
                                                         removed from Calls in this app \
                                                         only. Nothing is cancelled for \
                                                         anyone else, records stay on \
                                                         your phone, and this app stops \
                                                         watching for people waiting to \
                                                         join meetings. New calls show \
                                                         as usual.")
                                                    .into(),
                                                action: cx.tr("Clear all").into(),
                                            });
                                            cx.notify();
                                        })),
                                )
                            })
                            .child(
                                Button::new("schedule-call")
                                    .label(cx.tr("Schedule"))
                                    .icon(Icon::Calendar)
                                    .variant(ButtonVariant::Secondary)
                                    .on_click(cx.listener(|pane, _, window, cx| {
                                        let composer =
                                            cx.new(|cx| ScheduleComposer::new(window, cx));
                                        cx.subscribe(
                                            &composer,
                                            |pane, _, written: &ScheduleWritten, cx| {
                                                pane.scheduling = None;
                                                cx.emit(written.clone());
                                                cx.notify();
                                            },
                                        )
                                        .detach();
                                        cx.subscribe(
                                            &composer,
                                            |pane, _, _: &ScheduleDropped, cx| {
                                                pane.scheduling = None;
                                                cx.notify();
                                            },
                                        )
                                        .detach();
                                        pane.scheduling = Some(composer);
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .id("call-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .pb_3()
                    .when(!upcoming.is_empty(), |list| {
                        list.child(
                            div()
                                .px_5()
                                .pt_2()
                                .pb_1()
                                .text_size(px(13.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme.muted))
                                .child(cx.tr("Upcoming")),
                        )
                        .children(upcoming)
                        .child(
                            div()
                                .px_5()
                                .pt_3()
                                .pb_1()
                                .text_size(px(13.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme.muted))
                                .child(cx.tr("Recent")),
                        )
                    })
                    .children(rows)
                    .when(empty, |list| {
                        list.child(
                            div()
                                .px_5()
                                .pt_6()
                                .text_size(px(13.5))
                                .text_color(rgb(theme.muted))
                                .child(cx.tr("No calls yet.")),
                        )
                    }),
            )
            .children(dialog)
            .children(remove_dialog)
    }
}

/// When an Upcoming call is: "Today \u{b7} 8:30 - 9:00 PM", the day
/// named when it is not today (fix382).
fn upcoming_when(call: &CallRecord, cx: &App) -> String {
    let Some(start) = Local.timestamp_opt(call.at, 0).single() else {
        return String::new();
    };
    let today = Local::now().date_naive();
    let day = if start.date_naive() == today {
        cx.tr("Today").to_owned()
    } else if start.date_naive() == today + chrono::Duration::days(1) {
        cx.tr("Tomorrow").to_owned()
    } else {
        start.format("%a, %b %-d").to_string()
    };
    match call
        .scheduled
        .as_ref()
        .and_then(|scheduled| scheduled.end)
        .and_then(|end| Local.timestamp_opt(end, 0).single())
    {
        Some(end) if end.date_naive() == start.date_naive() => format!(
            "{day} \u{b7} {} - {}",
            start.format("%-I:%M"),
            end.format("%-I:%M %p")
        ),
        _ => format!("{day} \u{b7} {}", start.format("%-I:%M %p")),
    }
}

/// One call's line: which way it went, voice or video, when, and how long.
fn summary(call: &CallRecord, cx: &App) -> impl IntoElement + use<> {
    let theme = *cx.theme();
    let missed = call.outcome == CallOutcome::Missed;
    let (icon, word) = match (call.incoming, call.outcome) {
        (true, CallOutcome::Missed) => (Icon::CallMissed, "Missed"),
        (true, CallOutcome::Declined) => (Icon::CallMissed, "Declined"),
        (true, CallOutcome::Answered) => (Icon::Call, "Incoming"),
        (true, CallOutcome::AnsweredElsewhere) => (Icon::Call, "Answered elsewhere"),
        (false, CallOutcome::Missed) => (Icon::Call, "Not answered"),
        (false, CallOutcome::Declined) => (Icon::Call, "Declined"),
        (false, CallOutcome::Answered | CallOutcome::AnsweredElsewhere) => (Icon::Call, "Outgoing"),
        (_, CallOutcome::Upcoming) => (Icon::Calendar, "Scheduled"),
    };
    let kind = cx.tr(if call.video { "Video" } else { "Voice" });
    let word = cx.tr(word);
    let length = call
        .seconds
        .map(|seconds| format!(" · {}", call_length(seconds)));
    div()
        .flex()
        .items_center()
        .gap_1p5()
        .text_size(px(12.5))
        .text_color(rgb(theme.muted))
        .child(
            svg()
                .path(if call.video {
                    Icon::Video.path()
                } else {
                    icon.path()
                })
                .size(px(14.0))
                .flex_none()
                .text_color(rgb(if missed && call.incoming {
                    theme.alert
                } else {
                    theme.muted
                })),
        )
        .child(div().min_w_0().truncate().child(format!(
            "{kind} · {word} · {}{}",
            when(call.at),
            length.unwrap_or_default()
        )))
}

/// When a call rang: the time today, else the date and time.
fn when(at: i64) -> String {
    let Some(rang) = Local.timestamp_opt(at, 0).single() else {
        return String::new();
    };
    if rang.date_naive() == Local::now().date_naive() {
        rang.format("%H:%M").to_string()
    } else {
        rang.format("%d/%m %H:%M").to_string()
    }
}
