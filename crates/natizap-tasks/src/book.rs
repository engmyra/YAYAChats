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
    /// Saved contacts only, for the assign droplist: kept apart from
    /// `names`, which holds every chat's title (groups, channels and
    /// unsaved people included).
    contacts: HashMap<ChatId, SharedString>,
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
            contacts: HashMap::new(),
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

    /// Points the tasks that name a chat at the address that chat now
    /// lives at, after the startup repair moved it off a LID address.
    /// A task is its own row, so nothing is overwritten: a chat that
    /// ends up with two tasks has both, each naming the phone number,
    /// and neither is dropped or merged. Returns the tasks changed.
    pub fn move_chats(&mut self, moves: &[(ChatId, ChatId)], cx: &mut Context<Self>) -> usize {
        if moves.is_empty() {
            return 0;
        }
        let mut moved = 0;
        for task in &mut self.tasks {
            let mut changed = false;
            for (from, to) in moves {
                if task.chat.as_ref() == Some(from) {
                    task.chat = Some(to.clone());
                    changed = true;
                }
                if task.assignee_chat.as_ref() == Some(from) {
                    task.assignee_chat = Some(to.clone());
                    changed = true;
                }
            }
            if changed {
                moved += 1;
                // The store keeps one task per row, so each changed task
                // is written on its own: `save` takes a single task, not
                // the whole list.
                if let Err(error) = self.store.save(task) {
                    tracing::error!(%error, "could not keep a task moved off its LID address");
                }
            }
        }
        if moved > 0 {
            cx.notify();
        }
        moved
    }

    /// Learns what chats are called, to show a task's chat by name.
    pub fn set_names(&mut self, names: HashMap<ChatId, SharedString>, cx: &mut Context<Self>) {
        self.names = names;
        cx.notify();
    }

    /// Learns who is saved in the address book, for the assign
    /// droplist. Only saved contacts are passed in; people met only
    /// in a group, and anyone not saved, are left out (a custom name
    /// typed by hand still covers them).
    pub fn set_contacts(
        &mut self,
        contacts: HashMap<ChatId, SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.contacts = contacts;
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

    /// My saved contacts that can be assigned a task, by name, for
    /// the assign droplist: individual people saved in the address
    /// book only, from the separate contacts map. Group participants
    /// and other unsaved people, groups, channels and broadcast
    /// lists are not listed (a custom name typed by hand still
    /// covers anyone not listed). The same person known under both
    /// a phone address and a privacy (LID) address appears once,
    /// under the phone address where there is one.
    #[must_use]
    pub fn contacts(&self) -> Vec<(ChatId, SharedString)> {
        let mut contacts: Vec<(ChatId, SharedString)> = self
            .contacts
            .iter()
            .filter(|(chat, _)| is_person(chat))
            .map(|(chat, name)| (chat.clone(), name.clone()))
            .collect();
        contacts.sort_by(|a, b| {
            a.1.to_lowercase()
                .cmp(&b.1.to_lowercase())
                // Phone address before the same person's LID address.
                .then_with(|| is_lid(&a.0).cmp(&is_lid(&b.0)))
                .then_with(|| a.0.as_str().cmp(b.0.as_str()))
        });
        contacts.dedup_by(|later, kept| later.1.to_lowercase() == kept.1.to_lowercase());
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
                self.restart_clock(cx);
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
        // Overdue itself is never stored: the row, the detail panel,
        // the stat cards, the tab counts and filters and the rail all
        // compute it from `due_at` when drawn, so a due time moved to
        // the future clears it everywhere on the notify below. What
        // did stay stale was the reminder. One set a fixed stretch
        // before the due time ("1 hour before", "1 day before") is
        // kept as an absolute time, so moving the due time left it in
        // the past: the row kept a past bell, no reminder chip
        // matched, and re-arming rang it at once although the task
        // was no longer overdue. Move such a reminder with the due
        // time (clearing the due time clears it too); a custom
        // reminder time, or one changed in this same edit, is left
        // exactly where it was put.
        if task.due_at != due_was && task.remind_at == remind_was.0 {
            task.remind_at = shifted_reminder(due_was, task.due_at, task.remind_at);
        }
        // Arm the reminder again only when the moment it rings
        // actually changed. A due edit that leaves a custom reminder
        // time untouched must not ring that time a second time.
        let rang_at_was = if remind_was.1 {
            None
        } else {
            remind_was.0.or(due_was)
        };
        if task.reminder_at() != rang_at_was {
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
        self.restart_clock(cx);
        cx.notify();
    }

    /// Takes task `id` off the list for good.
    pub fn remove(&mut self, id: i64, cx: &mut Context<Self>) {
        self.tasks.retain(|task| task.id != id);
        if let Err(error) = self.store.remove(id) {
            tracing::error!(%error, "could not remove the task");
        }
        self.restart_clock(cx);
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

    /// Re-arms the reminder clock after a change, so a task added or
    /// moved to a near due time rings at that time instead of waiting
    /// out the sleep the old clock was already in. Dropping the old
    /// clock cancels it.
    fn restart_clock(&mut self, cx: &mut Context<Self>) {
        self._clock = Self::clock_after(cx, Duration::ZERO);
    }

    /// Rings each task as it falls due, once, window or not. Sleeps
    /// until the next reminder is due (never a fixed minute past it),
    /// waking at least every 30 seconds so a machine that slept, or a
    /// clock that moved, still rings an overdue task promptly. The
    /// first wait on opening lets the notifier subscribe before an
    /// overdue task rings, so that ring is not lost.
    fn clock(cx: &mut Context<Self>) -> GpuiTask<()> {
        Self::clock_after(cx, Duration::from_secs(5))
    }

    fn clock_after(cx: &mut Context<Self>, first_wait: Duration) -> GpuiTask<()> {
        cx.spawn(async move |this, cx| {
            let mut wait = first_wait;
            loop {
                if !wait.is_zero() {
                    cx.background_executor().timer(wait).await;
                }
                let next = this.update(cx, |book, cx| {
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
                        tracing::info!(task = task.id, "task reminder ringing");
                        cx.emit(TaskDue {
                            chat: task.chat.clone().or_else(|| task.assignee_chat.clone()),
                            summary: task.title.clone(),
                        });
                    }
                    cx.notify();
                    book.tasks
                        .iter()
                        .filter(|task| task.status != Status::Done && !task.reminded)
                        .filter_map(|task| task.reminder_at())
                        .filter(|at| *at > now)
                        .min()
                        .map(|at| at - now)
                });
                let Ok(next) = next else {
                    break;
                };
                wait = match next {
                    // Exactly until it falls due, capped so sleep or a
                    // moved clock cannot push the ring far past it.
                    Some(secs) => {
                        Duration::from_secs(u64::try_from(secs).unwrap_or(30).clamp(1, 30))
                    }
                    None => Duration::from_secs(30),
                };
            }
        })
    }
}

/// Whether `chat` is an individual person: a phone address or a
/// privacy (LID) address. Groups (`@g.us`), channels (`@newsletter`)
/// and broadcast/status lists (`@broadcast`) are not people.
fn is_person(chat: &ChatId) -> bool {
    chat.as_str().ends_with("@s.whatsapp.net") || is_lid(chat)
}

fn is_lid(chat: &ChatId) -> bool {
    chat.as_str().ends_with("@lid")
}

/// The reminder time after the due time moved from `due_was` to
/// `due_now`: a reminder set exactly one hour or one day before the
/// old due time (the two stretches the reminder chips offer) keeps
/// that stretch before the new one, and goes away with the due time
/// when it is cleared. Any other reminder time is a custom one and
/// stays where it was put.
fn shifted_reminder(
    due_was: Option<i64>,
    due_now: Option<i64>,
    remind_at: Option<i64>,
) -> Option<i64> {
    match (due_was, remind_at) {
        (Some(was), Some(remind)) if matches!(was - remind, 3_600 | 86_400) => {
            due_now.map(|due| due - (was - remind))
        }
        _ => remind_at,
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

#[cfg(test)]
mod tests {
    use super::shifted_reminder;

    #[test]
    fn a_reminder_before_the_due_time_moves_with_it() {
        // Due at 100_000, reminded an hour before; the due time moves
        // a day later, so the reminder moves a day later too instead
        // of staying in the past.
        assert_eq!(
            shifted_reminder(Some(100_000), Some(186_400), Some(96_400)),
            Some(182_800)
        );
        // A day before, likewise.
        assert_eq!(
            shifted_reminder(Some(200_000), Some(300_000), Some(113_600)),
            Some(213_600)
        );
        // Clearing the due time clears a reminder derived from it.
        assert_eq!(shifted_reminder(Some(100_000), None, Some(96_400)), None);
    }

    #[test]
    fn a_custom_reminder_time_stays_where_it_was_put() {
        assert_eq!(
            shifted_reminder(Some(100_000), Some(186_400), Some(50_000)),
            Some(50_000)
        );
        // No due time before, or no reminder apart: nothing to shift.
        assert_eq!(
            shifted_reminder(None, Some(186_400), Some(50_000)),
            Some(50_000)
        );
        assert_eq!(shifted_reminder(Some(100_000), Some(186_400), None), None);
    }
}
