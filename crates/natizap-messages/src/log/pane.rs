//! The chats on screen, one per pane, each with what is known of it.

use std::collections::HashMap;
use std::sync::Arc;

use chrono::Local;
use gpui::{App, AppContext as _, Context};
use natizap_chats::{lid_ask_now, lid_asks_due, lid_asks_record};
use natizap_protocol::{
    ChatId, GroupInfo, GroupNotice, Member, NoticeKind as GroupNoticeKind, PersonName, Role,
};
use natizap_ui::Tr as _;

use super::{DateFilter, Input, MessageLog, OpenChat, Pinned};
use crate::items::{Item, Members};
use crate::message::{NoteKind, SystemNote};
use crate::presence::Presence;
use crate::store::MessageStore;

/// Where a conversation shows: one of the panes the window's chat area
/// is split into, by its number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Pane(u32);

impl Pane {
    /// The pane a window starts with.
    pub const FIRST: Self = Self(0);

    /// The pane numbered `number`.
    #[must_use]
    pub const fn numbered(number: u32) -> Self {
        Self(number)
    }

    /// The pane's number.
    #[must_use]
    pub const fn number(self) -> u32 {
        self.0
    }
}

/// The chat a pane shows, and what is known of it.
#[derive(Debug)]
pub(super) struct Thread {
    pub(super) open: OpenChat,
    /// The worker has read this chat's rows at least once: before
    /// that an empty list is loading, not an empty chat.
    pub(super) loaded: bool,
    pub(super) items: Arc<[Item]>,
    /// Every message pinned in the chat, newest pin first.
    pub(super) pinned: Vec<Pinned>,
    /// Who runs it and who may write, when it is a group, once known.
    pub(super) group: Option<GroupInfo>,
    /// Whether the person in it, a one-to-one chat, is around.
    pub(super) seen: Presence,
    /// Where the messages before those shown are.
    pub(super) older: super::Older,
    /// The older messages asked for and not shown yet.
    pub(super) going_back: Option<super::older::GoingBack>,
    /// Automatic re-asks for a blank chat's history so far.
    pub(super) auto_asked: u8,
    /// Word on the last history ask, shown over a blank chat.
    pub(super) ask_diag: Option<gpui::SharedString>,
    /// The date filter applied to this chat, kept per chat until
    /// reset: only its days are read and shown.
    pub(super) date_filter: Option<DateFilter>,
}

impl MessageLog {
    fn thread(&self, pane: Pane) -> Option<&Thread> {
        self.threads.get(&pane)
    }

    /// Store fallback/notice banners for this log's store.
    #[must_use]
    pub(crate) fn store_banners(&self) -> Vec<String> {
        crate::health::banners(&self.store_path)
    }

    /// The lines Copy diagnostics carries for this log's store:
    /// its banners, then its recent health notes. The caller
    /// scrubs identifiers out before they leave the app.
    #[must_use]
    pub fn diagnostics_lines(&self) -> Vec<String> {
        let mut lines = crate::health::banners(&self.store_path);
        lines.extend(crate::health::recent_notes(&self.store_path));
        lines
    }

    pub fn open_chat(&self, pane: Pane) -> Option<&OpenChat> {
        self.thread(pane).map(|thread| &thread.open)
    }

    /// Every pane with a chat on screen, and its chat.
    pub fn open_chats(&self) -> impl Iterator<Item = (Pane, &OpenChat)> {
        self.threads
            .iter()
            .map(|(pane, thread)| (*pane, &thread.open))
    }

    /// Writes a group change into its chat's timeline: kept, so it reads
    /// the same after a restart, and shown at once where the chat is
    /// open. Nothing is counted unread, nothing rings, and the chat's
    /// preview keeps saying what was last said.
    pub fn note(&mut self, notice: GroupNotice, old: Option<String>, cx: &mut Context<Self>) {
        // The roster follows the change while the chat is open (fix449):
        // the line below consumes the notice, so it is kept here.
        let change = notice.clone();
        let note = self.system_note(notice, old, cx);
        // WhatsApp echoes a rename made here back as a notification, a
        // moment later and under its own id: the line is written once.
        if note.kind == NoteKind::Subject
            && let Some(name) = note.new.as_deref()
        {
            if let Some((said, at)) = self.renamed_recently.get(&note.chat)
                && said == name
                && (note.at - at).abs() <= 120
            {
                return;
            }
            self.renamed_recently
                .insert(note.chat.clone(), (name.to_owned(), note.at));
        }
        let stored = note.clone();
        let path = self.store_path.clone();
        cx.background_spawn(async move {
            match MessageStore::open(&path).and_then(|store| store.save_note(&stored)) {
                Ok(()) => {}
                Err(error) => tracing::warn!(%error, "could not keep a group change"),
            }
        })
        .detach();
        let mut shown = false;
        {
            let protocol = self.protocol.clone();
            let is_own = |address: &ChatId| protocol.read(cx).is_own(address);
            for thread in self.threads.values_mut() {
                if !thread.open.addresses.contains(&note.chat) {
                    continue;
                }
                // A member added, removed, promoted or demoted on the
                // phone shows in the header, the member list and the
                // mention list at once, without the chat reopened
                // (fix449): the same change is applied to the roster
                // this pane holds.
                if let Some(group) = thread.group.as_mut() {
                    group.apply(&change, &is_own);
                }
                // It happened now, so it stands after what is already shown.
                let mut items: Vec<Item> = thread.items.to_vec();
                items.push(Item::Note(Box::new(note.clone())));
                thread.items = items.into();
                shown = true;
            }
        }
        if shown {
            cx.notify();
        }
    }

    /// Calls the chats on screen by `titles`, by address, as the list now
    /// does: a group may be renamed, or named only after its first message.
    pub fn retitle(
        &mut self,
        titles: &HashMap<ChatId, gpui::SharedString>,
        cx: &mut Context<Self>,
    ) {
        let mut shown = false;
        for thread in self.threads.values_mut() {
            let title = thread
                .open
                .addresses
                .iter()
                .find_map(|address| titles.get(address));
            if let Some(title) = title
                && thread.open.title != *title
            {
                thread.open.title = title.clone();
                shown = true;
            }
        }
        if shown {
            cx.notify();
        }
    }

    /// Names `chat` as the phone names it now, on every pane showing it.
    pub fn renamed(&mut self, chat: &ChatId, subject: &str, cx: &mut Context<Self>) {
        let mut shown = false;
        for thread in self.threads.values_mut() {
            if !thread.open.addresses.contains(chat) {
                continue;
            }
            thread.open.title = subject.to_owned().into();
            shown = true;
        }
        if shown {
            cx.notify();
        }
    }

    /// `notice` as the timeline writes it, with the names worked out
    /// here, where every chat's name is known.
    fn system_note(&self, notice: GroupNotice, old: Option<String>, cx: &App) -> SystemNote {
        let protocol = self.protocol.read(cx);
        let actor_is_me = notice
            .actor
            .as_ref()
            .is_some_and(|actor| protocol.is_own(actor));
        // A name worth showing: never a raw address. Groups that
        // go by LID name people by an address no contact is saved
        // under, so every address a person is known by is asked,
        // the saved name wins, then their number, and a person
        // nobody can name is an unknown contact, as on the phone.
        let clean = |name: String| {
            (!name.trim().is_empty()
                && !name.ends_with("@lid")
                && !name.ends_with("@s.whatsapp.net"))
            .then_some(name)
        };
        let named = |addresses: &[Option<&ChatId>]| -> String {
            let addresses = || addresses.iter().flatten();
            addresses()
                .find_map(|address| {
                    self.names
                        .get(*address)
                        .and_then(|known| known.saved.clone())
                })
                .and_then(&clean)
                .or_else(|| {
                    addresses().find_map(|address| {
                        self.names
                            .get(*address)
                            .and_then(|known| known.chosen.clone())
                    })
                })
                .and_then(&clean)
                .or_else(|| {
                    addresses().find_map(|address| {
                        self.titles.get(*address).map(|title| title.to_string())
                    })
                })
                .and_then(&clean)
                .or_else(|| addresses().find_map(|address| address.phone_number()))
                .unwrap_or_else(|| cx.tr("Unknown contact").to_owned())
        };
        let people: Vec<String> = notice
            .people
            .iter()
            .map(|person| {
                // The saved name over the one the notification
                // carried, as the phone shows it.
                let saved = [Some(&person.address), person.phone.as_ref()]
                    .iter()
                    .flatten()
                    .find_map(|address| {
                        self.names
                            .get(*address)
                            .and_then(|known| known.saved.clone())
                    })
                    .and_then(&clean);
                saved
                    .or_else(|| person.name.clone().and_then(&clean))
                    .unwrap_or_else(|| named(&[Some(&person.address), person.phone.as_ref()]))
            })
            .collect();
        let people_are_me = notice.people.iter().any(|person| {
            protocol.is_own(&person.address)
                || person
                    .phone
                    .as_ref()
                    .is_some_and(|phone| protocol.is_own(phone))
        });
        let actor = (!actor_is_me).then(|| {
            notice
                .actor
                .as_ref()
                .and_then(|actor| self.names.get(actor))
                .and_then(|known| known.saved.clone())
                .and_then(&clean)
                .or_else(|| notice.actor_name.clone().and_then(&clean))
                .or_else(|| notice.actor.as_ref().map(|actor| named(&[Some(actor)])))
                .unwrap_or_default()
        });
        SystemNote {
            chat: notice.chat,
            id: notice.id,
            at: notice.at,
            kind: note_kind(notice.kind),
            actor,
            actor_is_me,
            people,
            people_are_me,
            old,
            new: notice.new,
            setting: notice.setting.map(str::to_owned),
        }
    }

    /// The rows `pane` shows.
    pub(crate) fn items(&self, pane: Pane) -> &[Item] {
        self.thread(pane).map_or(&[], |thread| &thread.items)
    }

    /// The rows `pane` shows, to keep.
    pub(crate) fn shared_items(&self, pane: Pane) -> Arc<[Item]> {
        self.thread(pane)
            .map_or_else(|| Arc::from([]), |thread| Arc::clone(&thread.items))
    }

    /// Every message pinned in `pane`'s chat, newest pin first.
    pub(crate) fn pinned(&self, pane: Pane) -> &[Pinned] {
        self.thread(pane).map_or(&[], |thread| &thread.pinned)
    }

    /// Who runs `pane`'s group and who may write in it, once known.
    pub(crate) fn group(&self, pane: Pane) -> Option<&GroupInfo> {
        self.thread(pane)?.group.as_ref()
    }

    /// Shows `chat` in `pane` and acknowledges its unread messages.
    pub fn open(&mut self, pane: Pane, chat: OpenChat, cx: &mut Context<Self>) {
        if self.open_chat(pane).is_some_and(|open| open.id == chat.id) {
            // Same chat, fresher knowledge: aliases learned since
            // it opened (LID paired after restore/link) must reach
            // the thread and the worker seat, or messages filed
            // under the other address never show as bubbles while
            // the list preview updates.
            // The preview anchor must freshen too (fix564):
            // Recover / Sync today's messages ask the phone for
            // the page before the seat's last_id/last_at, so a
            // seat opened before today's messages anchored the
            // ask at that old preview and the phone only sent
            // older pages — nothing of today was received.
            let stale = self.open_chat(pane).is_some_and(|open| {
                open.addresses != chat.addresses
                    || open.title != chat.title
                    || open.last_at != chat.last_at
                    || open.last_id != chat.last_id
                    || open.last_from_me != chat.last_from_me
            });
            if stale {
                if let Some(thread) = self.threads.get_mut(&pane) {
                    thread.open.addresses.clone_from(&chat.addresses);
                    thread.open.title.clone_from(&chat.title);
                    thread.open.last_at = chat.last_at;
                    thread.open.last_id.clone_from(&chat.last_id);
                    thread.open.last_from_me = chat.last_from_me;
                    thread.open.last_kind = chat.last_kind;
                    thread.open.last_text.clone_from(&chat.last_text);
                    thread.open.last_author.clone_from(&chat.last_author);
                    thread.open.last_author_id.clone_from(&chat.last_author_id);
                    thread.open.last_deleted = chat.last_deleted;
                }
                let filter = self.thread(pane).and_then(|thread| thread.date_filter);
                self.send_input(Input::Open(pane, chat.clone(), filter));
                // Entries filed under an address just learned
                // match now; a rebuilt mark from before it was
                // known must not skip them.
                self.rebuilt_chats.remove(&chat.id);
                self.rebuild_indexed(&chat);
                cx.notify();
            }
            // A pane restored with this group already showing
            // never loaded its metadata: no roster reached the
            // worker seat, no pairing was asked, and senders the
            // names map could not place stayed raw `@lid` with
            // nothing in the log to say why. Load it now.
            if chat.id.is_group()
                && self
                    .thread(pane)
                    .is_some_and(|thread| thread.group.is_none())
            {
                self.load_group(chat.id.clone(), cx);
            }
            return;
        }
        if chat.id.is_group() {
            self.load_group(chat.id.clone(), cx);
        } else {
            // The phone-number address: presence is not sent for LIDs.
            let person = if chat.id.is_bot() {
                &chat.id
            } else {
                chat.addresses
                    .iter()
                    .find(|address| address.phone_number().is_some())
                    .unwrap_or(&chat.id)
            };
            let watching = self.protocol.read(cx).watch_presence(person, cx);
            cx.background_spawn(async move {
                if let Err(error) = watching.await {
                    tracing::debug!(%error, "presence not watched");
                }
            })
            .detach();
        }
        // Rows kept from the last showing paint in this same
        // frame; the worker re-reads the store behind them and
        // replaces them when it answers, so a reopened chat is
        // never a blank loading pane. A chat never shown this
        // run starts empty, as before.
        let filter = self
            .prefs
            .date_filters
            .get(chat.id.as_str())
            .and_then(|rule| DateFilter::parse(rule));
        // Kept rows are the whole chat's newest window; under a
        // filter they would paint days the filter excludes.
        let cached = filter
            .is_none()
            .then(|| {
                self.recent
                    .get(&chat.id)
                    .or_else(|| self.light.get(&chat.id))
            })
            .flatten();
        self.threads.insert(
            pane,
            Thread {
                open: chat.clone(),
                loaded: cached.is_some(),
                items: cached.map_or_else(|| Arc::from([]), |kept| Arc::clone(&kept.items)),
                pinned: cached.map_or_else(Vec::new, |kept| kept.pinned.clone()),
                group: None,
                seen: Presence::default(),
                older: cached.map_or_default(|kept| kept.older),
                going_back: None,
                auto_asked: 0,
                ask_diag: None,
                date_filter: filter,
            },
        );
        self.send_input(Input::Open(pane, chat.clone(), filter));
        self.rebuild_indexed(&chat);
        cx.notify();
    }

    /// Closes `pane`'s chat, leaving none there.
    pub fn close(&mut self, pane: Pane, cx: &mut Context<Self>) {
        if self.threads.remove(&pane).is_none() {
            return;
        }
        self.send_input(Input::Close(pane));
        cx.notify();
    }

    /// Records that `pane`'s chat's notifications were silenced or not.
    pub fn set_muted(&mut self, pane: Pane, muted: bool, cx: &mut Context<Self>) {
        if let Some(thread) = self.threads.get_mut(&pane) {
            thread.open.muted = muted;
            cx.notify();
        }
    }

    /// Whether the person in `pane`'s one-to-one chat is online, typing or
    /// recording, or when they were last seen.
    pub(crate) fn presence_line(&self, pane: Pane, cx: &App) -> Option<String> {
        let thread = self.thread(pane)?;
        let doing = Some(&thread.open)
            .filter(|open| !open.id.is_group() && self.prefs.typing_indicators)
            .and_then(|open| {
                self.typing
                    .in_chat(&open.addresses)
                    .first()
                    .map(|(_, doing)| *doing)
            });
        thread.seen.label(doing, Local::now(), |text| cx.tr(text))
    }

    /// Shows `pane`'s chat back to the messages sent at `sent_at`, so one
    /// sent then can be gone to.
    pub(crate) fn reach(&self, pane: Pane, sent_at: i64) {
        self.send_input(Input::Reach(pane, sent_at));
    }

    /// The date filter applied to `pane`'s chat, if any: the
    /// sign over its messages and its quick reset read this.
    pub(crate) fn date_filter(&self, pane: Pane) -> Option<DateFilter> {
        self.thread(pane).and_then(|thread| thread.date_filter)
    }

    /// Applies `filter` to `pane`'s chat (`None` resets it to
    /// the whole chat), kept per chat in the settings file until
    /// reset. A quick filter is kept as its rule, so "Today"
    /// still means today tomorrow.
    pub(crate) fn set_date_filter(
        &mut self,
        pane: Pane,
        filter: Option<DateFilter>,
        cx: &mut Context<Self>,
    ) {
        let Some(chat) = self.open_chat(pane).map(|chat| chat.id.clone()) else {
            return;
        };
        match filter {
            Some(filter) => {
                self.prefs
                    .date_filters
                    .insert(chat.as_str().to_owned(), filter.key());
            }
            None => {
                self.prefs.date_filters.remove(chat.as_str());
            }
        }
        for thread in self.threads_of(&chat) {
            thread.date_filter = filter;
            thread.loaded = false;
            thread.items = Arc::from([]);
            thread.going_back = None;
        }
        self.recent.remove(&chat);
        self.recent_order.retain(|kept| kept != &chat);
        self.light.remove(&chat);
        self.light_order.retain(|kept| kept != &chat);
        self.send_input(Input::DateFilter(pane, filter));
        self.keep_prefs(cx);
    }

    /// The panes showing `chat`.
    pub(super) fn threads_of(&mut self, chat: &ChatId) -> impl Iterator<Item = &mut Thread> {
        self.threads
            .values_mut()
            .filter(move |thread| thread.open.id == *chat || thread.open.addresses.contains(chat))
    }

    /// Shows a group just made here by its subject, with this
    /// account alone in it, until its metadata lands: direct
    /// adding is off (fix343), so the people picked for it are
    /// not members yet and must not be shown as such. A new
    /// group has no history to name it, and its header otherwise
    /// reads as an unknown contact with no participants under it.
    pub fn seed_new_group(&mut self, chat: &ChatId, subject: &str, cx: &mut Context<Self>) {
        let seeded: Vec<Member> = self
            .protocol
            .read(cx)
            .me()
            .map(|me| Member {
                address: me.phone.clone(),
                phone: Some(me.phone),
                username: None,
                role: Role::Owner,
            })
            .into_iter()
            .collect();
        for thread in self.threads_of(chat) {
            if !subject.trim().is_empty() {
                thread.open.title = subject.to_owned().into();
            }
            if thread.group.is_none() {
                thread.group = Some(GroupInfo {
                    own_admin: true,
                    subject: subject.to_owned(),
                    members: seeded.clone(),
                    ..GroupInfo::default()
                });
            }
        }
        // The real metadata replaces the seed, and is asked again
        // if the first answer is not ready yet.
        self.load_group(chat.clone(), cx);
        cx.notify();
    }

    pub(super) fn load_group(&mut self, chat: ChatId, cx: &mut Context<Self>) {
        self.load_group_attempt(chat, 0, cx);
    }

    fn load_group_attempt(&mut self, chat: ChatId, attempt: u8, cx: &mut Context<Self>) {
        let loading = self.protocol.read(cx).group_info(&chat, cx);
        let protocol = self.protocol.clone();
        // The chat cache beside the message store holds the
        // persisted pairing ask counts every ask path shares.
        let chats_db = self.store_path.with_file_name("chats.db");
        cx.spawn(async move |this, cx| {
            // A group just made (here or on the phone) may not
            // answer metadata at once; asking again a few times
            // beats a header stuck without subject or participants
            // until the chat is reopened.
            let group = match loading.await {
                Ok(group) if !group.members.is_empty() => Some(group),
                // Empty-before-first-answer only: retrying a
                // server refusal (rate overlimit) is exactly the
                // burst that provokes enforcement (fix335).
                Ok(_) if attempt < 3 => {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(2 << attempt))
                        .await;
                    let _ = this.update(cx, |log, cx| {
                        if log.threads_of(&chat).next().is_some() {
                            log.load_group_attempt(chat.clone(), attempt + 1, cx);
                        }
                    });
                    return;
                }
                Ok(group) => Some(group),
                Err(error) => {
                    // In the log file, not only tracing: a group
                    // whose metadata never lands keeps raw `@lid`
                    // senders, and the log must say that is why.
                    natizap_ui::log_note(&format!(
                        "lid pairing: group load failed, metadata refused: {error}"
                    ));
                    None
                }
            };
            let Some(mut group) = group else { return };
            // Members whose other address the roster does not
            // give: a LID with no number, and a number with no
            // LID. The second is the one that left a sender raw:
            // the roster carried him under his number alone
            // while his history messages are filed under his
            // LID, so he was never asked for and his bubble
            // showed the raw `@lid` his profile press resolved
            // live. Ask both directions, as the chat list asks
            // for a chat, so a name saved (or verified for
            // their business) under either address names their
            // bubbles.
            let mut unresolved: Vec<ChatId> = Vec::new();
            for member in &group.members {
                let by_lid = member.address.as_str().ends_with("@lid");
                let phone = member
                    .phone
                    .clone()
                    .or_else(|| (!by_lid).then(|| member.address.clone()));
                let lid_known = group.phones.iter().any(|(address, known)| {
                    address.as_str().ends_with("@lid") && phone.as_ref() == Some(known)
                });
                let ask = if by_lid {
                    member.phone.is_none()
                } else {
                    !lid_known
                };
                if ask && !unresolved.contains(&member.address) {
                    unresolved.push(member.address.clone());
                }
            }
            // The persisted cap: a member already asked
            // undisclosed the cap of times in total — earlier
            // runs, or by the chat list, a bubble or a sender
            // ask — is not asked again on every group load, only
            // after the retry horizon.
            let unresolved_count = unresolved.len();
            let due_path = chats_db.clone();
            let unresolved = cx
                .background_executor()
                .spawn(async move { lid_asks_due(&due_path, &unresolved, lid_ask_now()) })
                .await;
            let mut disclosed = 0usize;
            let mut answered: Vec<ChatId> = Vec::new();
            let mut disclosed_pairs: Vec<(ChatId, ChatId)> = Vec::new();
            // Plan B first: the roster itself carries a username
            // for members whose number WhatsApp will not disclose,
            // so their bubbles read `@username` even when every
            // pairing ask below comes back undisclosed.
            let roster_usernames = group.usernames.len();
            let mut usernames: Vec<(ChatId, String)> = group.usernames.clone();
            for batch in unresolved.chunks(50) {
                let asking = protocol.read_with(cx, |protocol, cx| protocol.lid_pairs(batch, cx));
                match asking.await {
                    Ok(found) => {
                        disclosed += found.pairs.len();
                        answered.extend(batch.iter().cloned());
                        disclosed_pairs.extend(found.pairs.iter().cloned());
                        usernames.extend(found.usernames);
                        for (lid, phone) in found.pairs {
                            if !group.phones.contains(&(lid.clone(), phone.clone())) {
                                group.phones.push((lid.clone(), phone.clone()));
                            }
                            for member in &mut group.members {
                                if member.address == lid && member.phone.is_none() {
                                    member.phone = Some(phone.clone());
                                }
                            }
                        }
                    }
                    Err(error) => {
                        natizap_ui::log_note(&format!(
                            "lid pairing: group roster ask refused: {error}"
                        ));
                    }
                }
            }
            // Always, even when nobody was unresolved: the
            // absence of this line once hid whether the group
            // load had run at all, while a sender the roster
            // does not carry stayed raw `@lid`.
            // Count the answered ask toward the persisted cap;
            // a refused batch counts nothing.
            cx.background_executor()
                .spawn(async move {
                    lid_asks_record(&chats_db, &answered, &disclosed_pairs, lid_ask_now());
                })
                .await;
            natizap_ui::log_note(&format!(
                "lid pairing: group load members {}, roster asked {}, capped {}, disclosed {disclosed}, roster usernames {roster_usernames}",
                group.members.len(),
                unresolved.len(),
                unresolved_count - unresolved.len()
            ));
            let _ = this.update(cx, |log, cx| {
                let members = Members {
                    community_admins: if group.community_announcements {
                        group.admins.clone()
                    } else {
                        Vec::new()
                    },
                    phones: group.phones.iter().cloned().collect(),
                    names: username_names(&usernames),
                };
                // The chat may have closed meanwhile.
                let mut shown = false;
                for thread in log.threads_of(&chat) {
                    // The subject WhatsApp reports names the header,
                    // over whatever unnamed title it opened with.
                    if !group.subject.trim().is_empty() {
                        thread.open.title = group.subject.clone().into();
                    }
                    thread.group = Some(group.clone());
                    shown = true;
                }
                if shown {
                    log.send_input(Input::Members(chat, members));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Asks WhatsApp for the pairing behind every bubble sender
    /// in `chat` still named by a raw `@lid`: the roster ask
    /// covers members only, so a sender who left the group, or
    /// whom the loaded roster does not carry, was asked nowhere
    /// and stayed raw while their profile press resolved a name
    /// and number live. Learned pairs merge into the group's
    /// phones and reach the worker seat, so the bubbles rename
    /// in place. Each sender is asked once a run, and never past
    /// the persisted cap of undisclosed asks in total; a refused
    /// ask may be tried again after a minute.
    pub(super) fn ask_bubble_senders(
        &mut self,
        chat: &ChatId,
        items: &[Item],
        cx: &mut Context<Self>,
    ) {
        let now = std::time::Instant::now();
        let known: Vec<ChatId> = self
            .threads
            .values()
            .filter(|thread| thread.open.id == *chat)
            .filter_map(|thread| thread.group.as_ref())
            .flat_map(|group| group.phones.iter().map(|(lid, _)| lid.clone()))
            .collect();
        let lids: Vec<ChatId> = raw_lid_senders(items)
            .into_iter()
            // A sender already paired (number showing) is still
            // asked once: the same answer carries their username,
            // which stands beside the number. Raw `@lid` senders
            // the roster already paired are the only ones skipped.
            .filter(|lid| {
                !known.contains(lid)
                    || items.iter().any(|item| {
                        matches!(item, Item::Bubble(bubble)
                            if bubble.author.as_ref().is_some_and(|author| {
                                &author.id == lid && is_number_only(author)
                            }))
                    })
            })
            .filter(|lid| match self.sender_asked.get(lid) {
                None => true,
                Some(None) => false,
                Some(Some(retry_at)) => *retry_at <= now,
            })
            .collect();
        if lids.is_empty() {
            return;
        }
        // Marked while asking, so a reading landing mid-ask does
        // not ask the same sender twice.
        for lid in &lids {
            self.sender_asked.insert(
                lid.clone(),
                Some(now + std::time::Duration::from_secs(3600)),
            );
        }
        let protocol = self.protocol.clone();
        let chat = chat.clone();
        let chats_db = self.store_path.with_file_name("chats.db");
        cx.spawn(async move |this, cx| {
            // The persisted cap, shared with every other ask
            // path: a sender at the cap is not asked again this
            // run either, only after the retry horizon.
            let due_path = chats_db.clone();
            let lids = cx
                .background_executor()
                .spawn(async move { lid_asks_due(&due_path, &lids, lid_ask_now()) })
                .await;
            if lids.is_empty() {
                return;
            }
            let mut answered: Vec<ChatId> = Vec::new();
            let mut pairs: Vec<(ChatId, ChatId)> = Vec::new();
            let mut usernames: Vec<(ChatId, String)> = Vec::new();
            let mut refused = false;
            for batch in lids.chunks(50) {
                let asking = protocol.read_with(cx, |protocol, cx| protocol.lid_pairs(batch, cx));
                match asking.await {
                    Ok(found) => {
                        answered.extend(batch.iter().cloned());
                        pairs.extend(found.pairs);
                        usernames.extend(found.usernames);
                    }
                    Err(error) => {
                        refused = true;
                        natizap_ui::log_note(&format!(
                            "lid pairing: bubble sender ask refused: {error}"
                        ));
                    }
                }
            }
            // Count the answered ask toward the persisted cap;
            // a refused batch counts nothing.
            let disclosed_pairs = pairs.clone();
            cx.background_executor()
                .spawn(async move {
                    lid_asks_record(&chats_db, &answered, &disclosed_pairs, lid_ask_now());
                })
                .await;
            natizap_ui::log_note(&format!(
                "lid pairing: bubble senders asked {}, disclosed {}",
                lids.len(),
                pairs.len()
            ));
            let _ = this.update(cx, |log, cx| {
                let retry_at =
                    refused.then(|| std::time::Instant::now() + std::time::Duration::from_secs(60));
                for lid in &lids {
                    log.sender_asked.insert(lid.clone(), retry_at);
                }
                if pairs.is_empty() && usernames.is_empty() {
                    return;
                }
                let mut phones: Vec<(ChatId, ChatId)> = Vec::new();
                let mut community_admins: Vec<ChatId> = Vec::new();
                let mut shown = false;
                for thread in log.threads_of(&chat) {
                    shown = true;
                    if let Some(group) = &mut thread.group {
                        for pair in &pairs {
                            if !group.phones.contains(pair) {
                                group.phones.push(pair.clone());
                            }
                            for member in &mut group.members {
                                if member.address == pair.0 && member.phone.is_none() {
                                    member.phone = Some(pair.1.clone());
                                }
                            }
                        }
                        phones.clone_from(&group.phones);
                        if group.community_announcements {
                            community_admins.clone_from(&group.admins);
                        }
                    }
                }
                if !shown {
                    return;
                }
                for pair in &pairs {
                    if !phones.contains(pair) {
                        phones.push(pair.clone());
                    }
                }
                let members = Members {
                    community_admins,
                    phones: phones.into_iter().collect(),
                    names: username_names(&usernames),
                };
                log.send_input(Input::Members(chat, members));
                cx.notify();
            });
        })
        .detach();
    }
}

/// Usernames a pairing ask learned, as a names map the worker
/// merges into its own: the bubble then reads `@username`
/// beside the number instead of the number alone.
fn username_names(usernames: &[(ChatId, String)]) -> Arc<HashMap<ChatId, PersonName>> {
    Arc::new(
        usernames
            .iter()
            .map(|(address, username)| {
                (
                    address.clone(),
                    PersonName {
                        username: Some(username.clone()),
                        ..PersonName::default()
                    },
                )
            })
            .collect(),
    )
}

/// Bubble senders still named by their raw `@lid` address, or by
/// their number alone with no name beside it, once each: nobody
/// here could pair or name them from the roster, the store or
/// the names map, and the pairing ask is also where their
/// username is learned.
fn raw_lid_senders(items: &[Item]) -> Vec<ChatId> {
    let mut lids: Vec<ChatId> = Vec::new();
    for item in items {
        let Item::Bubble(bubble) = item else { continue };
        let Some(author) = &bubble.author else {
            continue;
        };
        if (is_raw_lid(author) || is_number_only(author)) && !lids.contains(&author.id) {
            lids.push(author.id.clone());
        }
    }
    lids
}

/// Whether `author` is named by their number alone: no saved,
/// business or chosen name, and no username beside it yet.
fn is_number_only(author: &crate::authors::Author) -> bool {
    author.phone.is_none()
        && author
            .profile
            .phone_number()
            .is_some_and(|number| number == author.name.as_str())
}

/// Whether `author` is still named by their raw `@lid` address.
fn is_raw_lid(author: &crate::authors::Author) -> bool {
    author.id.as_str().ends_with("@lid") && author.name.as_str() == author.id.as_str()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::authors::{Author, Tint};

    fn author(id: &str, name: &str) -> Author {
        Author {
            id: ChatId::new(id),
            profile: ChatId::new(id),
            name: name.to_owned().into(),
            phone: None,
            color: Tint::Muted,
            role: None,
        }
    }

    #[test]
    fn only_a_sender_named_by_their_lid_is_raw() {
        assert!(is_raw_lid(&author(
            "270450215149696@lid",
            "270450215149696@lid"
        )));
        assert!(!is_raw_lid(&author(
            "270450215149696@lid",
            "HW GSC Ahsan Younas NK SAMC"
        )));
        assert!(!is_raw_lid(&author(
            "923090200591@s.whatsapp.net",
            "923090200591@s.whatsapp.net"
        )));
    }
}

/// The timeline's name for a change WhatsApp reported.
fn note_kind(kind: GroupNoticeKind) -> NoteKind {
    match kind {
        GroupNoticeKind::Subject => NoteKind::Subject,
        GroupNoticeKind::Description => NoteKind::Description,
        GroupNoticeKind::Settings => NoteKind::Settings,
        GroupNoticeKind::Add => NoteKind::Add,
        GroupNoticeKind::Remove => NoteKind::Remove,
        GroupNoticeKind::Leave => NoteKind::Leave,
        GroupNoticeKind::Promote => NoteKind::Promote,
        GroupNoticeKind::Demote => NoteKind::Demote,
        GroupNoticeKind::Join => NoteKind::Join,
        GroupNoticeKind::Created => NoteKind::Created,
        GroupNoticeKind::Deleted => NoteKind::Deleted,
    }
}
