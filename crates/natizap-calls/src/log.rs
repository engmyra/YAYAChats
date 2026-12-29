//! The account's call history, kept in step with WhatsApp in the
//! background.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use gpui::{AppContext as _, Context, Entity, SharedString, Task};
use natizap_protocol::whatsapp_rust::prelude::Event;
use natizap_protocol::{CallFollower, CallOutcome, CallRecord, ChatId, Protocol};

use crate::group::{CallGroup, collapse};
use crate::store::{CallStore, upcoming_key};

/// What the history's worker hears.
enum Input {
    Event(Arc<Event>),
    /// Calls kept elsewhere before the history had them.
    Import(Vec<CallRecord>),
    /// Records the user removed from Calls (fix426): their ids,
    /// and the dedup keys of any Upcoming meetings among them.
    Remove(Vec<String>, Vec<String>),
    /// Every record removed from Calls at once (fix426).
    Clear,
}

/// Every call that rang on the account's devices or was made from its
/// phone, newest first.
pub struct CallLog {
    calls: Vec<CallRecord>,
    inputs: async_channel::Sender<Input>,
    /// What people and groups are called, by every address they go by.
    titles: HashMap<ChatId, SharedString>,
    notice: Option<SharedString>,
    _tasks: [Task<()>; 3],
}

/// Calls the history just filed, from any of its sources, for their chats
/// to show.
#[derive(Debug, Clone)]
pub struct CallsFiled(pub Vec<CallRecord>);

impl gpui::EventEmitter<CallsFiled> for CallLog {}

impl std::fmt::Debug for CallLog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CallLog")
            .field("calls", &self.calls.len())
            .finish_non_exhaustive()
    }
}

impl CallLog {
    /// Keeps the call history in the store at `path`, learning calls
    /// through `protocol`.
    pub fn new(protocol: &Entity<Protocol>, path: PathBuf, cx: &mut Context<Self>) -> Self {
        let events = protocol.read(cx).subscribe(CallFollower::EVENTS);
        let mut follower = protocol.read(cx).call_follower();
        let (inputs_tx, inputs) = async_channel::unbounded();
        let forward_tx = inputs_tx.clone();
        let forward = cx.background_spawn(async move {
            while let Ok(event) = events.recv().await {
                if forward_tx.send(Input::Event(event)).await.is_err() {
                    break;
                }
            }
        });
        let (lists_tx, lists) = async_channel::unbounded();
        let work = cx.background_spawn(async move {
            let mut notice = None;
            let opened = CallStore::open(&path).or_else(|error| {
                tracing::error!(%error, "could not open the call history; keeping it in memory");
                notice = Some(SharedString::from(
                    "The call history could not be opened, so it is kept in memory only and will be lost when the app closes.",
                ));
                CallStore::in_memory()
            });
            let mut store = match opened {
                Ok(store) => store,
                Err(error) => {
                    tracing::error!(%error, "no call history at all");
                    return;
                }
            };
            // At first, every call kept: each shows in its chat, those
            // kept before chats showed calls among them. A call already
            // in its chat stays as it was.
            let mut filed = None;
            loop {
                match store.recent() {
                    Ok(calls) => {
                        // Upcoming scheduled calls are not filed into
                        // their chats as calls that happened (fix382).
                        let filed = filed
                            .take()
                            .unwrap_or_else(|| {
                                calls
                                    .iter()
                                    .filter(|call| call.outcome != CallOutcome::Upcoming)
                                    .cloned()
                                    .collect()
                            });
                        if lists_tx.send((calls, filed, notice.clone())).await.is_err() {
                            return;
                        }
                    }
                    Err(error) => tracing::error!(%error, "could not read the call history"),
                }
                // Waits for the next call that ended, calls to
                // import, or records to remove.
                let kept = loop {
                    let Ok(input) = inputs.recv().await else {
                        return;
                    };
                    match input {
                        Input::Event(event) => {
                            let ended = follower.hear(&event);
                            if !ended.is_empty() {
                                break store.keep(&ended);
                            }
                        }
                        Input::Import(calls) => break store.keep_new(&calls),
                        // Removed records file nothing in their
                        // chats; the loop above re-reads what is
                        // left and the pane redraws without them.
                        Input::Remove(ids, keys) => {
                            break store.remove(&ids, &keys).map(|deleted| {
                                natizap_ui::log_note(&format!(
                                    "calls: removed {deleted} record(s) from Calls ({} id(s), {} meeting key(s)); local only, poll stops for them",
                                    ids.len(),
                                    keys.len()
                                ));
                                Vec::new()
                            });
                        }
                        Input::Clear => {
                            break store.clear().map(|deleted| {
                                natizap_ui::log_note(&format!(
                                    "calls: cleared all {deleted} record(s) from Calls; local only, poll stops for them"
                                ));
                                Vec::new()
                            });
                        }
                    }
                };
                // Only calls actually kept file in their chats: a
                // removed call replayed by a sync files nowhere
                // (fix426).
                filed = Some(match kept {
                    Ok(calls) => calls
                        .into_iter()
                        .filter(|call| call.outcome != CallOutcome::Upcoming)
                        .collect(),
                    Err(error) => {
                        tracing::error!(%error, "could not keep calls");
                        Vec::new()
                    }
                });
            }
        });
        let apply = cx.spawn(async move |this, cx| {
            while let Ok((calls, filed, notice)) = lists.recv().await {
                if this
                    .update(cx, |log, cx| {
                        log.calls = calls;
                        log.notice = notice;
                        if !filed.is_empty() {
                            cx.emit(CallsFiled(filed));
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            calls: Vec::new(),
            inputs: inputs_tx,
            titles: HashMap::new(),
            notice: None,
            _tasks: [forward, work, apply],
        }
    }

    /// Why the call history is not on disk, when it is not.
    #[must_use]
    pub fn store_notice(&self) -> Option<SharedString> {
        self.notice.clone()
    }

    /// Takes `calls` kept elsewhere before the history had them, such as the
    /// missed calls the message store kept; calls already here stay as
    /// they are.
    pub fn import(&self, calls: Vec<CallRecord>) {
        if self.inputs.try_send(Input::Import(calls)).is_err() {
            tracing::error!("call history worker stopped");
        }
    }

    /// Removes the records `ids` name from Calls for good
    /// (fix426), in this app only: nothing is cancelled for
    /// anyone else and the phone keeps its own history. An
    /// Upcoming meeting goes under every id its sources gave it
    /// and by its dedup key, so neither source resurrects it, and
    /// it leaves `upcoming()` at once -- the desk's waiting-room
    /// poll and approval watch read that list each round, so they
    /// stop for it without being told.
    pub fn remove(&mut self, ids: &[String], cx: &mut Context<Self>) {
        let keys: Vec<String> = self
            .calls
            .iter()
            .filter(|call| ids.contains(&call.id))
            .filter_map(upcoming_key)
            .collect();
        let mut expanded: Vec<String> = ids.to_vec();
        for call in &self.calls {
            if upcoming_key(call).is_some_and(|key| keys.contains(&key))
                && !expanded.contains(&call.id)
            {
                expanded.push(call.id.clone());
            }
        }
        self.calls.retain(|call| !expanded.contains(&call.id));
        if self.inputs.try_send(Input::Remove(expanded, keys)).is_err() {
            tracing::error!("call history worker stopped");
        }
        cx.notify();
    }

    /// Removes every record from Calls for good (fix426), as
    /// [`CallLog::remove`] does one row at a time. New calls
    /// afterwards show as usual.
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.calls.clear();
        if self.inputs.try_send(Input::Clear).is_err() {
            tracing::error!("call history worker stopped");
        }
        cx.notify();
    }

    /// The calls as rows, newest first, back-to-back ones together.
    /// Upcoming scheduled calls are not history; see
    /// [`CallLog::upcoming`].
    #[must_use]
    pub fn groups(&self) -> Vec<CallGroup> {
        let history: Vec<CallRecord> = self
            .calls
            .iter()
            .filter(|call| call.outcome != CallOutcome::Upcoming)
            .cloned()
            .collect();
        collapse(&history)
    }

    /// Scheduled calls still to come, soonest first (fix382): the
    /// phone's Upcoming records and invitation messages alike, one
    /// row per call however many sources named it, and none once it
    /// is over.
    #[must_use]
    pub fn upcoming(&self) -> Vec<CallRecord> {
        let now = chrono::Local::now().timestamp();
        let mut seen: Vec<String> = Vec::new();
        let mut upcoming: Vec<CallRecord> = Vec::new();
        // Soonest first; a titled invitation beats a bare record for
        // the same call, so titled ones are taken first.
        let mut candidates: Vec<&CallRecord> = self
            .calls
            .iter()
            .filter(|call| call.outcome == CallOutcome::Upcoming)
            .filter(|call| {
                let end = call
                    .scheduled
                    .as_ref()
                    .and_then(|scheduled| scheduled.end)
                    .unwrap_or(call.at + 3600);
                end > now
                    && !call
                        .scheduled
                        .as_ref()
                        .is_some_and(|scheduled| scheduled.canceled)
            })
            .collect();
        candidates.sort_by_key(|call| {
            (
                call.at,
                // A stored broadcast-list row (fix421) never
                // beats the same call filed under a real peer.
                !call
                    .group
                    .clone()
                    .unwrap_or_else(|| call.peer.clone())
                    .is_conversation(),
                call.scheduled
                    .as_ref()
                    .is_none_or(|scheduled| scheduled.title.is_empty()),
            )
        });
        for call in candidates {
            // One row per scheduled call, by the same key a
            // removal remembers it under (fix426).
            let Some(key) = upcoming_key(call) else {
                continue;
            };
            if seen.contains(&key) {
                continue;
            }
            seen.push(key);
            upcoming.push(call.clone());
        }
        upcoming
    }

    /// What `chat` is called.
    #[must_use]
    pub fn title(&self, chat: &ChatId) -> SharedString {
        // Never a raw JID (fix421): a broadcast list, `@call`
        // pseudo-address, channel or unpaired LID with no name
        // kept read as the calling pill's
        // `<timestamp>@broadcast`. A phone number is a name;
        // anything else unnamed is an unknown contact.
        self.titles.get(chat).cloned().unwrap_or_else(|| {
            chat.phone_number()
                .unwrap_or_else(|| "Unknown contact".to_owned())
                .into()
        })
    }

    /// Names people and groups by every address they go by.
    pub fn set_titles(&mut self, titles: HashMap<ChatId, SharedString>, cx: &mut Context<Self>) {
        self.titles = titles;
        cx.notify();
    }
}
