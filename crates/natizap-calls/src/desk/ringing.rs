//! Calls ringing here: they come and go, each with a floating box over
//! the clock, or a system notification while that is turned off,
//! and the ringtone or the ringback plays while something rings. During Do
//! Not Disturb a call from a chat not let through shows only in the
//! window, without a sound.

use std::collections::HashSet;

use gpui::{Context, SystemNotification};
use natizap_protocol::{CallOutcome, CallRecord, ChatId, Ring, RingChange};
use natizap_ui::{Tr as _, fill};

use super::{CallDesk, CallRang, Phase, RingMessageRequested, logged};
use crate::ringtone::Ringing;

impl CallDesk {
    /// While Do Not Disturb holds, every address of the chats whose calls
    /// still ring and are announced; `None` while it does not.
    pub fn set_hushed(&mut self, allowed: Option<HashSet<ChatId>>, cx: &mut Context<Self>) {
        self.hush = allowed;
        self.update_ringer(cx);
    }

    /// Whether `ring` rings out loud: always, but for Do Not Disturb.
    fn aloud(&self, ring: &Ring) -> bool {
        self.hush.as_ref().is_none_or(|allowed| {
            allowed.contains(&ring.caller)
                || ring
                    .group
                    .as_ref()
                    .is_some_and(|group| allowed.contains(group))
        })
    }

    pub(super) fn ring(&mut self, change: RingChange, cx: &mut Context<Self>) {
        match change {
            RingChange::Rang(ring) => {
                if self.rings.iter().any(|other| other.id == ring.id) {
                    return;
                }
                if self.choices.block_calls {
                    // Turned down before it rings or shows anywhere;
                    // it still lands in the history as missed.
                    self.block(&ring, cx);
                    self.update_ringer(cx);
                    cx.notify();
                    return;
                }
                let caller = self.title(&ring.caller, cx);
                // A group call is the group's, with who called under it.
                let (title, body) = match &ring.group {
                    Some(group) => (
                        self.title(group, cx),
                        fill(
                            cx.tr(if ring.video {
                                "{caller} · group video call"
                            } else {
                                "{caller} · group voice call"
                            }),
                            &[("caller", &caller)],
                        ),
                    ),
                    None => (
                        caller,
                        cx.tr(if ring.video {
                            "Incoming video call"
                        } else {
                            "Incoming voice call"
                        })
                        .to_owned(),
                    ),
                };
                if self.aloud(&ring) && !self.choices.floating_ring {
                    cx.show_system_notification(SystemNotification {
                        tag: ring.caller.as_str().to_owned().into(),
                        title,
                        body: body.into(),
                        actions: Vec::new(),
                    });
                    cx.emit(CallRang {
                        caller: ring.caller.clone(),
                    });
                }
                self.rings.push(ring.clone());
                // Answered with the recorded message, if that is on:
                // it reads the file first and leaves the call
                // ringing as usual when it cannot.
                self.auto_answer_message(ring, cx);
            }
            RingChange::Stopped(id) => {
                let Some(ring) = self.rings.iter().find(|ring| ring.id == id).cloned() else {
                    return;
                };
                Self::dismiss_notification(&ring, cx);
                self.rings.retain(|ring| ring.id != id);
            }
        }
        self.update_ringer(cx);
        cx.notify();
    }

    /// Whether a ringing call shows as the floating box: the choice
    /// is on and a call rings out loud (Do Not Disturb keeps it in
    /// the window only, as before).
    #[must_use]
    pub fn floating_ring_wanted(&self) -> bool {
        self.choices.floating_ring && self.rings.iter().any(|ring| self.aloud(ring))
    }

    /// Silences the ringtone for the calls ringing now, or lets it
    /// ring again: the floating box stays either way, and a call
    /// that comes later rings as usual.
    pub fn toggle_ring_silence(&mut self, cx: &mut Context<Self>) {
        if self.ring_silenced() {
            for ring in &self.rings {
                self.silenced.remove(&ring.id);
            }
        } else {
            for ring in &self.rings {
                self.silenced.insert(ring.id.clone());
            }
        }
        self.update_ringer(cx);
        cx.notify();
    }

    /// Asks for the reply box for the call ringing longest, as a
    /// phone's Message button does, silencing its ringtone first so
    /// writing is not done over it.
    pub fn reply_by_message(&mut self, cx: &mut Context<Self>) {
        let Some(ring) = self.rings.first().cloned() else {
            return;
        };
        if !self.ring_silenced() {
            self.toggle_ring_silence(cx);
        }
        let chat = ring.group.clone().unwrap_or_else(|| ring.caller.clone());
        let title = self.title(&chat, cx);
        cx.emit(RingMessageRequested {
            ring: ring.id,
            chat,
            title,
        });
    }

    /// Whether every call ringing now is silenced.
    #[must_use]
    pub fn ring_silenced(&self) -> bool {
        !self.rings.is_empty()
            && self
                .rings
                .iter()
                .all(|ring| self.silenced.contains(&ring.id))
    }

    /// Turns `ring` down unseen and files it as missed.
    fn block(&mut self, ring: &Ring, cx: &mut Context<Self>) {
        Self::dismiss_notification(ring, cx);
        let declined = self.protocol.read(cx).decline_call(ring, cx);
        logged(declined, "could not decline the blocked call", cx);
        self.log.read(cx).import(vec![CallRecord {
            id: ring.id.clone(),
            peer: ring.caller.clone(),
            group: ring.group.clone(),
            incoming: true,
            video: ring.video,
            outcome: CallOutcome::Missed,
            at: ring.at,
            seconds: None,
            scheduled: None,
        }]);
    }

    /// Whether every incoming call is turned down unseen.
    #[must_use]
    pub fn block_calls(&self) -> bool {
        self.choices.block_calls
    }

    /// Blocks every incoming call, or lets them ring again, keeping
    /// the choice. Turning it on turns down whatever rings now.
    pub fn set_block_calls(&mut self, on: bool, cx: &mut Context<Self>) {
        self.choices.block_calls = on;
        self.choices.write(self.settings.clone(), cx);
        if on {
            for ring in std::mem::take(&mut self.rings) {
                self.block(&ring, cx);
            }
            self.update_ringer(cx);
        }
        cx.notify();
    }

    /// Whether the floating ringing box is chosen over a system
    /// notification.
    #[must_use]
    pub fn floating_ring(&self) -> bool {
        self.choices.floating_ring
    }

    /// Chooses the floating ringing box, or system notifications
    /// again, keeping the choice.
    pub fn set_floating_ring(&mut self, on: bool, cx: &mut Context<Self>) {
        self.choices.floating_ring = on;
        self.choices.write(self.settings.clone(), cx);
        cx.notify();
    }

    pub(super) fn dismiss_notification(ring: &Ring, cx: &gpui::App) {
        // Dismissing goes on even when the task is dropped.
        drop(cx.dismiss_system_notification(ring.caller.as_str()));
    }

    /// Rings when a call comes in with none under way, or while the other
    /// phone rings; is quiet otherwise.
    pub(super) fn update_ringer(&mut self, cx: &Context<Self>) {
        // A silenced call that stopped ringing forgets its silence,
        // so nothing silences a later call by accident.
        self.silenced
            .retain(|id| self.rings.iter().any(|ring| &ring.id == id));
        // The screen stays awake while a call rings out loud or
        // runs, and only then (fix442). Every ring/call change
        // passes through here -- ringing, answered, placed,
        // declined, hung up, ended, failed -- so the hold is
        // taken and let go from the state itself, never from a
        // path that could be missed and leak it. An ended call
        // still on screen saying how it ended holds nothing,
        // and a call hushed by Do Not Disturb does not light
        // the screen it was hushed from.
        let awake = self.rings.iter().any(|ring| self.aloud(ring))
            || self
                .call
                .as_ref()
                .is_some_and(|call| !matches!(call.phase, Phase::Ended(_)));
        self.keep_awake.set(awake);
        let wanted = match self.call.as_ref().map(|call| &call.phase) {
            None if self
                .rings
                .iter()
                .any(|ring| self.aloud(ring) && !self.silenced.contains(&ring.id)) =>
            {
                Some(match &self.choices.ringtone_file {
                    Some(file) => Ringing::IncomingFile(file.clone()),
                    None => Ringing::Incoming(self.choices.ringtone),
                })
            }
            Some(Phase::Ringing) => Some(Ringing::Ringback),
            _ => None,
        };
        if self.ringer.as_ref().map(|(tone, _)| tone.clone()) == wanted {
            return;
        }
        self.ringer = wanted.map(|tone| (tone.clone(), tone.ring(cx)));
    }
}
