//! The chat list's side of contact notes and follow-ups: hearing my
//! outgoing messages and their replies, ringing when one falls due,
//! and writing the notes out as CSV. The book itself is [`crate::crm`].

use std::collections::HashMap;
use std::time::Duration;

use gpui::{App, AppContext as _, Context, Entity, EventEmitter, Task};
use natizap_protocol::whatsapp_rust::prelude::{Event, EventKind};
use natizap_protocol::{ChatId, Protocol};
use natizap_ui::{Tr as _, fill};

use crate::crm::{CrmEntry, CrmHit, FollowUp, FollowUpDue};
use crate::list::{ChatList, unix_now};

impl EventEmitter<FollowUpDue> for ChatList {}

impl ChatList {
    /// The notes kept about the chat going by any of `addresses`, when
    /// any are.
    #[must_use]
    pub fn crm_entry(&self, addresses: &[ChatId]) -> Option<CrmEntry> {
        self.crm.borrow().entry_for(addresses)
    }

    /// Keeps `entry` as `chat`'s notes and follow-up, on this computer
    /// only.
    pub fn save_crm(&self, chat: &ChatId, entry: CrmEntry) {
        self.crm.borrow_mut().save_entry(chat, entry, unix_now());
        self.crm.borrow().save(&self.crm_path);
    }

    /// Every follow-up waiting, soonest first.
    #[must_use]
    pub fn crm_follow_ups(&self) -> Vec<FollowUp> {
        self.crm.borrow().follow_ups()
    }

    /// How many follow-ups are due today or overdue, for the badge.
    #[must_use]
    pub fn crm_due_badge(&self) -> usize {
        let tomorrow = chrono::Local::now().date_naive() + chrono::Duration::days(1);
        let Some(start) = tomorrow.and_hms_opt(0, 0, 0) else {
            return 0;
        };
        let Some(until) = chrono::TimeZone::from_local_datetime(&chrono::Local, &start)
            .earliest()
            .map(|at| at.timestamp())
        else {
            return 0;
        };
        self.crm
            .borrow()
            .follow_ups()
            .iter()
            .filter(|follow_up| follow_up.due_at < until)
            .count()
    }

    /// Puts `chat`'s follow-up off by a day.
    pub fn snooze_follow_up(&self, chat: &ChatId) {
        self.crm.borrow_mut().snooze(chat, unix_now());
        self.crm.borrow().save(&self.crm_path);
    }

    /// `chat`'s follow-up is done; its notes stay.
    pub fn finish_follow_up(&self, chat: &ChatId) {
        self.crm.borrow_mut().finish(chat);
        self.crm.borrow().save(&self.crm_path);
    }

    /// Whether the notes kept under any of `addresses` answer `query`.
    #[must_use]
    pub fn crm_matches(&self, addresses: &[ChatId], query: &str) -> bool {
        self.crm.borrow().matches(addresses, query)
    }

    /// What the notes kept under any of `addresses` answer `query`
    /// with, for the row to label (fix458).
    #[must_use]
    pub fn crm_search_hit(&self, addresses: &[ChatId], query: &str) -> Option<CrmHit> {
        self.crm.borrow().search_hit(addresses, query)
    }

    /// Every chat/contact whose notes or tags answer `query`
    /// (fix463), for the Messages search's Notes filter.
    #[must_use]
    pub fn crm_hits(&self, query: &str) -> Vec<(ChatId, CrmHit)> {
        self.crm.borrow().hits(query)
    }

    /// Asks where to save every contact's notes as CSV, starting in the
    /// downloads folder as saving an attachment does, then writes it.
    pub fn export_crm_csv(&self, cx: &mut App) {
        let Some(dir) = dirs::download_dir().or_else(dirs::home_dir) else {
            tracing::warn!("no folder to offer for saving the contact notes");
            return;
        };
        let titles: HashMap<ChatId, String> = self
            .titles()
            .into_iter()
            .map(|(chat, title)| (chat, title.to_string()))
            .collect();
        let text = self.crm.borrow().csv(&titles);
        let picking = cx.prompt_for_new_path(&dir, Some("yayachats-contact-notes.csv"));
        cx.spawn(async move |cx| {
            let dest = match picking.await {
                Ok(Ok(Some(dest))) => dest,
                Ok(Ok(None)) | Err(_) => return,
                Ok(Err(error)) => {
                    tracing::warn!(%error, "could not ask where to save the contact notes");
                    return;
                }
            };
            let written = cx
                .background_spawn(async move { std::fs::write(&dest, text).map(|()| dest) })
                .await;
            match written {
                Ok(dest) => tracing::info!(path = %dest.display(), "contact notes exported"),
                Err(error) => tracing::warn!(%error, "could not export the contact notes"),
            }
        })
        .detach();
    }

    /// Hears messages through `protocol`: mine start a no-reply timer,
    /// theirs cancel it. History sync is not heard, so a timer counts
    /// from the last outgoing message natizap itself saw, or from when
    /// it was armed when it saw none.
    pub(crate) fn follow_crm(protocol: &Entity<Protocol>, cx: &mut Context<Self>) -> Task<()> {
        let events = protocol.read(cx).subscribe(&[EventKind::Messages]);
        cx.spawn(async move |this, cx| {
            while let Ok(event) = events.recv().await {
                let heard: Vec<(ChatId, bool, i64)> = match &*event {
                    Event::Messages(batch) => batch
                        .messages
                        .iter()
                        .filter(|inbound| !inbound.info.source.is_group)
                        .map(|inbound| {
                            (
                                ChatId::new(&inbound.info.source.chat.to_string()),
                                inbound.info.source.is_from_me,
                                inbound.info.timestamp.as_secs(),
                            )
                        })
                        .collect(),
                    _ => Vec::new(),
                };
                if heard.is_empty() {
                    continue;
                }
                let applied = this.update(cx, |list, cx| {
                    let mut changed = false;
                    for (chat, from_me, at) in heard {
                        changed |= list.crm.borrow_mut().heard(&chat, from_me, at);
                    }
                    if changed {
                        list.crm.borrow().save(&list.crm_path);
                        cx.notify();
                    }
                });
                if applied.is_err() {
                    break;
                }
            }
        })
    }

    /// Rings each follow-up as it falls due, once, window or not: the
    /// binary hands [`FollowUpDue`] to the notifier.
    pub(crate) fn follow_up_clock(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            // Soon after opening, so one that fell due while natizap
            // was closed rings; then once a minute is plenty for a
            // date or a count of days.
            let mut wait = Duration::from_secs(5);
            loop {
                cx.background_executor().timer(wait).await;
                wait = Duration::from_secs(60);
                let rung = this.update(cx, |list, cx| {
                    let due = list.crm.borrow_mut().take_due(unix_now());
                    if due.is_empty() {
                        return;
                    }
                    list.crm.borrow().save(&list.crm_path);
                    let titles = list.titles();
                    for chat in due {
                        let name = titles
                            .get(&chat)
                            .map(ToString::to_string)
                            .or_else(|| chat.phone_number())
                            .unwrap_or_else(|| cx.tr("Someone").to_owned());
                        cx.emit(FollowUpDue {
                            chat,
                            summary: fill(cx.tr("Follow up with {name}"), &[("name", &name)]),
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
