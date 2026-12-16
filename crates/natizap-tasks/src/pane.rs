//! The Tasks place: what is due, overdue and done at a glance and
//! the tasks in tabs on the left; one task's details docked in the
//! right panel beside the list, never floating over it.

use chrono::{Datelike as _, Local, NaiveDate, TimeZone as _};
use gpui::prelude::*;
use gpui::{
    Context, Div, ElementId, Entity, EventEmitter, FontWeight, SharedString, Stateful,
    Task as GpuiTask, Window, div, px, rgb, svg,
};
use natizap_protocol::ChatId;
use natizap_ui::theme::{ActiveTheme as _, DISPLAY_FONT, Theme};
use natizap_ui::{
    Button, ButtonSize, ButtonVariant, DateTimePicker, Icon, Submitted, TextInput, Tr as _, avatar,
    empty_state, fill,
};

use crate::book::{ChecklistItem, NewTask, Priority, Status, Task, TaskBook, unix_now};

/// The user picked a task's chat: the app opens it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskChatRequested(pub ChatId);

/// The task picked in the list (or none, when its details were
/// closed): the app shows it in the docked right panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaskSelected(pub Option<i64>);

/// Which tasks the list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Tab {
    #[default]
    All,
    Today,
    Upcoming,
    Overdue,
    Completed,
}

impl Tab {
    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Today => "Today",
            Self::Upcoming => "Upcoming",
            Self::Overdue => "Overdue",
            Self::Completed => "Completed",
        }
    }

    fn keeps(self, task: &Task, now: i64) -> bool {
        let done = task.status == Status::Done;
        match self {
            Self::All => true,
            Self::Today => {
                !done
                    && task
                        .due_at
                        .is_some_and(|at| local_date(at) == local_date(now))
            }
            Self::Upcoming => {
                !done
                    && task
                        .due_at
                        .is_some_and(|at| local_date(at) > local_date(now))
            }
            Self::Overdue => task.overdue(now),
            Self::Completed => done,
        }
    }
}

/// How the list is arranged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum SortBy {
    #[default]
    Due,
    Priority,
    Name,
    Created,
}

impl SortBy {
    fn label(self) -> &'static str {
        match self {
            Self::Due => "Due",
            Self::Priority => "Priority",
            Self::Name => "Name",
            Self::Created => "Created",
        }
    }
}

fn sort_tasks(tasks: &mut [Task], sort: SortBy) {
    fn due_first(a: &Task, b: &Task) -> std::cmp::Ordering {
        match (a.due_at, b.due_at) {
            (Some(a), Some(b)) => a.cmp(&b),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        }
    }
    tasks.sort_by(|a, b| {
        // Finished tasks sink under every arrangement.
        let sunk = (a.status == Status::Done).cmp(&(b.status == Status::Done));
        let main = match sort {
            SortBy::Due => due_first(a, b).then_with(|| b.priority.cmp(&a.priority)),
            SortBy::Priority => b.priority.cmp(&a.priority).then_with(|| due_first(a, b)),
            SortBy::Name => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
            SortBy::Created => b
                .created_at
                .cmp(&a.created_at)
                .then_with(|| b.id.cmp(&a.id)),
        };
        sunk.then(main).then_with(|| b.id.cmp(&a.id))
    });
}

/// The search words against a task: its title (the message it came
/// from), who it is for, its notes, its chat's name and its message.
fn search_matches(task: &Task, query: &str, chat_name: Option<&str>) -> bool {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return true;
    }
    let mut haystacks = vec![
        task.title.to_lowercase(),
        task.assignee.to_lowercase(),
        task.notes.to_lowercase(),
    ];
    if let Some(name) = chat_name {
        haystacks.push(name.to_lowercase());
    }
    if let Some(message) = &task.message_id {
        haystacks.push(message.to_lowercase());
    }
    query
        .split_whitespace()
        .all(|word| haystacks.iter().any(|hay| hay.contains(word)))
}

/// The counts on the cards at the top.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Stats {
    total: usize,
    open: usize,
    overdue: usize,
    completed: usize,
}

fn stats(tasks: &[Task], now: i64) -> Stats {
    let mut stats = Stats::default();
    for task in tasks {
        stats.total += 1;
        if task.status == Status::Done {
            stats.completed += 1;
        } else {
            stats.open += 1;
        }
        if task.overdue(now) {
            stats.overdue += 1;
        }
    }
    stats
}

fn local_date(at: i64) -> Option<NaiveDate> {
    Local
        .timestamp_opt(at, 0)
        .single()
        .map(|at| at.date_naive())
}

fn day_start(date: NaiveDate) -> Option<i64> {
    let midnight = date.and_hms_opt(0, 0, 0)?;
    Local
        .from_local_datetime(&midnight)
        .earliest()
        .map(|at| at.timestamp())
}

/// A task's colour by where it stands: red overdue, green done,
/// orange doing, the accent while it simply stands open.
fn status_color(task: &Task, now: i64, theme: Theme) -> u32 {
    if task.overdue(now) {
        theme.alert
    } else {
        match task.status {
            Status::Done => theme.mint,
            Status::Doing => 0x00f2_994a,
            Status::Open => theme.accent,
        }
    }
}

fn priority_color(priority: Priority, theme: Theme) -> u32 {
    match priority {
        Priority::High => theme.alert,
        Priority::Normal => theme.accent,
        Priority::Low => theme.muted,
    }
}

/// What the date-and-time picker is choosing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PickTarget {
    NewDue,
    Due(i64),
    Reminder(i64),
}

/// Whose droplist of contacts is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AssignTarget {
    New,
    Detail(i64),
}

/// The tasks, in place of the chat list.
pub struct TasksPane {
    book: Entity<TaskBook>,
    adding: Entity<TextInput>,
    assignee: Entity<TextInput>,
    detail_assignee: Entity<TextInput>,
    notes: Entity<TextInput>,
    checklist: Entity<TextInput>,
    search: Entity<TextInput>,
    tab: Tab,
    sort: SortBy,
    selected: Option<i64>,
    adding_open: bool,
    assign_open: Option<AssignTarget>,
    new_priority: Priority,
    new_due: Option<i64>,
    new_assignee_chat: Option<ChatId>,
    picking: Option<(PickTarget, Entity<DateTimePicker>)>,
    /// This pane is the docked right panel (one task's details),
    /// not the list on the left.
    detail_only: bool,
    /// A brief "saved" confirmation, with the generation that set it
    /// so an older timer cannot clear a newer one.
    feedback: Option<(SharedString, u64)>,
    feedback_gen: u64,
    sort_open: bool,
    menu_open: Option<i64>,
    menu_for: Option<i64>,
    _feedback_timer: Option<GpuiTask<()>>,
}

impl std::fmt::Debug for TasksPane {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TasksPane").finish_non_exhaustive()
    }
}

impl EventEmitter<TaskChatRequested> for TasksPane {}
impl EventEmitter<TaskSelected> for TasksPane {}

impl TasksPane {
    /// The list on the left, showing `book` in `window`.
    pub fn new(book: Entity<TaskBook>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::build(book, false, window, cx)
    }

    /// The docked right panel: the picked task's details, checklist,
    /// due time, assignee and notes, beside the list.
    pub fn detail(book: Entity<TaskBook>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::build(book, true, window, cx)
    }

    fn build(
        book: Entity<TaskBook>,
        detail_only: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&book, |_, _, cx| cx.notify()).detach();
        let adding = cx.new(|cx| TextInput::new("New task title", cx));
        cx.subscribe_in(&adding, window, Self::submit).detach();
        let assignee = cx.new(|cx| TextInput::new("Assign to (name)", cx));
        let detail_assignee = cx.new(|cx| TextInput::new("Assign to (name)", cx));
        cx.subscribe_in(&detail_assignee, window, Self::submit_detail_assignee)
            .detach();
        let notes = cx.new(|cx| TextInput::new("Notes", cx).wrapping());
        cx.subscribe_in(&notes, window, Self::submit_notes).detach();
        let checklist = cx.new(|cx| TextInput::new("Add a checklist line", cx));
        cx.subscribe_in(&checklist, window, Self::submit_checklist)
            .detach();
        let search = cx.new(|cx| TextInput::new("Search contact, message or title", cx));
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        Self {
            book,
            adding,
            assignee,
            detail_assignee,
            notes,
            checklist,
            search,
            tab: Tab::All,
            sort: SortBy::Due,
            selected: None,
            adding_open: false,
            assign_open: None,
            new_priority: Priority::Normal,
            new_due: None,
            new_assignee_chat: None,
            picking: None,
            detail_only,
            feedback: None,
            feedback_gen: 0,
            sort_open: false,
            menu_open: None,
            menu_for: None,
            _feedback_timer: None,
        }
    }

    /// Shows a brief saved confirmation that dismisses itself.
    fn saved(&mut self, label: &'static str, cx: &mut Context<Self>) {
        self.feedback_gen += 1;
        let generation = self.feedback_gen;
        self.feedback = Some((SharedString::from(cx.tr(label).to_owned()), generation));
        self._feedback_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(2_500))
                .await;
            let _ = this.update(cx, |pane, cx| {
                if pane
                    .feedback
                    .as_ref()
                    .is_some_and(|(_, set)| *set == generation)
                {
                    pane.feedback = None;
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    fn feedback_toast(&self, theme: Theme) -> Option<Div> {
        let (label, _) = self.feedback.clone()?;
        Some(
            div()
                .absolute()
                .bottom_4()
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_2()
                        .rounded_full()
                        .bg(rgb(theme.mint))
                        .text_size(px(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme.accent_ink))
                        .child(svg().path(Icon::Check.path()).size(px(15.0)).flex_none())
                        .child(label),
                ),
        )
    }

    fn submit(
        &mut self,
        _: &Entity<TextInput>,
        Submitted(text): &Submitted,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.add_task(text.clone(), window, cx);
    }

    /// Adds the task in the new-task form, then hides the form again:
    /// it shows only while a task is being written.
    fn add_task(&mut self, title: String, window: &mut Window, cx: &mut Context<Self>) {
        let assignee = self.assignee.read(cx).text().trim().to_owned();
        let task = NewTask {
            title,
            assignee,
            due_at: self.new_due,
            priority: self.new_priority,
            assignee_chat: self.new_assignee_chat.clone(),
            ..NewTask::default()
        };
        let added = self.book.update(cx, |book, cx| book.add(task, cx));
        if let Some(id) = added {
            self.new_due = None;
            self.new_assignee_chat = None;
            self.picking = None;
            self.assign_open = None;
            self.adding_open = false;
            self.tab = Tab::All;
            self.adding.update(cx, |input, cx| input.clear(window, cx));
            self.assignee
                .update(cx, |input, cx| input.clear(window, cx));
            self.select(id, window, cx);
        }
    }

    /// Hides the new-task form without adding, clearing what was
    /// typed so the next opening starts blank.
    fn cancel_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.adding_open = false;
        self.assign_open = None;
        self.picking = None;
        self.new_due = None;
        self.new_assignee_chat = None;
        self.adding.update(cx, |input, cx| input.clear(window, cx));
        self.assignee
            .update(cx, |input, cx| input.clear(window, cx));
        cx.notify();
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
        self.saved("Checklist saved", cx);
    }

    fn submit_notes(
        &mut self,
        _: &Entity<TextInput>,
        _: &Submitted,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save_notes(cx);
        self.saved("Notes saved", cx);
    }

    fn save_notes(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected else { return };
        let notes = self.notes.read(cx).text().trim().to_owned();
        self.book.update(cx, |book, cx| {
            book.update(id, |task| task.notes = notes, cx);
        });
    }

    fn submit_detail_assignee(
        &mut self,
        _: &Entity<TextInput>,
        _: &Submitted,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.assign_custom(cx);
    }

    /// The name typed in the details panel, taken as a custom name:
    /// no contact behind it.
    fn assign_custom(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected else { return };
        let name = self.detail_assignee.read(cx).text().trim().to_owned();
        self.assign_open = None;
        self.book.update(cx, |book, cx| {
            book.update(
                id,
                |task| {
                    task.assignee = name;
                    task.assignee_chat = None;
                },
                cx,
            );
        });
        self.saved("Assignee saved", cx);
    }

    /// Picks task `id`: its details open in the docked right panel.
    fn select(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.show_selected(Some(id), window, cx);
        cx.emit(TaskSelected(Some(id)));
    }

    /// Shows the picked task (or none) without announcing it again:
    /// the app forwards a pick from the list to the right panel, and
    /// a close in the panel back to the list.
    pub fn show_selected(&mut self, id: Option<i64>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = id else {
            self.selected = None;
            self.assign_open = None;
            self.picking = None;
            cx.notify();
            return;
        };
        self.selected = Some(id);
        self.assign_open = None;
        self.picking = None;
        let loaded = self
            .book
            .read(cx)
            .tasks()
            .iter()
            .find(|task| task.id == id)
            .map(|task| (task.notes.clone(), task.assignee.clone()));
        if let Some((notes, assignee)) = loaded {
            self.notes
                .update(cx, |input, cx| input.set_text(&notes, window, cx));
            self.detail_assignee
                .update(cx, |input, cx| input.set_text(&assignee, window, cx));
        }
        cx.notify();
    }

    fn close_detail(&mut self, cx: &mut Context<Self>) {
        // Notes typed but not saved are kept on the way out.
        self.save_notes(cx);
        self.selected = None;
        self.assign_open = None;
        self.picking = None;
        cx.emit(TaskSelected(None));
        cx.notify();
    }

    fn field(&self, input: &Entity<TextInput>, theme: Theme) -> Div {
        div()
            .px_3()
            .min_h(px(36.0))
            .flex()
            .items_center()
            .gap_2()
            .rounded(px(12.0))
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

    fn picker_for(&self, at: Option<i64>, cx: &mut Context<Self>) -> Entity<DateTimePicker> {
        match at.and_then(|at| Local.timestamp_opt(at, 0).single()) {
            Some(at) => cx.new(|_| DateTimePicker::new(at.naive_local())),
            None => cx.new(|_| DateTimePicker::soon()),
        }
    }

    /// The picked time lands where the picker was opened for.
    fn apply_pick(&mut self, cx: &mut Context<Self>) {
        let Some((target, picker)) = self.picking.clone() else {
            return;
        };
        let Some(at) = picker.read(cx).timestamp() else {
            return;
        };
        match target {
            PickTarget::NewDue => self.new_due = Some(at),
            PickTarget::Due(id) => {
                self.book.update(cx, |book, cx| {
                    book.update(id, |task| task.due_at = Some(at), cx);
                });
            }
            PickTarget::Reminder(id) => {
                self.book.update(cx, |book, cx| {
                    book.update(
                        id,
                        |task| {
                            task.remind_at = Some(at);
                            task.remind_off = false;
                        },
                        cx,
                    );
                });
            }
        }
        self.picking = None;
        self.saved(
            match target {
                PickTarget::Reminder(_) => "Reminder saved",
                _ => "Due time saved",
            },
            cx,
        );
    }

    fn picker_area(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (_, picker) = self.picking.clone()?;
        Some(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap_2()
                .child(picker)
                .child(
                    Button::new("task-pick-apply")
                        .label(cx.tr("Use this time"))
                        .variant(ButtonVariant::Primary)
                        .on_click(cx.listener(|pane, _, _, cx| pane.apply_pick(cx))),
                ),
        )
    }

    fn stat_card(
        &self,
        id: &'static str,
        icon: Icon,
        count: usize,
        label: &'static str,
        color: u32,
        tab: Tab,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .flex_1()
            .min_w_0()
            .px_2()
            .py_2()
            .flex()
            .flex_col()
            .gap_1()
            .rounded(px(14.0))
            .bg(rgb(theme.raised))
            .border_1()
            .border_color(rgb(if self.tab == tab { color } else { theme.line }))
            .cursor_pointer()
            .hover(|card| card.bg(theme.hover))
            .on_click(cx.listener(move |pane, _, _, cx| {
                pane.tab = tab;
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        svg()
                            .path(icon.path())
                            .size(px(15.0))
                            .flex_none()
                            .text_color(rgb(color)),
                    )
                    .child(
                        div()
                            .font_family(DISPLAY_FONT)
                            .text_size(px(19.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(color))
                            .child(count.to_string()),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr(label)),
            )
    }

    fn stat_cards(&self, stats: Stats, theme: Theme, cx: &mut Context<Self>) -> Div {
        div()
            .px_3()
            .flex()
            .gap_2()
            .child(self.stat_card(
                "task-stat-total",
                Icon::Tasks,
                stats.total,
                "Total",
                theme.accent,
                Tab::All,
                theme,
                cx,
            ))
            .child(self.stat_card(
                "task-stat-open",
                Icon::Clock,
                stats.open,
                "Open",
                0x00f2_994a,
                Tab::All,
                theme,
                cx,
            ))
            .child(self.stat_card(
                "task-stat-overdue",
                Icon::Alert,
                stats.overdue,
                "Overdue",
                theme.alert,
                Tab::Overdue,
                theme,
                cx,
            ))
            .child(self.stat_card(
                "task-stat-completed",
                Icon::Check,
                stats.completed,
                "Completed",
                theme.mint,
                Tab::Completed,
                theme,
                cx,
            ))
    }

    fn tabs(&self, counts: &[(Tab, usize)], cx: &mut Context<Self>) -> Div {
        let mut row = div().px_3().flex().gap_1().flex_wrap();
        for (tab, count) in counts {
            let tab = *tab;
            row = row.child(self.chip(
                format!("task-tab-{}", tab.label()),
                format!("{} {count}", cx.tr(tab.label())),
                self.tab == tab,
                move |pane, _, cx| {
                    pane.tab = tab;
                    cx.notify();
                },
                cx,
            ));
        }
        row
    }

    fn search_and_sort(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let mut col = div().px_3().flex().flex_col().gap_2().child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px_3()
                        .h(px(36.0))
                        .flex()
                        .items_center()
                        .gap_2()
                        .rounded_full()
                        .bg(rgb(theme.raised))
                        .text_size(px(14.0))
                        .child(
                            svg()
                                .path(Icon::Search.path())
                                .size(px(16.0))
                                .flex_none()
                                .text_color(rgb(theme.muted)),
                        )
                        .child(div().flex_1().min_w_0().child(self.search.clone())),
                )
                .child(
                    Button::new("task-filter")
                        .icon(Icon::Filter)
                        .variant(ButtonVariant::Secondary)
                        .round()
                        .tooltip(cx.tr("Filter"))
                        .on_click(cx.listener(|pane, _, _, cx| {
                            // Cycle the tabs as the filter.
                            pane.tab = match pane.tab {
                                Tab::All => Tab::Today,
                                Tab::Today => Tab::Upcoming,
                                Tab::Upcoming => Tab::Overdue,
                                Tab::Overdue => Tab::Completed,
                                Tab::Completed => Tab::All,
                            };
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("task-sort-open")
                        .icon(Icon::ChevronDown)
                        .label(format!("{}: {}", cx.tr("Sort"), cx.tr(self.sort.label())))
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Secondary)
                        .selected(self.sort_open)
                        .on_click(cx.listener(|pane, _, _, cx| {
                            pane.sort_open = !pane.sort_open;
                            cx.notify();
                        })),
                ),
        );
        if self.sort_open {
            let mut menu = div()
                .flex()
                .flex_col()
                .rounded(px(12.0))
                .border_1()
                .border_color(rgb(theme.line))
                .bg(rgb(theme.panel));
            for sort in [SortBy::Due, SortBy::Priority, SortBy::Name, SortBy::Created] {
                menu = menu.child(
                    div()
                        .id(SharedString::from(format!("task-sort-{}", sort.label())))
                        .px_3()
                        .py_2()
                        .flex()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .hover(|row| row.bg(theme.hover))
                        .on_click(cx.listener(move |pane, _, _, cx| {
                            pane.sort = sort;
                            pane.sort_open = false;
                            cx.notify();
                        }))
                        .when(self.sort == sort, |row| {
                            row.child(
                                svg()
                                    .path(Icon::Check.path())
                                    .size(px(14.0))
                                    .flex_none()
                                    .text_color(rgb(theme.accent)),
                            )
                        })
                        .child(div().text_size(px(13.5)).child(cx.tr(sort.label()))),
                );
            }
            col = col.child(menu);
        }
        col
    }

    /// The contacts droplist: my saved contacts only (no group
    /// participants, groups or channels) by name, narrowed by what is
    /// typed in the assign field. Picking one assigns that contact;
    /// typing a name and pressing Assign keeps it as a custom name.
    fn contacts_menu(
        &self,
        target: AssignTarget,
        query: &str,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let query = query.trim().to_lowercase();
        let contacts: Vec<(ChatId, SharedString)> = self
            .book
            .read(cx)
            .contacts()
            .into_iter()
            .filter(|(_, name)| query.is_empty() || name.to_lowercase().contains(&query))
            .take(40)
            .collect();
        let mut menu = div()
            .id(match target {
                AssignTarget::New => "task-contacts-new",
                AssignTarget::Detail(_) => "task-contacts-detail",
            })
            .max_h(px(190.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .rounded(px(12.0))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.panel));
        if contacts.is_empty() {
            menu = menu.child(
                div()
                    .px_3()
                    .py_2()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("No contact matches. Type a name and press Assign.")),
            );
        }
        for (chat, name) in contacts {
            let picked_name = name.to_string();
            let seed = chat.as_str().to_owned();
            menu = menu.child(
                div()
                    .id(SharedString::from(format!(
                        "task-contact-{}-{}",
                        match target {
                            AssignTarget::New => "new".to_owned(),
                            AssignTarget::Detail(id) => id.to_string(),
                        },
                        chat.as_str()
                    )))
                    .px_2()
                    .py_1()
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .hover(|row| row.bg(theme.hover))
                    .on_click(cx.listener(move |pane, _, window, cx| {
                        cx.stop_propagation();
                        pane.assign_open = None;
                        match target {
                            AssignTarget::New => {
                                pane.new_assignee_chat = Some(chat.clone());
                                let name = picked_name.clone();
                                pane.assignee.update(cx, |input, cx| {
                                    input.set_text(&name, window, cx);
                                });
                                cx.notify();
                            }
                            AssignTarget::Detail(id) => {
                                let name = picked_name.clone();
                                let chat = chat.clone();
                                pane.detail_assignee.update(cx, |input, cx| {
                                    input.set_text(&name, window, cx);
                                });
                                pane.book.update(cx, |book, cx| {
                                    book.update(
                                        id,
                                        |task| {
                                            task.assignee = name;
                                            task.assignee_chat = Some(chat);
                                        },
                                        cx,
                                    );
                                });
                                pane.saved("Assignee saved", cx);
                            }
                        }
                    }))
                    .child(avatar(&seed, &name, None, px(26.0)))
                    .child(div().flex_1().min_w_0().text_size(px(13.5)).child(name)),
            );
        }
        menu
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
            Some(at) => fill(cx.tr("Due {when}"), &[("when", &when_label(at, cx))]),
            None => cx.tr("Set due time").to_owned(),
        };
        let query = self.assignee.read(cx).text().to_owned();
        div()
            .mx_3()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .rounded(px(16.0))
            .bg(rgb(theme.raised))
            .child(self.field(&self.adding, theme))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(self.field(&self.assignee, theme)),
                    )
                    .child(
                        Button::new("task-new-assign-open")
                            .icon(Icon::Contact)
                            .label(cx.tr("Contacts"))
                            .size(ButtonSize::Small)
                            .variant(ButtonVariant::Secondary)
                            .selected(self.assign_open == Some(AssignTarget::New))
                            .on_click(cx.listener(|pane, _, _, cx| {
                                pane.assign_open = if pane.assign_open == Some(AssignTarget::New) {
                                    None
                                } else {
                                    Some(AssignTarget::New)
                                };
                                cx.notify();
                            })),
                    ),
            )
            .when(self.assign_open == Some(AssignTarget::New), |col| {
                col.child(self.contacts_menu(AssignTarget::New, &query, theme, cx))
            })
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
                            .selected(matches!(self.picking, Some((PickTarget::NewDue, _))))
                            .on_click(cx.listener(|pane, _, _, cx| {
                                pane.picking =
                                    if matches!(pane.picking, Some((PickTarget::NewDue, _))) {
                                        None
                                    } else {
                                        Some((
                                            PickTarget::NewDue,
                                            pane.picker_for(pane.new_due, cx),
                                        ))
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
            .when(
                matches!(self.picking, Some((PickTarget::NewDue, _))),
                |col| col.children(self.picker_area(cx)),
            )
            .child(
                div()
                    .px_1()
                    .text_size(px(12.0))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("Enter adds the task. The reminder rings at the due time.")),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("task-new-cancel")
                            .label(cx.tr("Cancel"))
                            .size(ButtonSize::Small)
                            .variant(ButtonVariant::Ghost)
                            .on_click(cx.listener(|pane, _, window, cx| {
                                pane.cancel_form(window, cx);
                            })),
                    )
                    .child(
                        Button::new("task-new-add")
                            .icon(Icon::Plus)
                            .label(cx.tr("Add task"))
                            .size(ButtonSize::Small)
                            .variant(ButtonVariant::Primary)
                            .on_click(cx.listener(|pane, _, window, cx| {
                                let title = pane.adding.read(cx).text().to_owned();
                                pane.add_task(title, window, cx);
                            })),
                    ),
            )
    }

    fn row(&self, task: &Task, now: i64, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = *cx.theme();
        let id = task.id;
        let done = task.status == Status::Done;
        let selected = self.selected == Some(id);
        let color = status_color(task, now, theme);
        let book = self.book.read(cx);
        let chat_name = task.chat.as_ref().map(|chat| book.name(chat));
        // The face on the row: who it is for, else its chat, else itself.
        let (seed, face) = if !task.assignee.is_empty() {
            (
                task.assignee_chat
                    .as_ref()
                    .or(task.chat.as_ref())
                    .map_or_else(|| task.assignee.clone(), |chat| chat.as_str().to_owned()),
                task.assignee.clone(),
            )
        } else if let (Some(chat), Some(name)) = (&task.chat, &chat_name) {
            (chat.as_str().to_owned(), name.to_string())
        } else {
            (task.title.clone(), task.title.clone())
        };
        let mut meta = Vec::new();
        if !task.assignee.is_empty() {
            meta.push(fill(cx.tr("For {name}"), &[("name", &task.assignee)]));
        }
        if let Some(name) = &chat_name {
            meta.push(name.to_string());
        }
        let (checked, total) = task.checklist_done();
        if total > 0 {
            meta.push(format!("{checked}/{total}"));
        }
        let chat = task.chat.clone().or_else(|| task.assignee_chat.clone());
        let reminder = task.reminder_at();
        div()
            .id(SharedString::from(format!("task-{id}")))
            .mx_2()
            .px_3()
            .py_2()
            .flex()
            .items_start()
            .gap_2()
            .rounded(px(14.0))
            .border_l_4()
            .border_color(rgb(color))
            .when(selected, |row| row.bg(rgb(theme.raised)))
            .hover(|row| row.bg(theme.hover))
            .cursor_pointer()
            .on_click(cx.listener(move |pane, _, window, cx| {
                pane.select(id, window, cx);
            }))
            .child(check_box(
                SharedString::from(format!("task-{id}-check")),
                done,
                color,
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
            .child(avatar(&seed, &face, None, px(36.0)))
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
                                .text_color(rgb(theme.muted))
                                .child(meta.join(" · ")),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                div()
                                    .px_2()
                                    .py(px(2.0))
                                    .rounded_full()
                                    .bg(rgb(color))
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme.accent_ink))
                                    .child(cx.tr(if task.overdue(now) {
                                        "Overdue"
                                    } else {
                                        task.status.label()
                                    })),
                            )
                            .child(
                                div()
                                    .px_2()
                                    .py(px(2.0))
                                    .rounded_full()
                                    .bg(rgb(priority_color(task.priority, theme)))
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme.accent_ink))
                                    .child(cx.tr(task.priority.label())),
                            )
                            .when_some(task.due_at, |row, at| {
                                row.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .text_size(px(11.5))
                                        .text_color(rgb(if task.overdue(now) {
                                            theme.alert
                                        } else {
                                            theme.muted
                                        }))
                                        .child(
                                            svg()
                                                .path(Icon::Calendar.path())
                                                .size(px(13.0))
                                                .flex_none(),
                                        )
                                        .child(when_label(at, cx)),
                                )
                            })
                            .when_some(reminder, |row, at| {
                                row.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .text_size(px(11.5))
                                        .text_color(rgb(if task.remind_at.is_some() {
                                            0x00f2_994a
                                        } else {
                                            theme.muted
                                        }))
                                        .child(
                                            svg()
                                                .path(Icon::Bell.path())
                                                .size(px(13.0))
                                                .flex_none(),
                                        )
                                        .child(when_label(at, cx)),
                                )
                            })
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
                Button::new(SharedString::from(format!("task-{id}-menu")))
                    .icon(Icon::More)
                    .variant(ButtonVariant::Ghost)
                    .round()
                    .tooltip(cx.tr("More"))
                    .on_click(cx.listener(move |pane, _, _, cx| {
                        cx.stop_propagation();
                        pane.menu_for = Some(id);
                        pane.menu_open = if pane.menu_open == Some(id) {
                            None
                        } else {
                            Some(id)
                        };
                        cx.notify();
                    })),
            )
    }

    /// The row's "..." menu, under the list: open its details,
    /// finish or reopen it, or delete it.
    fn row_menu(&self, task: &Task, theme: Theme, cx: &mut Context<Self>) -> Div {
        let id = task.id;
        let done = task.status == Status::Done;
        let item = |label: &'static str,
                    icon: Icon,
                    cx: &mut Context<Self>,
                    on_click: fn(&mut Self, &mut Window, &mut Context<Self>)| {
            div()
                .id(SharedString::from(format!("task-{id}-menu-{label}")))
                .px_3()
                .py_2()
                .flex()
                .items_center()
                .gap_2()
                .cursor_pointer()
                .hover(|row| row.bg(theme.hover))
                .on_click(cx.listener(move |pane, _, window, cx| {
                    pane.menu_open = None;
                    on_click(pane, window, cx);
                }))
                .child(
                    svg()
                        .path(icon.path())
                        .size(px(15.0))
                        .flex_none()
                        .text_color(rgb(theme.muted)),
                )
                .child(div().text_size(px(13.5)).child(cx.tr(label)))
        };
        div()
            .mx_2()
            .flex()
            .flex_col()
            .rounded(px(12.0))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.panel))
            .child(item("Open details", Icon::Tasks, cx, |pane, window, cx| {
                let Some(id) = pane.menu_task() else { return };
                pane.select(id, window, cx);
            }))
            .child(item(
                if done { "Reopen" } else { "Mark complete" },
                Icon::Check,
                cx,
                |pane, _, cx| {
                    let Some(id) = pane.menu_task() else { return };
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
            .child(item("Delete", Icon::Trash, cx, |pane, _, cx| {
                let Some(id) = pane.menu_task() else { return };
                if pane.selected == Some(id) {
                    pane.selected = None;
                    cx.emit(TaskSelected(None));
                }
                pane.book.update(cx, |book, cx| book.remove(id, cx));
            }))
    }

    fn menu_task(&self) -> Option<i64> {
        // The menu closes before its action runs; the task it was for
        // is kept here until then.
        self.menu_for
    }

    fn section(&self, label: &'static str, theme: Theme, cx: &mut Context<Self>) -> Div {
        div()
            .pt_2()
            .text_size(px(12.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(theme.muted))
            .child(cx.tr(label))
    }

    /// One task's details, docked in the right panel beside the list:
    /// checklist, due date and time, notes, who it is for (a contact
    /// from the droplist, or a name typed by hand), its reminder, the
    /// chat and message it came from, and finishing or removing it.
    fn detail_panel(&self, task: &Task, now: i64, theme: Theme, cx: &mut Context<Self>) -> Div {
        let id = task.id;
        let done = task.status == Status::Done;
        let color = status_color(task, now, theme);
        let book = self.book.read(cx);
        let chat_name = task.chat.as_ref().map(|chat| book.name(chat));
        let query = self.detail_assignee.read(cx).text().to_owned();
        let due = task.due_at;
        let mut col = div()
            .id("task-detail-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            // Title, where it stands, and the way out.
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme.muted))
                                    .child(cx.tr("Task details")),
                            )
                            .child(
                                div()
                                    .font_family(DISPLAY_FONT)
                                    .text_size(px(18.0))
                                    .font_weight(FontWeight::BOLD)
                                    .child(task.title.clone()),
                            )
                            .child(div().text_size(px(12.0)).text_color(rgb(color)).child(fill(
                                cx.tr("{status} · created {when}"),
                                &[
                                    (
                                        "status",
                                        cx.tr(if task.overdue(now) {
                                            "Overdue"
                                        } else {
                                            task.status.label()
                                        }),
                                    ),
                                    ("when", &when_label(task.created_at, cx)),
                                ],
                            ))),
                    )
                    .child(
                        Button::new("task-detail-close")
                            .icon(Icon::Close)
                            .variant(ButtonVariant::Ghost)
                            .round()
                            .tooltip(cx.tr("Close"))
                            .on_click(cx.listener(|pane, _, _, cx| pane.close_detail(cx))),
                    ),
            )
            // Status and priority, each a press to move it on.
            .child(
                div()
                    .flex()
                    .gap_1()
                    .flex_wrap()
                    .child(self.chip(
                        format!("task-{id}-detail-status"),
                        cx.tr(task.status.label()),
                        task.status == Status::Doing,
                        move |pane, _, cx| {
                            pane.book.update(cx, |book, cx| {
                                book.update(id, |task| task.status = task.status.next(), cx);
                            });
                        },
                        cx,
                    ))
                    .children(
                        [Priority::Low, Priority::Normal, Priority::High].map(|level| {
                            self.chip(
                                format!("task-{id}-detail-priority-{}", level.label()),
                                cx.tr(level.label()),
                                task.priority == level,
                                move |pane, _, cx| {
                                    pane.book.update(cx, |book, cx| {
                                        book.update(id, |task| task.priority = level, cx);
                                    });
                                    pane.saved("Priority saved", cx);
                                },
                                cx,
                            )
                        }),
                    ),
            )
            // Checklist.
            .child(self.section("Checklist", theme, cx));
        for (index, item) in task.checklist.iter().enumerate() {
            let item_done = item.done;
            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(check_box(
                        SharedString::from(format!("task-{id}-line-{index}-check")),
                        item_done,
                        theme.mint,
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
                            pane.saved("Checklist saved", cx);
                        },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.5))
                            .when(item_done, |text| text.text_color(rgb(theme.muted)))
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
        col = col
            .child(self.field(&self.checklist, theme))
            // Due date and time.
            .child(self.section("Due date and time", theme, cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        Button::new("task-detail-due")
                            .icon(Icon::Calendar)
                            .label(match due {
                                Some(at) => when_label(at, cx),
                                None => cx.tr("Set due time").to_owned(),
                            })
                            .size(ButtonSize::Small)
                            .variant(ButtonVariant::Secondary)
                            .selected(matches!(
                                self.picking,
                                Some((PickTarget::Due(picked), _)) if picked == id
                            ))
                            .on_click(cx.listener(move |pane, _, _, cx| {
                                pane.picking = if matches!(
                                    pane.picking,
                                    Some((PickTarget::Due(picked), _)) if picked == id
                                ) {
                                    None
                                } else {
                                    Some((PickTarget::Due(id), pane.picker_for(due, cx)))
                                };
                                cx.notify();
                            })),
                    )
                    .when(due.is_some(), |row| {
                        row.child(
                            Button::new("task-detail-due-clear")
                                .label(cx.tr("No due time"))
                                .size(ButtonSize::Small)
                                .variant(ButtonVariant::Ghost)
                                .on_click(cx.listener(move |pane, _, _, cx| {
                                    pane.book.update(cx, |book, cx| {
                                        book.update(id, |task| task.due_at = None, cx);
                                    });
                                    pane.saved("Due time saved", cx);
                                })),
                        )
                    }),
            )
            .when(
                matches!(self.picking, Some((PickTarget::Due(picked), _)) if picked == id),
                |col| col.children(self.picker_area(cx)),
            )
            // Reminder.
            .child(self.section("Reminder", theme, cx))
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(rgb(theme.muted))
                    .child(if task.remind_off {
                        cx.tr("Reminder is off.").to_owned()
                    } else {
                        match task.reminder_at() {
                            Some(at) => {
                                fill(cx.tr("Rings {when}"), &[("when", &when_label(at, cx))])
                            }
                            None => cx
                                .tr("No reminder until a due time or a reminder time is set.")
                                .to_owned(),
                        }
                    }),
            )
            .child(self.reminder_chips(task, cx))
            .when(
                matches!(self.picking, Some((PickTarget::Reminder(picked), _)) if picked == id),
                |col| col.children(self.picker_area(cx)),
            )
            // Who it is for.
            .child(self.section("Assign to", theme, cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(self.field(&self.detail_assignee, theme)),
                    )
                    .child(
                        Button::new("task-detail-assign-open")
                            .icon(Icon::Contact)
                            .label(cx.tr("Contacts"))
                            .size(ButtonSize::Small)
                            .variant(ButtonVariant::Secondary)
                            .selected(self.assign_open == Some(AssignTarget::Detail(id)))
                            .on_click(cx.listener(move |pane, _, _, cx| {
                                pane.assign_open =
                                    if pane.assign_open == Some(AssignTarget::Detail(id)) {
                                        None
                                    } else {
                                        Some(AssignTarget::Detail(id))
                                    };
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("task-detail-assign")
                            .label(cx.tr("Assign"))
                            .size(ButtonSize::Small)
                            .variant(ButtonVariant::Primary)
                            .on_click(cx.listener(|pane, _, _, cx| pane.assign_custom(cx))),
                    ),
            )
            .when(self.assign_open == Some(AssignTarget::Detail(id)), |col| {
                col.child(self.contacts_menu(AssignTarget::Detail(id), &query, theme, cx))
            })
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("Pick a contact, or type any name and press Assign.")),
            )
            // Notes.
            .child(self.section("Notes", theme, cx))
            .child(self.field(&self.notes, theme))
            .child(
                div().flex().child(
                    Button::new("task-detail-notes-save")
                        .label(cx.tr("Save notes"))
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Secondary)
                        .on_click(cx.listener(|pane, _, _, cx| {
                            pane.save_notes(cx);
                            pane.saved("Notes saved", cx);
                        })),
                ),
            );
        // The chat and message it came from.
        if let (Some(chat), Some(name)) = (task.chat.clone(), chat_name) {
            col = col.child(self.section("Linked chat", theme, cx)).child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(avatar(chat.as_str(), &name, None, px(30.0)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().text_size(px(13.5)).child(name))
                            .when_some(task.message_id.clone(), |col, _| {
                                col.child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(rgb(theme.muted))
                                        .child(cx.tr("From a message in this chat")),
                                )
                            }),
                    )
                    .child(
                        Button::new("task-detail-chat")
                            .icon(Icon::Chats)
                            .label(cx.tr("Open chat"))
                            .size(ButtonSize::Small)
                            .variant(ButtonVariant::Secondary)
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(TaskChatRequested(chat.clone()));
                            })),
                    ),
            );
        }
        col = col.child(
            div()
                .pt_3()
                .flex()
                .gap_2()
                .flex_wrap()
                .child(
                    Button::new("task-detail-complete")
                        .icon(Icon::Check)
                        .label(cx.tr(if done { "Reopen" } else { "Mark complete" }))
                        .variant(ButtonVariant::Primary)
                        .on_click(cx.listener(move |pane, _, _, cx| {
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
                        })),
                )
                .child(
                    Button::new("task-detail-delete")
                        .icon(Icon::Trash)
                        .label(cx.tr("Delete"))
                        .variant(ButtonVariant::Secondary)
                        .on_click(cx.listener(move |pane, _, _, cx| {
                            pane.selected = None;
                            pane.assign_open = None;
                            pane.picking = None;
                            pane.book.update(cx, |book, cx| book.remove(id, cx));
                            cx.emit(TaskSelected(None));
                        })),
                ),
        );
        // Docked as the fixed right column, filling the panel the
        // app gives it: not a floating overlay over the list.
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .rounded(px(26.0))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.panel))
            .child(col)
            .children(self.feedback_toast(theme))
    }

    fn reminder_chips(&self, task: &Task, cx: &mut Context<Self>) -> Div {
        let id = task.id;
        let due = task.due_at;
        let mut row = div().flex().gap_1().flex_wrap();
        row = row.child(self.chip(
            format!("task-{id}-remind-off"),
            cx.tr("Off"),
            task.remind_off,
            move |pane, _, cx| {
                pane.book.update(cx, |book, cx| {
                    book.update(id, |task| task.remind_off = true, cx);
                });
            },
            cx,
        ));
        if let Some(due) = due {
            row = row
                .child(self.chip(
                    format!("task-{id}-remind-due"),
                    cx.tr("At due time"),
                    !task.remind_off && task.remind_at.is_none(),
                    move |pane, _, cx| {
                        pane.book.update(cx, |book, cx| {
                            book.update(
                                id,
                                |task| {
                                    task.remind_at = None;
                                    task.remind_off = false;
                                },
                                cx,
                            );
                        });
                    },
                    cx,
                ))
                .child(self.chip(
                    format!("task-{id}-remind-hour"),
                    cx.tr("1 hour before"),
                    !task.remind_off && task.remind_at == Some(due - 3_600),
                    move |pane, _, cx| {
                        pane.book.update(cx, |book, cx| {
                            book.update(
                                id,
                                |task| {
                                    task.remind_at = Some(due - 3_600);
                                    task.remind_off = false;
                                },
                                cx,
                            );
                        });
                    },
                    cx,
                ))
                .child(self.chip(
                    format!("task-{id}-remind-day"),
                    cx.tr("1 day before"),
                    !task.remind_off && task.remind_at == Some(due - 86_400),
                    move |pane, _, cx| {
                        pane.book.update(cx, |book, cx| {
                            book.update(
                                id,
                                |task| {
                                    task.remind_at = Some(due - 86_400);
                                    task.remind_off = false;
                                },
                                cx,
                            );
                        });
                    },
                    cx,
                ));
        }
        let remind_at = task.remind_at;
        row.child(self.chip(
            format!("task-{id}-remind-custom"),
            cx.tr("Custom time"),
            matches!(
                self.picking,
                Some((PickTarget::Reminder(picked), _)) if picked == id
            ),
            move |pane, _, cx| {
                pane.picking = if matches!(
                    pane.picking,
                    Some((PickTarget::Reminder(picked), _)) if picked == id
                ) {
                    None
                } else {
                    Some((PickTarget::Reminder(id), pane.picker_for(remind_at, cx)))
                };
                cx.notify();
            },
            cx,
        ))
    }
}

fn check_box(
    id: SharedString,
    done: bool,
    color: u32,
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
            box_.bg(rgb(color)).border_color(rgb(color)).child(
                svg()
                    .path(Icon::Check.path())
                    .size(px(14.0))
                    .text_color(rgb(theme.accent_ink)),
            )
        })
        .when(!done, |box_| box_.bg(theme.scrim).border_color(rgb(color)))
        .on_click(cx.listener(move |pane, _, _, cx| {
            cx.stop_propagation();
            on_click(pane, cx);
        }))
}

/// A time in one line, local: today and tomorrow by name.
fn when_label(at: i64, cx: &Context<TasksPane>) -> String {
    let Some(moment) = Local.timestamp_opt(at, 0).single() else {
        return String::new();
    };
    let today = Local::now().date_naive();
    let day = moment.date_naive();
    let time = moment.format("%H:%M");
    if day == today {
        format!("{} {time}", cx.tr("Today"))
    } else if day == today + chrono::Duration::days(1) {
        format!("{} {time}", cx.tr("Tomorrow"))
    } else if day.year() == today.year() {
        moment.format("%d/%m %H:%M").to_string()
    } else {
        moment.format("%d/%m/%Y %H:%M").to_string()
    }
}

impl Render for TasksPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let now = unix_now();
        if self.detail_only {
            let selected = self.selected.and_then(|id| {
                self.book
                    .read(cx)
                    .tasks()
                    .iter()
                    .find(|task| task.id == id)
                    .cloned()
            });
            return match selected {
                Some(task) => self.detail_panel(&task, now, theme, cx).into_any_element(),
                None => div()
                    .relative()
                    .size_full()
                    .rounded(px(26.0))
                    .border_1()
                    .border_color(rgb(theme.line))
                    .bg(rgb(theme.panel))
                    .text_color(rgb(theme.text))
                    .child(empty_state(
                        Icon::Tasks,
                        cx.tr("Select a task to see its checklist and details"),
                        &[],
                        theme,
                    ))
                    .children(self.feedback_toast(theme))
                    .into_any_element(),
            };
        }
        let query = self.search.read(cx).text().to_owned();
        let (mut tasks, counts, stats) = {
            let book = self.book.read(cx);
            let all = book.tasks();
            let counts = [
                Tab::All,
                Tab::Today,
                Tab::Upcoming,
                Tab::Overdue,
                Tab::Completed,
            ]
            .map(|tab| (tab, all.iter().filter(|task| tab.keeps(task, now)).count()));
            let tasks = all
                .iter()
                .filter(|task| self.tab.keeps(task, now))
                .filter(|task| {
                    let name = task.chat.as_ref().map(|chat| book.name(chat));
                    search_matches(task, &query, name.as_deref())
                })
                .cloned()
                .collect::<Vec<_>>();
            (tasks, counts, stats(all, now))
        };
        sort_tasks(&mut tasks, self.sort);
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
                        cx.tr("Press New task, or right-click a message and choose Add to Tasks."),
                    ),
            );
        }
        for task in &tasks {
            list = list.child(self.row(task, now, cx));
            if self.menu_open == Some(task.id) {
                list = list.child(self.row_menu(task, theme, cx));
            }
        }
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .text_color(rgb(theme.text))
            .child(
                div()
                    .px_4()
                    .pt_4()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .size(px(40.0))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(12.0))
                            .bg(rgb(0x00f2_994a))
                            .child(
                                svg()
                                    .path(Icon::Tasks.path())
                                    .size(px(22.0))
                                    .text_color(rgb(0x00ff_ffff)),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .font_family(DISPLAY_FONT)
                                    .text_size(px(24.0))
                                    .font_weight(FontWeight::BOLD)
                                    .child(cx.tr("Tasks")),
                            )
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(rgb(theme.muted))
                                    .child(cx.tr("Stay on top of what matters")),
                            ),
                    )
                    .child(
                        Button::new("task-bell")
                            .icon(Icon::Bell)
                            .variant(ButtonVariant::Secondary)
                            .round()
                            .tooltip(cx.tr("Reminders"))
                            .on_click(cx.listener(|pane, _, _, cx| {
                                pane.tab = Tab::Upcoming;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("task-new")
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_1()
                            .px_3()
                            .py_2()
                            .rounded_full()
                            .bg(rgb(0x00f2_994a))
                            .text_size(px(13.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0x00ff_ffff))
                            .cursor_pointer()
                            .hover(|button| button.opacity(0.9))
                            .on_click(cx.listener(|pane, _, window, cx| {
                                if pane.adding_open {
                                    pane.cancel_form(window, cx);
                                } else {
                                    pane.adding_open = true;
                                    pane.picking = None;
                                    cx.notify();
                                }
                            }))
                            .child(svg().path(Icon::Plus.path()).size(px(15.0)).flex_none())
                            .child(cx.tr("New task")),
                    ),
            )
            .child(self.stat_cards(stats, theme, cx))
            .when(self.adding_open, |col| col.child(self.add_area(theme, cx)))
            .child(self.tabs(&counts, cx))
            .child(self.search_and_sort(theme, cx))
            .child(list)
            .children(self.feedback_toast(theme))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(id: i64, title: &str) -> Task {
        Task {
            id,
            title: title.into(),
            assignee: String::new(),
            due_at: None,
            priority: Priority::Normal,
            status: Status::Open,
            chat: None,
            message_id: None,
            checklist: Vec::new(),
            notes: String::new(),
            remind_at: None,
            remind_off: false,
            completed_at: None,
            assignee_chat: None,
            created_at: id,
            reminded: false,
        }
    }

    #[test]
    fn tabs_split_today_upcoming_overdue_and_completed() {
        // Midday today, local, so a few hours either way stays today.
        let today = Local::now().date_naive();
        let noon = day_start(today).expect("midnight") + 12 * 3_600;
        let mut due_today = task(1, "Today");
        due_today.due_at = Some(noon + 3_600);
        let mut upcoming = task(2, "Later");
        upcoming.due_at = Some(noon + 2 * 86_400);
        let mut overdue = task(3, "Late");
        overdue.due_at = Some(noon - 3_600);
        let mut done = task(4, "Finished");
        done.status = Status::Done;
        done.due_at = Some(noon + 3_600);
        let no_due = task(5, "Someday");
        let all = [&due_today, &upcoming, &overdue, &done, &no_due];
        let kept = |tab: Tab| {
            all.iter()
                .filter(|task| tab.keeps(task, noon))
                .map(|task| task.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(kept(Tab::All), vec![1, 2, 3, 4, 5]);
        // Due earlier today is both today's and overdue.
        assert_eq!(kept(Tab::Today), vec![1, 3]);
        assert_eq!(kept(Tab::Upcoming), vec![2]);
        assert_eq!(kept(Tab::Overdue), vec![3]);
        assert_eq!(kept(Tab::Completed), vec![4]);
    }

    #[test]
    fn sorting_arranges_each_way_and_sinks_done() {
        let mut low_soon = task(1, "Beta");
        low_soon.priority = Priority::Low;
        low_soon.due_at = Some(100);
        low_soon.created_at = 10;
        let mut high_later = task(2, "alpha");
        high_later.priority = Priority::High;
        high_later.due_at = Some(200);
        high_later.created_at = 30;
        let mut done_first = task(3, "Aardvark");
        done_first.status = Status::Done;
        done_first.priority = Priority::High;
        done_first.due_at = Some(50);
        done_first.created_at = 40;
        let base = vec![high_later, done_first, low_soon];
        let ids = |sort: SortBy| {
            let mut tasks = base.clone();
            sort_tasks(&mut tasks, sort);
            tasks.iter().map(|task| task.id).collect::<Vec<_>>()
        };
        assert_eq!(ids(SortBy::Due), vec![1, 2, 3]);
        assert_eq!(ids(SortBy::Priority), vec![2, 1, 3]);
        assert_eq!(ids(SortBy::Name), vec![2, 1, 3]);
        assert_eq!(ids(SortBy::Created), vec![2, 1, 3]);
    }

    #[test]
    fn search_matches_contact_message_and_title() {
        let mut kept = task(1, "Send the quote for the tower");
        kept.assignee = "Henry Mubita".into();
        kept.notes = "Prices checked".into();
        kept.message_id = Some("ABC123".into());
        assert!(search_matches(&kept, "henry", None));
        assert!(search_matches(&kept, "quote tower", None));
        assert!(search_matches(&kept, "abc123", None));
        assert!(search_matches(&kept, "prices", None));
        assert!(search_matches(&kept, "lusaka", Some("Lusaka Team")));
        assert!(!search_matches(&kept, "invoice", Some("Lusaka Team")));
        assert!(search_matches(&kept, "  ", None));
    }

    #[test]
    fn stats_count_the_cards() {
        let today = Local::now().date_naive();
        let noon = day_start(today).expect("midnight") + 12 * 3_600;
        let mut done = task(1, "Done");
        done.status = Status::Done;
        let mut overdue = task(3, "Late");
        overdue.due_at = Some(noon - 3_600);
        let mut due_today = task(4, "Today");
        due_today.due_at = Some(noon + 3_600);
        let counted = stats(&[done, overdue, due_today], noon);
        assert_eq!(
            counted,
            Stats {
                total: 3,
                open: 2,
                overdue: 1,
                completed: 1,
            }
        );
    }
}
