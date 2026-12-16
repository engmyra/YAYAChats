//! The tasks themselves: what is kept, and the clock that rings each
//! one when it falls due.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use gpui::{Context, EventEmitter, SharedString, Task as GpuiTask};
use natizap_protocol::ChatId;

use crate::store::Store;

/// How much a task matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Priority {
    Low,
    #[default]
    Normal,
    High,
}

impl Priority {
    pub(crate) fn number(self) -> i64 {
        match self {
            Self::Low => 0,
            Self::Normal => 1,
            Self::High => 2,
        }
    }

    pub(crate) fn from_number(number: i64) -> Self {
        match number {
            0 => Self::Low,
            2 => Self::High,
            _ => Self::Normal,
        }
    }

    /// The next priority round, for pressing its chip.
    #[must_use]
    pub fn next(self) -> Self {
        match self {
            Self::Low => Self::Normal,
            Self::Normal => Self::High,
            Self::High => Self::Low,
        }
    }

    /// Its name in the interface, in English for translation.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Normal => "Normal",
            Self::High => "High",
        }
    }
}

/// Where a task stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Status {
    #[default]
    Open,
    Doing,
    Done,
}

impl Status {
    pub(crate) fn number(self) -> i64 {
        match self {
            Self::Open => 0,
            Self::Doing => 1,
            Self::Done => 2,
        }
    }

    pub(crate) fn from_number(number: i64) -> Self {
        match number {
            1 => Self::Doing,
            2 => Self::Done,
            _ => Self::Open,
        }
    }

    /// The next status round: open, doing, done, open again.
    #[must_use]
    pub fn next(self) -> Self {
        match self {
            Self::Open => Self::Doing,
            Self::Doing => Self::Done,
            Self::Done => Self::Open,
        }
    }

    /// Its name in the interface, in English for translation.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Doing => "Doing",
            Self::Done => "Done",
        }
    }
}

/// One line of a task's checklist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChecklistItem {
    pub text: String,
    pub done: bool,
}

/// One task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub id: i64,
    pub title: String,
    /// Who it is for, by name as typed; empty when it is the user's own.
    pub assignee: String,
    /// When it is due, in Unix seconds; the reminder rings then.
    pub due_at: Option<i64>,
    pub priority: Priority,
    pub status: Status,
    /// The chat it came from, if it came from one.
    pub chat: Option<ChatId>,
    /// The message it came from, if it came from one.
    pub message_id: Option<String>,
    pub checklist: Vec<ChecklistItem>,
    /// Free notes on the task; empty when none were written.
    pub notes: String,
    /// When the reminder rings, when set apart from the due time;
    /// `None` rings at the due time itself.
    pub remind_at: Option<i64>,
    /// The reminder is switched off, due time or not.
    pub remind_off: bool,
    /// When it was marked done; `None` while it stands open, and for
    /// tasks finished before this was kept.
    pub completed_at: Option<i64>,
    /// The contact it is assigned to, when picked from the contacts;
    /// a name typed by hand leaves this empty.
    pub assignee_chat: Option<ChatId>,
    pub created_at: i64,
    /// The due reminder has rung; changing the due time arms it again.
    pub reminded: bool,
}

impl Task {
    /// Past its due time and not done.
    #[must_use]
    pub fn overdue(&self, now: i64) -> bool {
        self.status != Status::Done && self.due_at.is_some_and(|due| due < now)
    }

    /// When its reminder rings: the reminder time when one was set
    /// apart, else the due time.
    #[must_use]
    pub fn reminder_at(&self) -> Option<i64> {
        if self.remind_off {
            None
        } else {
            self.remind_at.or(self.due_at)
        }
    }

    /// Checklist lines done, and how many there are.
    #[must_use]
    pub fn checklist_done(&self) -> (usize, usize) {
        (
            self.checklist.iter().filter(|item| item.done).count(),
            self.checklist.len(),
        )
    }
}

/// A task before it is kept.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NewTask {
    pub title: String,
    pub assignee: String,
    pub due_at: Option<i64>,
    pub priority: Priority,
    pub chat: Option<ChatId>,
    pub message_id: Option<String>,
    pub checklist: Vec<ChecklistItem>,
    pub notes: String,
    pub remind_at: Option<i64>,
    pub assignee_chat: Option<ChatId>,
}

/// A task fell due: the binary hands it to the notifier, window or not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskDue {
    pub chat: Option<ChatId>,
    pub summary: String,
}

/// One account's tasks.
pub struct TaskBook {
    tasks: Vec<Task>,
    names: HashMap<ChatId, SharedString>,
    store: Store,
    notice: Option<SharedString>,
    _clock: GpuiTask<()>,
}

impl std::fmt::Debug for TaskBook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TaskBook")
            .field("tasks", &self.tasks.len())
            .finish_non_exhaustive()
    }
}

impl EventEmitter<TaskDue> for TaskBook {}

impl TaskBook {
    /// Keeps the tasks in the store at `path`.
    pub fn new(path: PathBuf, cx: &mut Context<Self>) -> Self {
        let mut notice = None;
        let store = Store::open(&path).unwrap_or_else(|error| {
            tracing::error!(%error, "could not open the tasks; keeping them in memory");
            notice = Some(SharedString::from(
                "Tasks could not be opened, so they are kept in memory only and will be lost when the app closes.",
            ));
            Store::in_memory().expect("an in-memory tasks store")
        });
        let tasks = store.all().unwrap_or_else(|error| {
            tracing::error!(%error, "could not read the tasks");
            Vec::new()
        });
        Self {
            tasks,
            names: HashMap::new(),
            store,
            notice,
            _clock: Self::clock(cx),
        }
    }

    /// Why the tasks are not on disk, when they are not.
    #[must_use]
    pub fn store_notice(&self) -> Option<SharedString> {
        self.notice.clone()
    }

    /// Learns what chats are called, to show a task's chat by name.
    pub fn set_names(&mut self, names: HashMap<ChatId, SharedString>, cx: &mut Context<Self>) {
        self.names = names;
        cx.notify();
    }

    /// What the chat at `address` is called: its name, or its number.
    #[must_use]
    pub fn name(&self, address: &ChatId) -> SharedString {
        self.names.get(address).cloned().unwrap_or_else(|| {
            let number = address.as_str().split('@').next().unwrap_or_default();
            SharedString::from(format!("+{number}"))
        })
    }

    /// Every chat that can be assigned a task, by name: the chats the
    /// book has been told about, for the assign droplist.
    #[must_use]
    pub fn contacts(&self) -> Vec<(ChatId, SharedString)> {
        let mut contacts: Vec<(ChatId, SharedString)> = self
            .names
            .iter()
            .map(|(chat, name)| (chat.clone(), name.clone()))
            .collect();
        contacts.sort_by(|a, b| {
            a.1.to_lowercase()
                .cmp(&b.1.to_lowercase())
                .then_with(|| a.0.as_str().cmp(b.0.as_str()))
        });
        contacts
    }

    /// Every task, open first, then soonest due, then highest priority.
    #[must_use]
    pub fn tasks(&self) -> &[Task] {
        &self.tasks
    }

    /// Tasks still to do.
    #[must_use]
    pub fn open_count(&self) -> usize {
        self.tasks
            .iter()
            .filter(|task| task.status != Status::Done)
            .count()
    }

    /// Open tasks past their due time.
    #[must_use]
    pub fn overdue_count(&self, now: i64) -> usize {
        self.tasks.iter().filter(|task| task.overdue(now)).count()
    }

    /// Adds `task`; a blank title adds nothing. Returns its id.
    pub fn add(&mut self, mut task: NewTask, cx: &mut Context<Self>) -> Option<i64> {
        task.title = task.title.trim().to_owned();
        task.assignee = task.assignee.trim().to_owned();
        if task.title.is_empty() {
            return None;
        }
        // The same message made into a task twice is one task.
        if let Some(message) = &task.message_id
            && let Some(kept) = self
                .tasks
                .iter()
                .find(|kept| kept.message_id.as_ref() == Some(message))
        {
            return Some(kept.id);
        }
        let now = unix_now();
        match self.store.add(&task, now) {
            Ok(id) => {
                self.tasks.push(Task {
                    id,
                    title: task.title,
                    assignee: task.assignee,
                    due_at: task.due_at,
                    priority: task.priority,
                    status: Status::Open,
                    chat: task.chat,
                    message_id: task.message_id,
                    checklist: task.checklist,
                    notes: task.notes,
                    remind_at: task.remind_at,
                    remind_off: false,
                    completed_at: None,
                    assignee_chat: task.assignee_chat,
                    created_at: now,
                    reminded: false,
                });
                self.sort();
                cx.notify();
                Some(id)
            }
            Err(error) => {
                tracing::error!(%error, "could not keep the task");
                None
            }
        }
    }

    /// Changes task `id` with `change`, then keeps it. A changed due
    /// time arms its reminder again.
    pub fn update(&mut self, id: i64, change: impl FnOnce(&mut Task), cx: &mut Context<Self>) {
        let Some(task) = self.tasks.iter_mut().find(|task| task.id == id) else {
            return;
        };
        let due_was = task.due_at;
        let remind_was = (task.remind_at, task.remind_off);
        let status_was = task.status;
        change(task);
        if task.due_at != due_was || (task.remind_at, task.remind_off) != remind_was {
            task.reminded = false;
        }
        if task.status == Status::Done && status_was != Status::Done {
            task.completed_at = Some(unix_now());
        } else if task.status != Status::Done {
            task.completed_at = None;
        }
        let kept = task.clone();
        if let Err(error) = self.store.save(&kept) {
            tracing::error!(%error, "could not keep the task change");
        }
        self.sort();
        cx.notify();
    }

    /// Takes task `id` off the list for good.
    pub fn remove(&mut self, id: i64, cx: &mut Context<Self>) {
        self.tasks.retain(|task| task.id != id);
        if let Err(error) = self.store.remove(id) {
            tracing::error!(%error, "could not remove the task");
        }
        cx.notify();
    }

    fn sort(&mut self) {
        self.tasks.sort_by(|a, b| {
            (a.status == Status::Done)
                .cmp(&(b.status == Status::Done))
                .then_with(|| match (a.due_at, b.due_at) {
                    (Some(a), Some(b)) => a.cmp(&b),
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (None, None) => std::cmp::Ordering::Equal,
                })
                .then_with(|| b.priority.cmp(&a.priority))
                .then_with(|| b.id.cmp(&a.id))
        });
    }

    /// Rings each task as it falls due, once, window or not.
    fn clock(cx: &mut Context<Self>) -> GpuiTask<()> {
        cx.spawn(async move |this, cx| {
            // Soon after opening, so one that fell due while the app
            // was closed rings; then once a minute is plenty.
            let mut wait = Duration::from_secs(5);
            loop {
                cx.background_executor().timer(wait).await;
                wait = Duration::from_secs(60);
                let rung = this.update(cx, |book, cx| {
                    let now = unix_now();
                    let mut due = Vec::new();
                    for task in &mut book.tasks {
                        if task.status != Status::Done
                            && !task.reminded
                            && task.reminder_at().is_some_and(|at| at <= now)
                        {
                            task.reminded = true;
                            due.push(task.clone());
                        }
                    }
                    for task in due {
                        if let Err(error) = book.store.save(&task) {
                            tracing::error!(%error, "could not keep the task reminder");
                        }
                        cx.emit(TaskDue {
                            chat: task.chat.clone(),
                            summary: task.title.clone(),
                        });
                    }
                    cx.notify();
                });
                if rung.is_err() {
                    break;
                }
            }
        })
    }
}

/// Now, in Unix seconds.
#[must_use]
pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
        })
}
