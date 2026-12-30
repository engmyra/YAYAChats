//! Reminders of messages: each waits in the message store, survives a
//! restart, and rings once its time has come, connected or not.

use std::collections::HashSet;
use std::sync::Arc;

use chrono::Local;
use gpui::Context;
use natizap_protocol::ChatId;

use super::{Aside, Input, MessageLog, Pane, TaskRequested};
use crate::repeat::Repeat;
use crate::store::Reminder;

/// A reminder came due: the user asked to be told of a message now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReminderDue {
    /// The chat the message is in.
    pub chat: ChatId,
    /// What the message says, or what it is.
    pub summary: String,
}

/// The reminders waiting, soonest first.
#[derive(Debug, Default)]
pub(super) struct Reminders {
    waiting: Vec<Reminder>,
    /// The ids of the messages they are about, for bubbles to show.
    ids: Arc<HashSet<String>>,
}

impl Reminders {
    pub(super) fn load(&mut self, kept: Vec<Reminder>) {
        self.waiting = kept;
        self.reindex();
    }

    fn reindex(&mut self) {
        self.ids = Arc::new(
            self.waiting
                .iter()
                .map(|reminder| reminder.message_id.clone())
                .collect(),
        );
    }
}

impl MessageLog {
    /// Rings the reminders whose time has come.
    pub(super) fn ring_due(&mut self, cx: &mut Context<Self>) {
        let now = Local::now().timestamp();
        if self
            .reminders
            .waiting
            .first()
            .is_none_or(|reminder| reminder.at > now)
        {
            return;
        }
        let (due, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.reminders.waiting)
            .into_iter()
            .partition(|reminder| reminder.at <= now);
        self.reminders.waiting = waiting;
        for reminder in &due {
            // A repeating reminder is kept for its next time, skipping
            // any missed while natizap was away.
            match reminder.repeat {
                Some(repeat) => {
                    let mut next = reminder.clone();
                    next.at = repeat.next_after(reminder.at, now);
                    self.send_input(Input::Aside(Aside::Remind(next.clone())));
                    let at = self
                        .reminders
                        .waiting
                        .partition_point(|waiting| waiting.at <= next.at);
                    self.reminders.waiting.insert(at, next);
                }
                None => {
                    self.send_input(Input::Aside(Aside::Unremind(reminder.message_id.clone())));
                }
            }
        }
        self.reminders.reindex();
        for reminder in due {
            cx.emit(ReminderDue {
                chat: reminder.chat,
                summary: reminder.summary,
            });
        }
        cx.notify();
    }

    /// Reminds the user of message `message_id`, in the chat open in
    /// `pane`, at `at` in Unix seconds; `summary` is what the reminder
    /// says of it.
    pub(crate) fn remind(
        &mut self,
        pane: Pane,
        message_id: String,
        summary: String,
        at: i64,
        repeat: Option<Repeat>,
        cx: &mut Context<Self>,
    ) {
        let Some(chat) = self.open_chat(pane).map(|open| open.id.clone()) else {
            return;
        };
        self.reminders
            .waiting
            .retain(|waiting| waiting.message_id != message_id);
        let reminder = Reminder {
            message_id,
            chat,
            summary,
            at,
            repeat,
        };
        self.send_input(Input::Aside(Aside::Remind(reminder.clone())));
        let at = self
            .reminders
            .waiting
            .partition_point(|waiting| waiting.at <= reminder.at);
        self.reminders.waiting.insert(at, reminder);
        self.reminders.reindex();
        cx.notify();
    }

    /// Reminds of a message in a named chat (fix484, a topic
    /// item), or forgets it when `at` is `None` (done). Rings
    /// through the same clock and notification as `remind`.
    pub fn remind_in_chat(
        &mut self,
        chat: ChatId,
        message_id: String,
        summary: String,
        at: Option<i64>,
        cx: &mut Context<Self>,
    ) {
        self.reminders
            .waiting
            .retain(|waiting| waiting.message_id != message_id);
        match at {
            Some(at) => {
                let reminder = Reminder {
                    message_id,
                    chat,
                    summary,
                    at,
                    repeat: None,
                };
                self.send_input(Input::Aside(Aside::Remind(reminder.clone())));
                let place = self
                    .reminders
                    .waiting
                    .partition_point(|waiting| waiting.at <= reminder.at);
                self.reminders.waiting.insert(place, reminder);
            }
            None => {
                self.send_input(Input::Aside(Aside::Unremind(message_id)));
            }
        }
        self.reminders.reindex();
        cx.notify();
    }

    /// Gives up the reminder of message `message_id`.
    pub(crate) fn forget_reminder(&mut self, message_id: &str, cx: &mut Context<Self>) {
        self.reminders
            .waiting
            .retain(|reminder| reminder.message_id != message_id);
        self.reminders.reindex();
        self.send_input(Input::Aside(Aside::Unremind(message_id.to_owned())));
        cx.notify();
    }

    /// Every reminder waiting, soonest first, in every chat.
    pub(crate) fn all_reminders(&self) -> &[Reminder] {
        &self.reminders.waiting
    }

    /// Changes the reminder of message `message_id`: when it rings and
    /// how often it repeats.
    pub(crate) fn edit_reminder(
        &mut self,
        message_id: &str,
        at: i64,
        repeat: Option<Repeat>,
        cx: &mut Context<Self>,
    ) {
        let Some(mut reminder) = self
            .reminders
            .waiting
            .iter()
            .find(|reminder| reminder.message_id == message_id)
            .cloned()
        else {
            return;
        };
        reminder.at = at;
        reminder.repeat = repeat;
        self.reminders
            .waiting
            .retain(|waiting| waiting.message_id != message_id);
        self.send_input(Input::Aside(Aside::Remind(reminder.clone())));
        let at = self
            .reminders
            .waiting
            .partition_point(|waiting| waiting.at <= reminder.at);
        self.reminders.waiting.insert(at, reminder);
        self.reminders.reindex();
        cx.notify();
    }

    /// When message `message_id` is to be reminded of, if it is.
    /// Asks the app to keep message `message_id` in `pane`'s chat as
    /// a task titled `title`.
    pub(crate) fn request_task(
        &self,
        pane: Pane,
        message_id: String,
        title: String,
        cx: &mut Context<Self>,
    ) {
        let Some(chat) = self.open_chat(pane).map(|open| open.id.clone()) else {
            return;
        };
        cx.emit(TaskRequested {
            chat,
            message_id,
            title,
        });
    }

    pub(crate) fn reminder_at(&self, message_id: &str) -> Option<i64> {
        self.reminders
            .waiting
            .iter()
            .find(|reminder| reminder.message_id == message_id)
            .map(|reminder| reminder.at)
    }

    /// The ids of the messages with a reminder waiting.
    pub(crate) fn reminded(&self) -> &Arc<HashSet<String>> {
        &self.reminders.ids
    }
}
