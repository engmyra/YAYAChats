//! Reading what the store keeps for callers outside the conversation on
//! screen: a chat's history page by page, and the messages holding a text.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use gpui::{App, AppContext as _, Task};
use natizap_protocol::{ChatId, ContentKind};
use natizap_ui::theme::Theme;

use super::{MessageLog, OpenChat};
use crate::export::{Export, ExportOptions, Words};
use crate::message::Message;
use crate::store::MessageStore;
use crate::text_search::{Case, Kind};

/// A message as the store keeps it, for reading outside a conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageRecord {
    /// The chat address it was filed under.
    pub chat: ChatId,
    /// WhatsApp's id, or a local one while sending.
    pub id: String,
    /// This account sent it.
    pub from_me: bool,
    /// Who sent it, in groups.
    pub sender: Option<ChatId>,
    /// The sender's phone-number address, when the message carried it
    /// beside a privacy-preserving LID sender.
    pub sender_phone: Option<ChatId>,
    /// The name the sender chose, in groups.
    pub author: Option<String>,
    /// When, in Unix seconds.
    pub sent_at: i64,
    /// What it carries.
    pub kind: ContentKind,
    /// Its text or caption.
    pub text: Option<String>,
    /// Where its attachment was saved, once downloaded.
    pub file: Option<PathBuf>,
    /// Deleted for everyone.
    pub deleted: bool,
}

impl From<Message> for MessageRecord {
    fn from(message: Message) -> Self {
        Self {
            chat: message.chat,
            id: message.id,
            from_me: message.from_me,
            sender: message.sender,
            sender_phone: message.sender_phone,
            author: message.author,
            sent_at: message.sent_at,
            kind: message.kind,
            text: message.text,
            file: message.media_file,
            deleted: message.deleted,
        }
    }
}

/// `records` with each LID sender's phone-number address filled in
/// from `phones` where the message itself carried none: history rows
/// carry no pairing, so an old sender is paired from any message the
/// store holds that carried it, not only from the page being read.
fn paired(records: Vec<MessageRecord>, phones: &HashMap<ChatId, ChatId>) -> Vec<MessageRecord> {
    records
        .into_iter()
        .map(|mut record| {
            if record.sender_phone.is_none() {
                record.sender_phone = record
                    .sender
                    .as_ref()
                    .and_then(|sender| phones.get(sender).cloned());
            }
            record
        })
        .collect()
}

impl MessageLog {
    /// What `chat` is called, as far as the names kept here say:
    /// what the chat list calls it (a group's name), else a saved
    /// name, else a chosen one, else its number.
    pub(crate) fn name_of(&self, chat: &ChatId) -> String {
        if let Some(title) = self.titles.get(chat).filter(|title| !title.is_empty()) {
            return title.to_string();
        }
        self.names
            .get(chat)
            .and_then(|name| name.saved.clone().or_else(|| name.chosen.clone()))
            .or_else(|| chat.phone_number())
            .unwrap_or_else(|| chat.as_str().to_owned())
    }

    /// The newest `limit` messages filed under any of `chats`, sent before
    /// the Unix second `before` when given; oldest first. Read off the UI
    /// thread.
    pub fn history(
        &self,
        chats: Vec<ChatId>,
        before: Option<i64>,
        limit: usize,
        cx: &App,
    ) -> Task<Vec<MessageRecord>> {
        let path = self.store_path.clone();
        cx.background_spawn(async move {
            MessageStore::open_reading(&path)
                .and_then(|store| {
                    let phones: HashMap<_, _> = store
                        .sender_phones()
                        .unwrap_or_default()
                        .into_iter()
                        .collect();
                    store.history(&chats, before, limit).map(|messages| {
                        paired(
                            messages.into_iter().map(MessageRecord::from).collect(),
                            &phones,
                        )
                    })
                })
                .map_or_else(
                    |error| {
                        tracing::warn!(%error, "could not read a chat's history");
                        Vec::new()
                    },
                    |records| records,
                )
        })
    }

    /// Every message filed under any of `chats` sent at or after the
    /// Unix second `from` and before `until`, oldest first, at most the
    /// newest `limit` of them. Read off the UI thread.
    pub fn history_between(
        &self,
        chats: Vec<ChatId>,
        from: i64,
        until: i64,
        limit: usize,
        cx: &App,
    ) -> Task<Vec<MessageRecord>> {
        let path = self.store_path.clone();
        cx.background_spawn(async move {
            MessageStore::open_reading(&path)
                .and_then(|store| {
                    let phones: HashMap<_, _> = store
                        .sender_phones()
                        .unwrap_or_default()
                        .into_iter()
                        .collect();
                    store
                        .history_between(&chats, from, until, limit)
                        .map(|messages| {
                            paired(
                                messages.into_iter().map(MessageRecord::from).collect(),
                                &phones,
                            )
                        })
                })
                .map_or_else(
                    |error| {
                        tracing::warn!(%error, "could not read a chat's history");
                        Vec::new()
                    },
                    |records| records,
                )
        })
    }

    /// The messages holding `query`, whatever its case, newest first, at
    /// most `limit`: in `chats` when given, else in every chat.
    pub fn find(
        &self,
        chats: Option<Vec<ChatId>>,
        query: String,
        limit: usize,
        cx: &App,
    ) -> Task<Vec<MessageRecord>> {
        let searching = self.search(chats, query, Case::Insensitive, Kind::Any, limit, cx);
        let path = self.store_path.clone();
        cx.background_spawn(async move {
            let phones: HashMap<_, _> = MessageStore::open_reading(&path)
                .and_then(|store| store.sender_phones())
                .unwrap_or_default()
                .into_iter()
                .collect();
            paired(
                searching
                    .await
                    .into_iter()
                    .map(MessageRecord::from)
                    .collect(),
                &phones,
            )
        })
    }

    /// Writes `chat`'s messages into `into` as `options` chose, in
    /// `words` and `theme`; just the messages `only` names when
    /// given, and never one that opens only once among those.
    /// Returns what was written.
    pub(crate) fn export(
        &self,
        chat: &OpenChat,
        only: Option<HashSet<String>>,
        into: PathBuf,
        words: Words,
        theme: Theme,
        options: ExportOptions,
        phones: Vec<(ChatId, ChatId)>,
        cx: &App,
    ) -> Task<std::io::Result<PathBuf>> {
        let path = self.store_path.clone();
        let addresses = chat.addresses.clone();
        let mut export = Export {
            chat: chat.id.clone(),
            title: chat.title.to_string(),
            group: chat.id.is_group(),
            names: std::sync::Arc::clone(&self.names),
            phones: phones.into_iter().collect(),
            words,
            theme,
            options,
        };
        cx.background_spawn(async move {
            // SQLite reads its limit as a signed number.
            let every = usize::MAX >> 1;
            let mut messages = MessageStore::open_reading(&path)
                .and_then(|store| {
                    // Pairings the store holds anywhere, under the
                    // roster's: a sender of a history message, which
                    // carries no pairing, is named by their number
                    // wherever either is known.
                    for (lid, phone) in store.sender_phones().unwrap_or_default() {
                        export.phones.entry(lid).or_insert(phone);
                    }
                    store.history(&addresses, None, every)
                })
                .map_err(std::io::Error::other)?;
            if let Some(only) = &only {
                messages
                    .retain(|message| only.contains(&message.id) && message.view_once.is_none());
            }
            export.write(&messages, &into)
        })
    }
}
