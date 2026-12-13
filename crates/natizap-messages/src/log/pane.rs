//! The chats on screen, one per pane, each with what is known of it.

use std::sync::Arc;

use chrono::Local;
use gpui::{App, AppContext as _, Context};
use natizap_protocol::{ChatId, GroupInfo};
use natizap_ui::Tr as _;

use super::{Input, MessageLog, OpenChat, Pinned, worker};
use crate::items::{Item, Members};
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
    pub(super) items: Arc<[Item]>,
    pub(super) pinned: Option<Pinned>,
    /// Who runs it and who may write, when it is a group, once known.
    pub(super) group: Option<GroupInfo>,
    /// Whether the person in it, a one-to-one chat, is around.
    pub(super) seen: Presence,
    /// Where the messages before those shown are.
    pub(super) older: super::Older,
    /// The older messages asked for and not shown yet.
    pub(super) going_back: Option<super::older::GoingBack>,
    /// Its rows were read at least once: before that it is loading,
    /// not empty.
    pub(super) loaded: bool,
    /// Reading its rows took too long: the pane offers a retry
    /// instead of saying loading forever.
    pub(super) load_stuck: bool,
    /// Why loading is taking long, once known: queue lengths and
    /// how many rows the store holds for this chat, so the card
    /// says something checkable instead of only "taking long".
    pub(super) load_diag: Option<gpui::SharedString>,
    /// How many times the phone was asked on its own for this
    /// opening, the chat having nothing kept here: retried a few
    /// times, then left to the button.
    pub(super) auto_asked: u8,
    /// What the last history ask did, for the empty card: sent,
    /// refused, or unanswered, with the attempt count.
    pub(super) ask_diag: Option<gpui::SharedString>,
}

impl MessageLog {
    fn thread(&self, pane: Pane) -> Option<&Thread> {
        self.threads.get(&pane)
    }

    /// The chat on screen in `pane`, if any.
    #[must_use]
    pub fn open_chat(&self, pane: Pane) -> Option<&OpenChat> {
        self.thread(pane).map(|thread| &thread.open)
    }

    /// Every pane with a chat on screen, and its chat.
    pub fn open_chats(&self) -> impl Iterator<Item = (Pane, &OpenChat)> {
        self.threads
            .iter()
            .map(|(pane, thread)| (*pane, &thread.open))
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

    /// The pinned message of `pane`'s chat, if any.
    pub(crate) fn pinned(&self, pane: Pane) -> Option<&Pinned> {
        self.thread(pane)?.pinned.as_ref()
    }

    /// Who runs `pane`'s group and who may write in it, once known.
    pub(crate) fn group(&self, pane: Pane) -> Option<&GroupInfo> {
        self.thread(pane)?.group.as_ref()
    }

    /// Shows `chat` in `pane` and acknowledges its unread messages.
    pub fn open(&mut self, pane: Pane, chat: OpenChat, cx: &mut Context<Self>) {
        if self.open_chat(pane).is_some_and(|open| open.id == chat.id) {
            return;
        }
        if chat.id.is_group() {
            self.load_group(chat.id.clone(), cx);
        } else {
            // The phone-number address: presence is not sent for LIDs.
            let person = chat
                .addresses
                .iter()
                .find(|address| address.phone_number().is_some())
                .unwrap_or(&chat.id);
            let watching = self.protocol.read(cx).watch_presence(person, cx);
            cx.background_spawn(async move {
                if let Err(error) = watching.await {
                    tracing::debug!(%error, "presence not watched");
                }
            })
            .detach();
        }
        self.threads.insert(
            pane,
            Thread {
                open: chat.clone(),
                items: Arc::from([]),
                pinned: None,
                group: None,
                seen: Presence::default(),
                older: super::Older::default(),
                going_back: None,
                loaded: false,
                load_stuck: false,
                load_diag: None,
                auto_asked: 0,
                ask_diag: None,
            },
        );
        self.send_input(Input::Open(pane, chat.clone()));
        self.read_direct(pane, chat, cx);
        self.watch_loading(pane, cx);
        cx.notify();
    }

    /// Reads `chat`'s rows straight from the store file, read-only,
    /// bypassing the worker queue: what is on disk shows at once
    /// even while history sync floods the worker after a relink.
    /// The worker refreshes the seat afterwards; if it answered
    /// first, this read is dropped.
    fn read_direct(&self, pane: Pane, chat: OpenChat, cx: &mut Context<Self>) {
        let path = self.store_path.clone();
        let members = Members {
            names: Arc::clone(&self.names),
            ..Members::default()
        };
        let reading = cx.background_spawn(async move {
            let store = MessageStore::open_readonly(&path)
                .inspect_err(
                    |error| tracing::warn!(%error, "direct chat read could not open the store"),
                )
                .ok()?;
            Some(worker::read_output(&store, &chat, &members))
        });
        cx.spawn(async move |log, cx| {
            if let Some(output) = reading.await {
                let _ = log.update(cx, |log, cx| {
                    let waiting = log.threads.get(&pane).is_some_and(|thread| !thread.loaded);
                    if waiting {
                        log.receive(output, cx);
                    }
                });
            }
        })
        .detach();
    }

    /// A report for copying into a bug report when a chat stands
    /// empty: what history sync brought this run, what the store
    /// holds in all and for this chat, and the keys involved.
    pub(crate) fn diagnostics(&self, pane: Pane, cx: &App) -> gpui::Task<String> {
        let path = self.store_path.clone();
        let (control, history, bulk, handled, pending) = self.queue_lengths();
        let open = self.open_chat(pane).cloned();
        cx.background_spawn(async move {
            let mut lines = vec![crate::sync::history_diagnostics()];
            lines.push(format!(
                "waiting inputs: {control} control, {history} history, {bulk} bulk; worker handled {handled} inputs this run, {pending} changes pending"
            ));
            if let Some(open) = &open {
                lines.push(format!(
                    "chat: {} addresses: {} last_id: {} last_at: {:?}",
                    open.id.as_str(),
                    open.addresses
                        .iter()
                        .map(ChatId::as_str)
                        .collect::<Vec<_>>()
                        .join(", "),
                    open.last_id.as_deref().unwrap_or("-"),
                    open.last_at
                ));
            }
            match crate::health::fallback() {
                Some(reason) => lines.push(format!("store fallback: {reason}")),
                None => lines.push("store fallback: none, store opened from disk".into()),
            }
            let describe = |file: &std::path::Path| match std::fs::metadata(file) {
                Ok(meta) => format!(
                    "{} bytes, modified {}",
                    meta.len(),
                    meta.modified()
                        .map(|at| {
                            chrono::DateTime::<Local>::from(at)
                                .format("%Y-%m-%d %H:%M:%S")
                                .to_string()
                        })
                        .unwrap_or_else(|_| "unknown".into())
                ),
                Err(_) => "absent".into(),
            };
            lines.push(format!(
                "store file {}: {}",
                path.display(),
                describe(&path)
            ));
            let wal = std::path::PathBuf::from(format!("{}-wal", path.display()));
            lines.push(format!("store WAL {}: {}", wal.display(), describe(&wal)));
            match MessageStore::open_readonly(&path) {
                Ok(store) => {
                    match store.totals() {
                        Ok((total, chats)) => lines.push(format!(
                            "store: {total} messages under {chats} chat addresses"
                        )),
                        Err(error) => lines.push(format!("store totals failed: {error}")),
                    }
                    if let Some(open) = &open {
                        match store.count_for(&open.addresses) {
                            Ok(rows) => lines.push(format!("rows for this chat: {rows}")),
                            Err(error) => {
                                lines.push(format!("count for this chat failed: {error}"))
                            }
                        }
                    }
                }
                Err(error) => lines.push(format!("store could not be opened read-only: {error}")),
            }
            let notes = crate::health::recent_notes();
            if !notes.is_empty() {
                lines.push("recent store/history log (also in yayachats.log beside the store):".into());
                lines.extend(notes);
            }
            lines.join("\n")
        })
    }

    /// Reads `pane`'s chat again from the store, as a retry when its
    /// first read never came back.
    pub(crate) fn reopen(&mut self, pane: Pane, cx: &mut Context<Self>) {
        let Some(thread) = self.threads.get_mut(&pane) else {
            return;
        };
        thread.loaded = false;
        thread.load_stuck = false;
        thread.load_diag = None;
        thread.auto_asked = 0;
        let chat = thread.open.clone();
        tracing::warn!(
            chat = chat.id.as_str(),
            "retrying a chat whose messages never loaded"
        );
        self.send_input(Input::Open(pane, chat.clone()));
        self.read_direct(pane, chat, cx);
        self.watch_loading(pane, cx);
        cx.notify();
    }

    /// If `pane`'s rows have not been read in a while, the pane says
    /// so and offers a retry rather than loading forever: the worker
    /// may be buried in a history sync, or the store slow to open.
    fn watch_loading(&self, pane: Pane, cx: &mut Context<Self>) {
        let chat = self.open_chat(pane).map(|open| open.clone());
        cx.spawn(async move |log, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(5))
                .await;
            // Still loading after 5 seconds: say why, with numbers
            // read straight from the store file and the queues.
            let diag = log.update(cx, |log, cx| {
                let thread = log.threads.get_mut(&pane)?;
                if thread.loaded
                    || chat.as_ref().map(|open| &open.id) != Some(&thread.open.id)
                {
                    return None;
                }
                thread.load_stuck = true;
                cx.notify();
                Some((log.store_path.clone(), log.queue_lengths()))
            });
            let Ok(Some((path, (control, history, bulk, handled, pending)))) = diag else {
                return;
            };
            let Some(open) = chat else { return };
            let addresses = open.addresses.clone();
            let counted = cx
                .background_spawn(async move {
                    let rows = MessageStore::open_readonly(&path)
                        .and_then(|store| store.count_for(&addresses));
                    (rows, std::fs::metadata(&path).map(|meta| meta.len()))
                })
                .await;
            let (rows, size) = counted;
            let note = match rows {
                Ok(rows) => format!(
                    "Store holds {rows} messages for this chat ({} addresses).                      Waiting inputs: {control} control, {history} history, {bulk} bulk; worker handled {handled}, {pending} changes pending.                      Store file: {} MB. Chat: {}",
                    open.addresses.len(),
                    size.map_or(0, |bytes| bytes / 1_000_000),
                    open.id.as_str(),
                ),
                Err(error) => format!(
                    "The store file could not be read directly: {error}.                      Waiting inputs: {control} control, {history} history, {bulk} bulk; worker handled {handled}, {pending} changes pending. Chat: {}",
                    open.id.as_str(),
                ),
            };
            tracing::warn!(chat = open.id.as_str(), "{note}");
            let _ = log.update(cx, |log, cx| {
                if let Some(thread) = log.threads.get_mut(&pane)
                    && !thread.loaded
                    && thread.open.id == open.id
                {
                    thread.load_diag = Some(note.into());
                    cx.notify();
                }
            });
        })
        .detach();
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
            .filter(|open| !open.id.is_group())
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

    /// The panes showing `chat`.
    pub(super) fn threads_of(&mut self, chat: &ChatId) -> impl Iterator<Item = &mut Thread> {
        self.threads
            .values_mut()
            .filter(move |thread| thread.open.id == *chat)
    }

    pub(super) fn load_group(&mut self, chat: ChatId, cx: &mut Context<Self>) {
        let loading = self.protocol.read(cx).group_info(&chat, cx);
        cx.spawn(async move |this, cx| match loading.await {
            Ok(group) => {
                let _ = this.update(cx, |log, cx| {
                    let members = Members {
                        community_admins: if group.community_announcements {
                            group.admins.clone()
                        } else {
                            Vec::new()
                        },
                        phones: group.phones.iter().cloned().collect(),
                        ..Members::default()
                    };
                    // The chat may have closed meanwhile.
                    let mut shown = false;
                    for thread in log.threads_of(&chat) {
                        thread.group = Some(group.clone());
                        shown = true;
                    }
                    if shown {
                        log.send_input(Input::Members(chat, members));
                        cx.notify();
                    }
                });
            }
            Err(error) => tracing::debug!(%error, "group details unavailable"),
        })
        .detach();
    }
}
