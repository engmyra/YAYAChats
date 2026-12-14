//! Labels synced with the phone's lists, both ways.
//!
//! [`ChatList`] owns the labels (not the view, which is rebuilt when
//! the window reopens) so phone changes land even with no window.
//! A local change is kept first and sent after: if sending fails the
//! label stays as the user left it, the failure is kept on the list
//! for the settings to show (with the send button as the retry), and
//! the change goes out with the next change or that button. A label
//! counts as on the phone only once a send succeeded or the phone
//! sent it back. Incoming
//! changes are stamped and last-write-wins (see `labels`).

use gpui::Context;
use natizap_protocol::whatsapp_rust::prelude::Event;
use natizap_protocol::{ChatId, PhoneLabel};

use crate::labels::{PhoneAssign, PhoneEdit};
use crate::list::ChatList;

/// One thing to send to the phone, in order.
#[derive(Debug)]
enum Push {
    Edit(PhoneLabel),
    Delete(String),
    Assign {
        remote_id: String,
        chat: ChatId,
        on: bool,
    },
}

impl ChatList {
    /// The labels, as the chat list shows them.
    pub(crate) fn labels(&self) -> &crate::labels::Labels {
        &self.labels
    }

    /// Whether labels sync with the phone.
    #[must_use]
    pub fn label_sync(&self) -> bool {
        self.labels.sync()
    }

    /// How many labels there are, and how many the phone is known
    /// to hold.
    #[must_use]
    pub fn label_counts(&self) -> (usize, usize) {
        (self.labels.all.len(), self.labels.synced_count())
    }

    /// Why the last label change did not reach the phone, while one
    /// is still waiting: the settings show it beside the send button.
    #[must_use]
    pub fn label_sync_error(&self) -> Option<&str> {
        self.label_sync_error.as_deref()
    }

    /// Turns sync with the phone on or off. Turning it on sends
    /// every label and its chats, so labels made while it was off
    /// (or before sync existed) reach the phone; the phone's own
    /// labels arrive with its next changes, and at every launch.
    pub fn set_label_sync(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.labels.sync() == on {
            return;
        }
        self.labels.set_sync(on);
        self.keep_labels();
        cx.notify();
        if on {
            self.send_labels_to_phone(cx);
        }
    }

    /// Sends every label and its chats to the phone now: the way
    /// labels made before sync, or whose sending failed, catch up.
    pub fn send_labels_to_phone(&mut self, cx: &mut Context<Self>) {
        if !self.labels.sync() {
            return;
        }
        let names: Vec<String> = self
            .labels
            .all
            .iter()
            .map(|label| label.name.clone())
            .collect();
        let mut pushes = Vec::new();
        for name in &names {
            pushes.extend(self.pushes_for(name, true));
        }
        // Ids given out above are kept before anything is sent, so a
        // failed send is retried under the same id, not a new label.
        self.keep_labels();
        self.push(pushes, cx);
    }

    /// Makes a label, on `for_chat` when it was made from that
    /// chat's menu. `false` when the name is empty or taken.
    pub(crate) fn add_label(
        &mut self,
        name: &str,
        color: &'static str,
        for_chat: Option<ChatId>,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.labels.add(name, color) {
            return false;
        }
        let name = name.trim().to_owned();
        if let Some(chat) = &for_chat {
            self.labels.assign(chat, &name);
        }
        let pushes = if self.labels.sync() {
            self.pushes_for(&name, for_chat.is_some())
        } else {
            Vec::new()
        };
        self.keep_labels();
        cx.notify();
        self.push(pushes, cx);
        true
    }

    /// Renames or recolors a label. `false` when the new name is
    /// empty or another label has it.
    pub(crate) fn rename_label(
        &mut self,
        old: &str,
        name: &str,
        color: &'static str,
        cx: &mut Context<Self>,
    ) -> bool {
        let known = self
            .labels
            .get(old)
            .is_some_and(|label| label.remote.is_some());
        if !self.labels.rename(old, name, color) {
            return false;
        }
        // A label the phone does not know yet goes with its chats.
        let pushes = if self.labels.sync() {
            self.pushes_for(name.trim(), !known)
        } else {
            Vec::new()
        };
        self.keep_labels();
        cx.notify();
        self.push(pushes, cx);
        true
    }

    /// Moves the label called `name` one place left (-1) or right
    /// (+1) among the pills. The new order is kept here at once;
    /// labels the phone already holds are sent their new places,
    /// so its lists arrange the same way. A label the phone does
    /// not hold yet is not created there just for moving: it goes
    /// with the right place when it is first sent.
    pub(crate) fn move_label(&mut self, name: &str, step: isize, cx: &mut Context<Self>) {
        let Some(neighbour) = self.labels.move_label(name, step) else {
            return;
        };
        let mut pushes = Vec::new();
        if self.labels.sync() {
            for moved in [name, neighbour.as_str()] {
                let known = self
                    .labels
                    .get(moved)
                    .is_some_and(|label| label.remote.is_some());
                if known {
                    pushes.extend(self.pushes_for(moved, false));
                }
            }
        }
        self.keep_labels();
        cx.notify();
        self.push(pushes, cx);
    }

    /// Deletes a label here and, when synced, on the phone.
    pub(crate) fn remove_label(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(label) = self.labels.remove(name) else {
            return;
        };
        let pushes = match (self.labels.sync(), label.remote) {
            (true, Some(remote)) => vec![Push::Delete(remote.id)],
            _ => Vec::new(),
        };
        self.keep_labels();
        cx.notify();
        self.push(pushes, cx);
    }

    /// Puts the label called `name` on the chat, or takes it off.
    pub(crate) fn toggle_label(
        &mut self,
        addresses: &[ChatId],
        id: &ChatId,
        name: &str,
        cx: &mut Context<Self>,
    ) {
        let on = self.labels.toggle(addresses, id, name);
        let mut pushes = Vec::new();
        if self.labels.sync() {
            let known = self
                .labels
                .get(name)
                .is_some_and(|label| label.remote.is_some());
            if !known {
                // The definition goes first, with its other chats.
                pushes.extend(self.pushes_for(name, true));
            } else if let Some(remote) = self.labels.ensure_remote(name) {
                // The phone is told about the chat under the address
                // the assignment is filed under: the id when putting
                // it on, and every address it was taken off.
                if on {
                    pushes.push(Push::Assign {
                        remote_id: remote.id,
                        chat: id.clone(),
                        on,
                    });
                } else {
                    for chat in addresses.iter().chain([id]) {
                        pushes.push(Push::Assign {
                            remote_id: remote.id.clone(),
                            chat: chat.clone(),
                            on,
                        });
                    }
                }
            }
        }
        self.keep_labels();
        cx.notify();
        self.push(pushes, cx);
    }

    /// A label definition or association arrived from the phone.
    pub(crate) fn phone_label_event(&mut self, event: &Event, cx: &mut Context<Self>) {
        if !self.labels.sync() {
            return;
        }
        let pushes = match event {
            Event::LabelEditUpdate(update) => {
                let action = &update.action;
                let deleted = action.deleted == Some(true) || action.is_active == Some(false);
                match self.labels.apply_phone_edit(
                    &update.label_id,
                    action.name.as_deref(),
                    action.color,
                    action.r#type.map(|kind| kind as i32),
                    action.order_index,
                    action.predefined_id,
                    deleted,
                    stamp(update.action_timestamp),
                ) {
                    PhoneEdit::Applied | PhoneEdit::Ignored => Vec::new(),
                    PhoneEdit::Repush(label) => vec![Push::Edit(label)],
                    PhoneEdit::RepushDelete(id) => vec![Push::Delete(id)],
                }
            }
            Event::LabelAssociationUpdate(update) => {
                match self.labels.apply_phone_assign(
                    &update.label_id,
                    &ChatId::new(&update.chat_jid.to_string()),
                    update.action.labeled == Some(true),
                    stamp(update.action_timestamp),
                ) {
                    PhoneAssign::Applied => Vec::new(),
                    PhoneAssign::Repush {
                        remote_id,
                        chat,
                        on,
                    } => {
                        vec![Push::Assign {
                            remote_id,
                            chat,
                            on,
                        }]
                    }
                }
            }
            _ => return,
        };
        self.keep_labels();
        cx.notify();
        self.push(pushes, cx);
    }

    /// What sending the label called `name` takes: its definition,
    /// and its chats when `members`. Gives it a phone id first.
    fn pushes_for(&mut self, name: &str, members: bool) -> Vec<Push> {
        let Some(remote) = self.labels.ensure_remote(name) else {
            return Vec::new();
        };
        let mut pushes = Vec::new();
        if let Some(label) = self.labels.phone_label(name) {
            pushes.push(Push::Edit(label));
        }
        if members {
            for (chat, on) in self.labels.assignments_of(name) {
                pushes.push(Push::Assign {
                    remote_id: remote.id.clone(),
                    chat,
                    on,
                });
            }
        }
        pushes
    }

    /// Keeps the labels as they stand now.
    fn keep_labels(&self) {
        self.labels.save(&self.labels_path);
    }

    /// Sends `pushes` to the phone in order, one at a time. A
    /// failure is logged, kept for the settings to show, and the
    /// rest still go; the local labels already say what the user
    /// chose either way. A send that goes through whole clears the
    /// kept failure, and a label definition that lands marks its
    /// label as held by the phone.
    fn push(&self, pushes: Vec<Push>, cx: &mut Context<Self>) {
        if pushes.is_empty() || !self.labels.sync() {
            return;
        }
        let protocol = self.protocol.clone();
        cx.spawn(async move |this, cx| {
            let mut failure: Option<String> = None;
            let mut landed: Vec<String> = Vec::new();
            for push in pushes {
                let sent = match &push {
                    Push::Edit(label) => protocol.read_with(cx, |protocol, cx| {
                        protocol.set_phone_label(label.clone(), cx)
                    }),
                    Push::Delete(id) => protocol.read_with(cx, |protocol, cx| {
                        protocol.delete_phone_label(id.clone(), cx)
                    }),
                    Push::Assign {
                        remote_id,
                        chat,
                        on,
                    } => protocol.read_with(cx, |protocol, cx| {
                        protocol.set_phone_chat_label(remote_id.clone(), chat, *on, cx)
                    }),
                };
                match sent.await {
                    Ok(()) => {
                        if let Push::Edit(label) = &push {
                            landed.push(label.id.clone());
                        }
                    }
                    Err(error) => {
                        // No name or chat in the log: both are the user's.
                        let what = match push {
                            Push::Edit(_) => "label definition",
                            Push::Delete(_) => "label deletion",
                            Push::Assign { .. } => "label association",
                        };
                        tracing::warn!(%error, what, "a label change did not reach the phone");
                        failure = Some(error.to_string());
                    }
                }
            }
            let _ = this.update(cx, |list, cx| {
                let mut changed = list.label_sync_error != failure;
                list.label_sync_error = failure;
                for id in &landed {
                    changed |= list.labels.confirm_remote(id);
                }
                if changed {
                    list.keep_labels();
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

/// A phone change's stamp in Unix ms; one without a stamp counts as
/// the oldest, so it never undoes a stamped local change.
fn stamp(at: Option<natizap_protocol::whatsapp_rust::Timestamp>) -> i64 {
    at.map_or(0, |at| at.as_millis())
}
