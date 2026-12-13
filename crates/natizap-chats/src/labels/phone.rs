//! What the phone sends: label definitions and chat associations,
//! taken in last-write-wins. See the parent module for the rules.

use natizap_protocol::{ChatId, PhoneLabel};

use super::{CUSTOM, Label, Labels, Orphan, Remote, bucket};

/// What an incoming phone label definition did, and what to send
/// back when the local copy is the newer one.
#[derive(Debug)]
pub(crate) enum PhoneEdit {
    /// Taken in; nothing to send.
    Applied,
    /// Not a custom list, or nothing usable in it.
    Ignored,
    /// The local label is newer: send it again so the phone catches up.
    Repush(PhoneLabel),
    /// The label was deleted here after this definition was written:
    /// send the deletion again.
    RepushDelete(String),
}

/// What an incoming phone association did.
#[derive(Debug)]
pub(crate) enum PhoneAssign {
    /// Taken in (or kept aside for a label not yet defined).
    Applied,
    /// The local assignment is newer: send it again.
    Repush {
        /// The label's id on the phone.
        remote_id: String,
        /// The chat concerned.
        chat: ChatId,
        /// Whether it carries the label here.
        on: bool,
    },
}

impl Labels {
    /// Takes in a label definition from the phone, stamped
    /// `updated_ms` there. The newer stamp wins; a stale definition
    /// hands the local label back to be sent again.
    #[expect(
        clippy::too_many_arguments,
        reason = "the fields of one phone label definition, as it arrives"
    )]
    pub(crate) fn apply_phone_edit(
        &mut self,
        remote_id: &str,
        name: Option<&str>,
        color: Option<i32>,
        kind: Option<i32>,
        order: Option<i32>,
        predefined: Option<i32>,
        deleted: bool,
        updated_ms: i64,
    ) -> PhoneEdit {
        if !matches!(kind, None | Some(0) | Some(CUSTOM)) || !matches!(predefined, None | Some(0)) {
            tracing::debug!(
                remote_id,
                kind,
                predefined,
                "leaving a built-in or predefined phone list alone"
            );
            return PhoneEdit::Ignored;
        }
        if deleted {
            return self.apply_phone_delete(remote_id, updated_ms);
        }
        let Some(name) = name.map(clean_name).filter(|name| !name.is_empty()) else {
            tracing::debug!(remote_id, "phone label without a usable name");
            return PhoneEdit::Ignored;
        };
        if let Some((_, gone_ms)) = self.gone.iter().find(|(id, _)| id == remote_id) {
            if *gone_ms > updated_ms {
                tracing::info!(
                    remote_id,
                    "phone label was deleted here after it was written; sending the deletion again"
                );
                return PhoneEdit::RepushDelete(remote_id.to_owned());
            }
            self.gone.retain(|(id, _)| id != remote_id);
        }
        let color = color.unwrap_or(0);
        // The same label, already known by its phone id.
        if let Some(at) = self.position_of_remote(remote_id) {
            // The phone sent this id back: it holds the label, even
            // when the local copy is the newer one still to go out.
            if let Some(remote) = &mut self.all[at].remote {
                remote.confirmed = true;
            }
            let label = &self.all[at];
            if updated_ms < label.updated_ms {
                tracing::info!(
                    remote_id,
                    "phone label is older than the local one; sending the local one again"
                );
                let name = label.name.clone();
                return self
                    .phone_label(&name)
                    .map_or(PhoneEdit::Ignored, PhoneEdit::Repush);
            }
            if updated_ms == label.updated_ms
                && (label.name != name || label.remote.as_ref().is_some_and(|r| r.color != color))
            {
                tracing::info!(
                    remote_id,
                    "phone and local label changed at the same moment; keeping the local one"
                );
                return PhoneEdit::Ignored;
            }
            let old = self.all[at].name.clone();
            let name = self.free_name(&name, Some(at));
            self.all[at].name.clone_from(&name);
            self.all[at].color = bucket(color);
            self.all[at].updated_ms = updated_ms;
            if let Some(remote) = &mut self.all[at].remote {
                // The phone sent it back: it holds this label.
                remote.confirmed = true;
                remote.color = color;
                remote.kind = kind;
                remote.order = order;
                remote.predefined = predefined;
            }
            if old != name {
                self.move_assignments(&old, &name);
            }
            self.take_orphans(remote_id, &name);
            return PhoneEdit::Applied;
        }
        // A label made here under the same name, not yet sent: it is
        // the same label, so it takes the phone's id and members.
        if let Some(at) = self
            .all
            .iter()
            .position(|label| label.name == name && label.remote.is_none())
        {
            let local_ms = self.all[at].updated_ms;
            self.all[at].remote = Some(Remote {
                id: remote_id.to_owned(),
                confirmed: true,
                color,
                kind,
                order,
                predefined,
            });
            if local_ms > updated_ms {
                tracing::info!(
                    remote_id,
                    "adopted a phone label id for a newer local label; sending the local one"
                );
                self.take_orphans(remote_id, &name);
                return self
                    .phone_label(&name)
                    .map_or(PhoneEdit::Ignored, PhoneEdit::Repush);
            }
            self.all[at].color = bucket(color);
            self.all[at].updated_ms = updated_ms;
            self.take_orphans(remote_id, &name);
            return PhoneEdit::Applied;
        }
        // A new label from the phone. A name another synced label
        // already holds is kept apart with a suffix rather than merged
        // into the wrong label.
        let name = self.free_name(&name, None);
        let label = Label {
            name: name.clone(),
            color: bucket(color),
            remote: Some(Remote {
                id: remote_id.to_owned(),
                confirmed: true,
                color,
                kind,
                order,
                predefined,
            }),
            updated_ms,
        };
        match order.and_then(|order| usize::try_from(order).ok()) {
            Some(at) if at < self.all.len() => self.all.insert(at, label),
            _ => self.all.push(label),
        }
        self.take_orphans(remote_id, &name);
        PhoneEdit::Applied
    }

    /// Takes in a chat's association with a phone label, stamped
    /// `updated_ms` there.
    pub(crate) fn apply_phone_assign(
        &mut self,
        remote_id: &str,
        chat: &ChatId,
        on: bool,
        updated_ms: i64,
    ) -> PhoneAssign {
        let Some(at) = self.position_of_remote(remote_id) else {
            // Its definition has not arrived (or it is a built-in
            // list's): keep it aside, newest stamp per chat.
            match self
                .orphans
                .iter_mut()
                .find(|orphan| orphan.remote_id == remote_id && orphan.chat == *chat)
            {
                Some(orphan) if updated_ms >= orphan.updated_ms => {
                    orphan.on = on;
                    orphan.updated_ms = updated_ms;
                }
                Some(_) => {}
                None => self.orphans.push(Orphan {
                    remote_id: remote_id.to_owned(),
                    chat: chat.clone(),
                    on,
                    updated_ms,
                }),
            }
            return PhoneAssign::Applied;
        };
        let name = self.all[at].name.clone();
        if let Some(assign) = self
            .assigned
            .get(chat)
            .and_then(|names| names.get(&name))
            .copied()
        {
            if updated_ms < assign.updated_ms {
                tracing::info!(
                    remote_id,
                    "phone association is older than the local one; sending the local one again"
                );
                return PhoneAssign::Repush {
                    remote_id: remote_id.to_owned(),
                    chat: chat.clone(),
                    on: assign.on,
                };
            }
            if updated_ms == assign.updated_ms && on != assign.on {
                tracing::info!(
                    remote_id,
                    "phone and local association changed at the same moment; keeping the local one"
                );
                return PhoneAssign::Applied;
            }
        }
        self.set_assign(chat, &name, on, updated_ms);
        PhoneAssign::Applied
    }

    /// A label deleted (or hidden) on the phone.
    fn apply_phone_delete(&mut self, remote_id: &str, updated_ms: i64) -> PhoneEdit {
        let Some(at) = self.position_of_remote(remote_id) else {
            self.remember_gone(remote_id, updated_ms);
            return PhoneEdit::Applied;
        };
        if updated_ms < self.all[at].updated_ms {
            tracing::info!(
                remote_id,
                "phone deletion is older than the local label; sending the local one again"
            );
            let name = self.all[at].name.clone();
            return self
                .phone_label(&name)
                .map_or(PhoneEdit::Ignored, PhoneEdit::Repush);
        }
        let label = self.all.remove(at);
        // The phone keeps association rows for a deleted label, so
        // they are kept aside too: a label recreated there gets its
        // chats back.
        for (chat, names) in &mut self.assigned {
            if let Some(assign) = names.remove(&label.name) {
                self.orphans.push(Orphan {
                    remote_id: remote_id.to_owned(),
                    chat: chat.clone(),
                    on: assign.on,
                    updated_ms: assign.updated_ms,
                });
            }
        }
        self.assigned.retain(|_, names| !names.is_empty());
        self.remember_gone(remote_id, updated_ms);
        PhoneEdit::Applied
    }

    fn position_of_remote(&self, remote_id: &str) -> Option<usize> {
        self.all.iter().position(|label| {
            label
                .remote
                .as_ref()
                .is_some_and(|remote| remote.id == remote_id)
        })
    }

    /// `name`, or `name (phone)` and so on when another label (not
    /// the one at `except`) already holds it.
    fn free_name(&self, name: &str, except: Option<usize>) -> String {
        let taken = |candidate: &str| {
            self.all
                .iter()
                .enumerate()
                .any(|(at, label)| Some(at) != except && label.name == candidate)
        };
        if !taken(name) {
            return name.to_owned();
        }
        let suffixed = format!("{name} (phone)");
        if !taken(&suffixed) {
            return suffixed;
        }
        let mut count = 2;
        loop {
            let candidate = format!("{name} (phone {count})");
            if !taken(&candidate) {
                return candidate;
            }
            count += 1;
        }
    }

    fn move_assignments(&mut self, old: &str, new: &str) {
        for names in self.assigned.values_mut() {
            if let Some(assign) = names.remove(old) {
                names.insert(new.to_owned(), assign);
            }
        }
    }

    /// Applies the associations kept aside for `remote_id` to the
    /// label now called `name`, newest stamp winning per chat.
    fn take_orphans(&mut self, remote_id: &str, name: &str) {
        let mut waiting = Vec::new();
        self.orphans.retain(|orphan| {
            if orphan.remote_id == remote_id {
                waiting.push(orphan.clone());
                false
            } else {
                true
            }
        });
        for orphan in waiting {
            let newer = self
                .assigned
                .get(&orphan.chat)
                .and_then(|names| names.get(name))
                .is_none_or(|assign| orphan.updated_ms >= assign.updated_ms);
            if newer {
                self.set_assign(&orphan.chat, name, orphan.on, orphan.updated_ms);
            }
        }
    }

    pub(super) fn remember_gone(&mut self, remote_id: &str, updated_ms: i64) {
        match self.gone.iter_mut().find(|(id, _)| id == remote_id) {
            Some((_, kept)) => *kept = (*kept).max(updated_ms),
            None => self.gone.push((remote_id.to_owned(), updated_ms)),
        }
    }
}

/// A phone label's name as natizap can keep it: no tabs or newlines,
/// which the file format and the pills cannot hold.
fn clean_name(name: &str) -> String {
    name.chars()
        .map(|c| {
            if matches!(c, '\t' | '\n' | '\r') {
                ' '
            } else {
                c
            }
        })
        .collect::<String>()
        .trim()
        .to_owned()
}
