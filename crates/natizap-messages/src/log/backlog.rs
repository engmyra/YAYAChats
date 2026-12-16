//! Reading what the message store kept, off the UI thread: status updates
//! and missed calls received before other features kept their own, drafts,
//! and who got and read a message.

use std::path::Path;
use std::sync::Arc;

use gpui::{App, AppContext as _, SharedString, Task};
use natizap_protocol::{CallOutcome, CallRecord, ChatId, ContentKind, Media};
use natizap_ui::Tr as _;

use super::Pane;
use super::{Aside, Input, MessageLog};
use crate::store::MessageStore;

/// What one person's phone said about a message this account sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Seen {
    pub(crate) name: SharedString,
    /// When it reached their phone, in Unix seconds.
    pub(crate) delivered_at: Option<i64>,
    /// When they read or played it.
    pub(crate) read_at: Option<i64>,
}

/// A status update the message store kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredStatus {
    /// Who posted it.
    pub poster: ChatId,
    pub id: String,
    /// When, in Unix seconds.
    pub sent_at: i64,
    pub kind: ContentKind,
    /// Its text or caption.
    pub text: Option<String>,
    /// The name the poster goes by.
    pub author: Option<String>,
    pub media: Option<Media>,
    /// This account posted it.
    pub mine: bool,
}

impl MessageLog {
    /// The drafts kept from before, as `(chat, text)`. Read off the UI
    /// thread.
    pub(crate) fn kept_drafts(&self, cx: &App) -> Task<Vec<(String, String, i64)>> {
        let path = self.store_path.clone();
        cx.background_spawn(async move { read(&path, MessageStore::drafts) })
    }

    /// Who got and who read this account's message `id`, and when, each
    /// named as the address book or they call themselves. Read off the UI
    /// thread.
    pub(crate) fn message_info(&self, pane: Pane, id: &str, cx: &App) -> Task<Vec<Seen>> {
        let (path, id, names) = (
            self.store_path.clone(),
            id.to_owned(),
            Arc::clone(&self.names),
        );
        let someone = cx.tr("Someone");
        // The other side of a one-to-one chat goes by the chat's own name.
        let chat = self
            .open_chat(pane)
            .map(|open| (open.addresses.clone(), open.title.to_string()));
        cx.background_spawn(async move {
            read(&path, |store| store.receipts(&id))
                .into_iter()
                .map(|receipt| {
                    let name = chat
                        .as_ref()
                        .filter(|(addresses, _)| addresses.contains(&receipt.reader))
                        .map(|(_, title)| title.clone())
                        .or_else(|| {
                            names
                                .get(&receipt.reader)
                                .and_then(|name| name.saved.clone().or_else(|| name.chosen.clone()))
                        })
                        .or_else(|| receipt.reader.phone_number())
                        .unwrap_or_else(|| someone.to_owned());
                    Seen {
                        name: name.into(),
                        delivered_at: receipt.delivered_at,
                        read_at: receipt.read_at,
                    }
                })
                .collect()
        })
    }

    /// Keeps `text` as `chat`'s draft for the next launch, or forgets it.
    pub(crate) fn keep_draft(&self, chat: &str, draft: Option<(String, i64)>) {
        self.send_input(Input::Aside(Aside::Draft(chat.to_owned(), draft)));
    }

    /// The status updates the store kept since `since`, oldest first.
    /// Read off the UI thread.
    pub fn stored_statuses(&self, since: i64, cx: &App) -> Task<Vec<StoredStatus>> {
        let path = self.store_path.clone();
        cx.background_spawn(async move {
            read(&path, |store| store.statuses_since(since))
                .into_iter()
                .filter_map(|message| {
                    Some(StoredStatus {
                        poster: message.sender?,
                        id: message.id,
                        sent_at: message.sent_at,
                        kind: message.kind,
                        text: message.text,
                        author: message.author,
                        media: message.media,
                        mine: message.from_me,
                    })
                })
                .collect()
        })
    }

    /// The missed calls the store kept in chats, newest first, as call
    /// history. Read off the UI thread.
    pub fn stored_missed_calls(&self, cx: &App) -> Task<Vec<CallRecord>> {
        let path = self.store_path.clone();
        cx.background_spawn(async move {
            read(&path, MessageStore::missed_calls)
                .into_iter()
                .map(|message| {
                    // In a group the caller is the sender; else the chat.
                    let (peer, group) = match message.sender {
                        Some(caller) => (caller, Some(message.chat)),
                        None => (message.chat, None),
                    };
                    CallRecord {
                        id: message.id,
                        peer,
                        group,
                        incoming: true,
                        video: message.kind == ContentKind::MissedVideoCall,
                        outcome: CallOutcome::Missed,
                        at: message.sent_at,
                        seconds: None,
                    }
                })
                .collect()
        })
    }
}

pub(super) fn read<T>(
    path: &Path,
    query: impl FnOnce(&MessageStore) -> rusqlite::Result<Vec<T>>,
) -> Vec<T> {
    MessageStore::open_reading(path)
        .and_then(|store| query(&store))
        .unwrap_or_else(|error| {
            tracing::warn!(%error, "could not read what the message store kept");
            Vec::new()
        })
}
