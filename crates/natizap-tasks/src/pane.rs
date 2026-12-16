//! The Tasks place: add a task, see what is open, overdue and done,
//! and open the chat a task came from.

use chrono::{Local, TimeZone as _};
use gpui::prelude::*;
use gpui::{
    Context, Div, ElementId, Entity, EventEmitter, FontWeight, SharedString, Stateful, Window, div,
    px, rgb, svg,
};
use natizap_protocol::ChatId;
use natizap_ui::theme::{ActiveTheme as _, DISPLAY_FONT, Theme};
use natizap_ui::{
    Button, ButtonSize, ButtonVariant, DateTimePicker, Icon, Submitted, TextInput, Tr as _, fill,
};

use crate::book::{ChecklistItem, NewTask, Priority, Status, Task, TaskBook, unix_now};

/// The user picked a task's chat: the app opens it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskChatRequested(pub ChatId);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Filter {
    #[default]
    Open,
    Overdue,
    High,
    Done,
    All,
}

impl Filter {
    fn label(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Overdue => "Overdue",
            Self::High => "High",
            Self::Done => "Done",
            Self::All => "All",
        }
    }

    fn keeps(self, task: &Task, now: i64) -> bool {
        match self {
            Self::Open => task.status != Status::Done,
            Self::Overdue => task.overdue(now),
            Self::High => task.priority == Priority::High && task.status != Status::Done,
            Self::Done => task.status == Status::Done,
            Self::All => true,
        }
    }
}

/// The tasks, in place of the chat list.
pub struct TasksPane {
    book: Entity<TaskBook>,
    adding: Entity<TextInput>,
    assignee: Entity<TextInput>,
    checklist: Entity<TextInput>,
    filter: Filter,
    selected: Option<i64>,
    new_priority: Priority,
    new_due: Option<i64>,
    picking: Option<Entity<DateTimePicker>>,
}

impl std::fmt::Debug for TasksPane {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TasksPane").finish_non_exhaustive()
    }
}

impl EventEmitter<TaskChatRequested> for TasksPane {}

impl TasksPane {
    /// Shows `book` in `window`.
    pub fn new(book: Entity<TaskBook>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&book, |_, _, cx| cx.notify()).detach();
        let adding = cx.new(|cx| TextInput::new("Add a task", cx));
        cx.subscribe_in(&adding, window, Self::submit).detach();
        let assignee = cx.new(|cx| TextInput::new("Assign to (name)", cx));
        let checklist = cx.new(|cx| TextInput::new("Add a checklist line", cx));
        cx.subscribe_in(&checklist, window, Self::submit_checklist)
            .detach();
        Self {
            book,
            adding,
            assignee,
            checklist,
            filter: Filter::Open,
            selected: None,
            new_priority: Priority::Normal,
            new_due: None,
            picking: None,
        }
    }

    fn submit(
        &mut self,
        _: &Entity<TextInput>,
        Submitted(text): &Submitted,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let assignee = self.assignee.read(cx).text().trim().to_owned();
        let task = NewTask {
            title: text.clone(),
            assignee,
            due_at: self.new_due,
            priority: self.new_priority,
            ..NewTask::default()
        };
        let added = self.book.update(cx, |book, cx| book.add(task, cx));
        if added.is_some() {
            self.selected = added;
            self.new_due = None;
            self.picking = None;
            self.adding.update(cx, |input, cx| input.clear(window, cx));
            self.assignee
                .update(cx, |input, cx| input.clear(window, cx));
            cx.notify();
        }
    }

    fn submit_checklist(
        &mut self,
        _: &Entity<TextInput>,
        Submitted(text): &Submitted,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = text.trim().to_owned();
        let Some(id) = self.selected else { return };
        if text.is_empty() {
            return;
        }
        self.book.update(cx, |book, cx| {
            book.update(
                id,
                |task| {
                    task.checklist.push(ChecklistItem { text, done: false });
                },
                cx,
            );
        });
        self.checklist
            .update(cx, |input, cx| input.clear(window, cx));
    }

    fn field(&self, input: &Entity<TextInput>, theme: Theme) -> Div {
        div()
            .px_3()
            .h(px(36.0))
            .flex()
            .items_center()
            .gap_2()
            .rounded_full()
            .bg(rgb(theme.raised))
            .text_size(px(14.0))
            .child(div().flex_1().min_w_0().child(input.clone()))
    }

    fn chip(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        chosen: bool,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Button {
        Button::new(id)
            .label(label)
            .size(ButtonSize::Small)
            .variant(if chosen {
                ButtonVariant::Primary
            } else {
                ButtonVariant::Secondary
            })
            .on_click(cx.listener(move |pane, _, window, cx| {
                cx.stop_propagation();
                on_click(pane, window, cx);
            }))
    }

    fn add_area(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let mut priorities = div().flex().gap_1().flex_wrap();
        for priority in [Priority::Low, Priority::Normal, Priority::High] {
            priorities = priorities.child(self.chip(
                format!("task-new-priority-{}", priority.label()),
                cx.tr(priority.label()),
                self.new_priority == priority,
                move |pane, _, cx| {
                    pane.new_priority = priority;
                    cx.notify();
                },
                cx,
            ));
        }
        let due_label = match self.new_due {
            Some(at) => fill(cx.tr("Due {when}"), &[("when", &when_label(at))]),
            None => cx.tr("Set due time").to_owned(),
        };
        div()
            .px_3()
            .flex()
            .flex_col()
            .gap_2()
            .child(self.field(&self.adding, theme))
            .child(self.field(&self.assignee, theme))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(priorities)
                    .child(
                        Button::new("task-new-due")
                            .icon(Icon::Calendar)
                            .label(due_label)
                            .size(ButtonSize::Small)
                            .variant(ButtonVariant::Secondary)
                            .selected(self.picking.is_some())
                            .on_click(cx.listener(|pane, _, _, cx| {
                                pane.picking = if pane.picking.is_some() {
                                    None
                                } else {
                                    Some(cx.new(|_| DateTimePicker::soon()))
                                };
                                cx.notify();
                            })),
                    )
                    .when(self.new_due.is_some(), |row| {
                        row.child(
                            Button::new("task-new-due-clear")
                                .label(cx.tr("No due time"))
                                .size(ButtonSize::Small)
                                .variant(ButtonVariant::Ghost)
                                .on_click(cx.listener(|pane, _, _, cx| {
                                    pane.new_due = None;
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .children(self.picking.clone().map(|picker| {
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .child(picker)
                    .child(
                        Button::new("task-due-apply")
                            .label(cx.tr("Use this due time"))
                            .variant(ButtonVariant::Primary)
                            .on_click(cx.listener(|pane, _, _, cx| pane.apply_due(cx))),
                    )
            }))
            .child(
                div()
                    .px_2()
                    .text_size(px(12.0))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("Enter adds the task. The reminder rings at the due time.")),
            )
    }

    /// The picked time becomes the selected task's due time, or the
    /// next new task's when none is selected.
    fn apply_due(&mut self, cx: &mut Context<Self>) {
        let Some(picker) = &self.picking else { return };
        let Some(at) = picker.read(cx).timestamp() else {
            return;
        };
        if let Some(id) = self.selected {
            self.book.update(cx, |book, cx| {
                book.update(id, |task| task.due_at = Some(at), cx);
            });
        } else {
            self.new_due = Some(at);
        }
        self.picking = None;
        cx.notify();
    }

    fn filters(&self, cx: &mut Context<Self>) -> Div {
        let mut row = div().px_3().flex().gap_1().flex_wrap();
        for filter in [
            Filter::Open,
            Filter::Overdue,
            Filter::High,
            Filter::Done,
            Filter::All,
        ] {
            row = row.child(self.chip(
                format!("task-filter-{}", filter.label()),
                cx.tr(filter.label()),
                self.filter == filter,
                move |pane, _, cx| {
                    pane.filter = filter;
                    cx.notify();
                },
                cx,
            ));
        }
        row
    }

    fn row(&self, task: &Task, now: i64, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = *cx.theme();
        let id = task.id;
        let done = task.status == Status::Done;
        let selected = self.selected == Some(id);
        let book = self.book.read(cx);
        let mut meta = Vec::new();
        if !task.assignee.is_empty() {
            meta.push(fill(cx.tr("For {name}"), &[("name", &task.assignee)]));
        }
        if let Some(at) = task.due_at {
            meta.push(fill(cx.tr("Due {when}"), &[("when", &when_label(at))]));
        }
        if let Some(chat) = &task.chat {
            meta.push(book.name(chat).to_string());
        }
        let (checked, total) = task.checklist_done();
        if total > 0 {
            meta.push(format!("{checked}/{total}"));
        }
        let chat = task.chat.clone();
        div()
            .id(SharedString::from(format!("task-{id}")))
            .mx_2()
            .px_3()
            .py_2()
            .flex()
            .items_start()
            .gap_2()
            .rounded_lg()
            .when(selected, |row| row.bg(rgb(theme.raised)))
            .hover(|row| row.bg(theme.hover))
            .cursor_pointer()
            .on_click(cx.listener(move |pane, _, _, cx| {
                pane.selected = Some(id);
                cx.notify();
            }))
            .child(check_box(
                SharedString::from(format!("task-{id}-check")),
                done,
                theme,
                cx,
                move |pane, cx| {
                    pane.book.update(cx, |book, cx| {
                        book.update(
                            id,
                            |task| {
                                task.status = if task.status == Status::Done {
                                    Status::Open
                                } else {
                                    Status::Done
                                };
                            },
                            cx,
                        );
                    });
                },
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_size(px(14.5))
                            .when(done, |title| title.text_color(rgb(theme.muted)))
                            .child(task.title.clone()),
                    )
                    .when(!meta.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(12.0))
                                .text_color(rgb(if task.overdue(now) {
                                    theme.alert
                                } else {
                                    theme.muted
                                }))
                                .child(meta.join(" · ")),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .flex_wrap()
                            .child(self.chip(
                                format!("task-{id}-status"),
                                cx.tr(task.status.label()),
                                task.status == Status::Doing,
                                move |pane, _, cx| {
                                    pane.book.update(cx, |book, cx| {
                                        book.update(
                                            id,
                                            |task| task.status = task.status.next(),
                                            cx,
                                        );
                                    });
                                },
                                cx,
                            ))
                            .child(
                                Button::new(SharedString::from(format!("task-{id}-priority")))
                                    .label(cx.tr(task.priority.label()))
                                    .size(ButtonSize::Small)
                                    .variant(ButtonVariant::Ghost)
                                    .tooltip(cx.tr("Priority"))
                                    .on_click(cx.listener(move |pane, _, _, cx| {
                                        cx.stop_propagation();
                                        pane.book.update(cx, |book, cx| {
                                            book.update(
                                                id,
                                                |task| task.priority = task.priority.next(),
                                                cx,
                                            );
                                        });
                                    })),
                            )
                            .when_some(chat, |row, chat| {
                                row.child(
                                    Button::new(SharedString::from(format!("task-{id}-chat")))
                                        .icon(Icon::Chats)
                                        .label(cx.tr("Open chat"))
                                        .size(ButtonSize::Small)
                                        .variant(ButtonVariant::Ghost)
                                        .on_click(cx.listener(move |_, _, _, cx| {
                                            cx.stop_propagation();
                                            cx.emit(TaskChatRequested(chat.clone()));
                                        })),
                                )
                            }),
                    ),
            )
            .child(
                Button::new(SharedString::from(format!("task-{id}-remove")))
                    .icon(Icon::Trash)
                    .variant(ButtonVariant::Ghost)
                    .round()
                    .tooltip(cx.tr("Remove"))
                    .on_click(cx.listener(move |pane, _, _, cx| {
                        cx.stop_propagation();
                        if pane.selected == Some(id) {
                            pane.selected = None;
                        }
                        pane.book.update(cx, |book, cx| book.remove(id, cx));
                    })),
            )
    }

    fn detail(&self, task: &Task, theme: Theme, cx: &mut Context<Self>) -> Div {
        let id = task.id;
        let mut col = div()
            .mx_3()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .rounded_xl()
            .bg(rgb(theme.raised))
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(cx.tr("Checklist")),
            );
        for (index, item) in task.checklist.iter().enumerate() {
            let done = item.done;
            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(check_box(
                        SharedString::from(format!("task-{id}-line-{index}-check")),
                        done,
                        theme,
                        cx,
                        move |pane, cx| {
                            pane.book.update(cx, |book, cx| {
                                book.update(
                                    id,
                                    |task| {
                                        if let Some(line) = task.checklist.get_mut(index) {
                                            line.done = !line.done;
                                        }
                                    },
                                    cx,
                                );
                            });
                        },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.5))
                            .when(done, |text| text.text_color(rgb(theme.muted)))
                            .child(item.text.clone()),
                    )
                    .child(
                        Button::new(SharedString::from(format!("task-{id}-line-{index}-remove")))
                            .icon(Icon::Trash)
                            .variant(ButtonVariant::Ghost)
                            .round()
                            .tooltip(cx.tr("Remove"))
                            .on_click(cx.listener(move |pane, _, _, cx| {
                                pane.book.update(cx, |book, cx| {
                                    book.update(
                                        id,
                                        |task| {
                                            if index < task.checklist.len() {
                                                task.checklist.remove(index);
                                            }
                                        },
                                        cx,
                                    );
                                });
                            })),
                    ),
            );
        }
        col.child(self.field(&self.checklist, theme)).child(
            div()
                .flex()
                .gap_2()
                .flex_wrap()
                .child(
                    Button::new("task-assign")
                        .label(cx.tr("Assign from name above"))
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Secondary)
                        .on_click(cx.listener(move |pane, _, _, cx| {
                            let name = pane.assignee.read(cx).text().trim().to_owned();
                            pane.book.update(cx, |book, cx| {
                                book.update(id, |task| task.assignee = name, cx);
                            });
                        })),
                )
                .child(
                    Button::new("task-due-selected")
                        .icon(Icon::Calendar)
                        .label(cx.tr("Set due time"))
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Secondary)
                        .on_click(cx.listener(|pane, _, _, cx| {
                            pane.picking = Some(cx.new(|_| DateTimePicker::soon()));
                            cx.notify();
                        })),
                )
                .when(task.due_at.is_some(), |row| {
                    row.child(
                        Button::new("task-due-clear")
                            .label(cx.tr("No due time"))
                            .size(ButtonSize::Small)
                            .variant(ButtonVariant::Ghost)
                            .on_click(cx.listener(move |pane, _, _, cx| {
                                pane.book.update(cx, |book, cx| {
                                    book.update(id, |task| task.due_at = None, cx);
                                });
                            })),
                    )
                }),
        )
    }
}

fn check_box(
    id: SharedString,
    done: bool,
    theme: Theme,
    cx: &mut Context<TasksPane>,
    on_click: impl Fn(&mut TasksPane, &mut Context<TasksPane>) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(22.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.0))
        .border_1()
        .cursor_pointer()
        .when(done, |box_| {
            box_.bg(rgb(theme.accent))
                .border_color(rgb(theme.accent))
                .child(
                    svg()
                        .path(Icon::Check.path())
                        .size(px(14.0))
                        .text_color(rgb(theme.accent_ink)),
                )
        })
        .when(!done, |box_| {
            box_.bg(theme.scrim).border_color(rgb(theme.line))
        })
        .on_click(cx.listener(move |pane, _, _, cx| {
            cx.stop_propagation();
            on_click(pane, cx);
        }))
}

/// A due time in one line, local.
fn when_label(at: i64) -> String {
    Local
        .timestamp_opt(at, 0)
        .single()
        .map_or_else(String::new, |at| at.format("%d/%m %H:%M").to_string())
}

impl Render for TasksPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let now = unix_now();
        let (tasks, open, overdue) = {
            let book = self.book.read(cx);
            (
                book.tasks()
                    .iter()
                    .filter(|task| self.filter.keeps(task, now))
                    .cloned()
                    .collect::<Vec<_>>(),
                book.open_count(),
                book.overdue_count(now),
            )
        };
        let selected = self.selected.and_then(|id| {
            self.book
                .read(cx)
                .tasks()
                .iter()
                .find(|task| task.id == id)
                .cloned()
        });
        let mut list = div()
            .id("task-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .pb_3()
            .flex()
            .flex_col()
            .gap_1();
        if tasks.is_empty() {
            list = list.child(
                div()
                    .px_5()
                    .pt_6()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .text_size(px(13.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("No tasks here."))
                    .child(
                        cx.tr("Add one above, or right-click a message and choose Add to Tasks."),
                    ),
            );
        }
        for task in &tasks {
            list = list.child(self.row(task, now, cx));
        }
        if let Some(task) = &selected {
            list = list.child(self.detail(task, theme, cx));
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .text_color(rgb(theme.text))
            .child(
                div()
                    .px_5()
                    .pt_4()
                    .flex()
                    .items_end()
                    .gap_2()
                    .child(
                        div()
                            .font_family(DISPLAY_FONT)
                            .text_size(px(24.0))
                            .font_weight(FontWeight::BOLD)
                            .child(cx.tr("Tasks")),
                    )
                    .child(
                        div()
                            .pb_1()
                            .text_size(px(12.5))
                            .text_color(rgb(if overdue > 0 {
                                theme.alert
                            } else {
                                theme.muted
                            }))
                            .child(fill(
                                cx.tr("{open} open · {overdue} overdue"),
                                &[
                                    ("open", &open.to_string()),
                                    ("overdue", &overdue.to_string()),
                                ],
                            )),
                    ),
            )
            .child(self.add_area(theme, cx))
            .child(self.filters(cx))
            .child(list)
    }
}
