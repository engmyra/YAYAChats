//! Reading what the message store kept, off the UI thread: status updates
//! and missed calls received before other features kept their own, drafts,
//! and who got and read a message.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use gpui::{App, AppContext as _, SharedString, Task};
use natizap_protocol::{CallOutcome, CallRecord, ChatId, ContentKind, Media, PersonName, Sticker};
use natizap_ui::Tr as _;

use super::Pane;
use super::{Aside, Input, MessageLog};
use crate::store::MessageStore;

/// What one person's phone said about a message this account sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Seen {
    pub(crate) name: SharedString,
    /// Their number beside the name, when the name is not the number.
    pub(crate) phone: Option<SharedString>,
    /// When it reached their phone, in Unix seconds.
    pub(crate) delivered_at: Option<i64>,
    /// When they read or played it.
    pub(crate) read_at: Option<i64>,
}

/// Someone who reacted to a message, and with what.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reactor {
    /// What they are called: the chat's own name in a one-to-one chat, else
    /// the address book's, else their number.
    pub(crate) name: SharedString,
    /// Their number beside the name, when the name is not the number.
    pub(crate) phone: Option<SharedString>,
    /// Their address in the chat, for their picture; `None` for this account.
    pub(crate) address: Option<ChatId>,
    /// What they reacted with.
    pub(crate) emoji: SharedString,
    /// This account reacted.
    pub(crate) mine: bool,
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

    /// Every address a participant of the open chat may be named by,
    /// paired with their phone-number address where one is known: the
    /// other side's addresses in a one-to-one chat, and in a group the
    /// members and the group's phone list.
    fn aliases(&self, pane: Pane) -> Vec<(ChatId, ChatId)> {
        let mut aliases: Vec<(ChatId, ChatId)> = Vec::new();
        if let Some(open) = self.open_chat(pane).filter(|open| !open.id.is_group()) {
            let canonical = open
                .addresses
                .iter()
                .find(|address| address.phone_number().is_some())
                .unwrap_or(&open.id)
                .clone();
            aliases.extend(
                open.addresses
                    .iter()
                    .map(|address| (address.clone(), canonical.clone())),
            );
        }
        if let Some(group) = self.group(pane) {
            for (other, phone) in &group.phones {
                aliases.push((other.clone(), phone.clone()));
                aliases.push((phone.clone(), phone.clone()));
            }
            for member in &group.members {
                if let Some(phone) = &member.phone {
                    aliases.push((member.address.clone(), phone.clone()));
                    aliases.push((phone.clone(), phone.clone()));
                }
            }
        }
        aliases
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
            .filter(|open| !open.id.is_group())
            .map(|open| (open.addresses.clone(), open.title.to_string()));
        // A receipt may name a group member by their LID while their
        // saved/chosen name and number are known under their phone
        // address: pair the two through the group's roster, as reactions
        // already do, or a known member shows as "Someone".
        let aliases = self.aliases(pane);
        cx.background_spawn(async move {
            let mut seen: Vec<(String, Seen)> = Vec::new();
            for receipt in read(&path, |store| store.receipts(&id)) {
                let canonical = aliases
                    .iter()
                    .find(|(alias, _)| alias == &receipt.reader)
                    .map_or_else(
                        || receipt.reader.clone(),
                        |(_, canonical)| canonical.clone(),
                    );
                let (name, phone) =
                    shown_participant(&receipt.reader, &canonical, chat.as_ref(), &names, &someone);
                // One row per person: a receipt under their LID and one
                // under their number are the same member, earliest times.
                match seen.iter_mut().find(|(key, _)| key == canonical.as_str()) {
                    Some((_, kept)) => {
                        kept.delivered_at = earliest(kept.delivered_at, receipt.delivered_at);
                        kept.read_at = earliest(kept.read_at, receipt.read_at);
                    }
                    None => seen.push((
                        canonical.as_str().to_owned(),
                        Seen {
                            name: name.into(),
                            phone: phone.map(Into::into),
                            delivered_at: receipt.delivered_at,
                            read_at: receipt.read_at,
                        },
                    )),
                }
            }
            seen.into_iter().map(|(_, seen)| seen).collect()
        })
    }

    /// Who reacted to message `id`, and with what, each named as the address
    /// book or they call themselves. Read off the UI thread.
    pub(crate) fn message_reactions(&self, pane: Pane, id: &str, cx: &App) -> Task<Vec<Reactor>> {
        let (path, id, names) = (
            self.store_path.clone(),
            id.to_owned(),
            Arc::clone(&self.names),
        );
        let someone = cx.tr("Someone");
        let you = cx.tr("You");
        // The other side of a one-to-one chat goes by the chat's own name.
        let chat = self
            .open_chat(pane)
            .filter(|open| !open.id.is_group())
            .map(|open| (open.addresses.clone(), open.title.to_string()));
        // A person may react under a LID and under their phone number, and
        // the store keeps both rows: pair every known alias with the phone
        // address (or the chat's first address) before reading, so one
        // person is one row however they reacted. In a group the pairs come
        // from the members and the group's phone list.
        let aliases = self.aliases(pane);
        cx.background_spawn(async move {
            let mut seen: Vec<(String, Reactor)> = Vec::new();
            // Rows come oldest first, so a later row for the same person is
            // their newer reaction and replaces the earlier one below.
            for (reactor, emoji) in read(&path, |store| store.reactions_to(&id)) {
                let canonical = reactor.as_ref().map(|reactor| {
                    aliases
                        .iter()
                        .find(|(alias, _)| alias == reactor)
                        .map_or_else(|| reactor.clone(), |(_, canonical)| canonical.clone())
                });
                let (name, phone) = match (&canonical, &reactor) {
                    (Some(canonical), Some(reactor)) => {
                        shown_participant(reactor, canonical, chat.as_ref(), &names, &someone)
                    }
                    _ => (you.to_owned(), None),
                };
                let key = canonical.as_ref().map_or_else(
                    || "you".to_owned(),
                    |canonical| canonical.as_str().to_owned(),
                );
                let reaction = Reactor {
                    name: name.into(),
                    phone: phone.map(Into::into),
                    mine: reactor.is_none(),
                    address: canonical,
                    emoji: emoji.into(),
                };
                // One row per person, whatever emoji each address used: the
                // later row wins, so a changed reaction shows its new emoji.
                match seen.iter_mut().find(|(seen_key, _)| seen_key == &key) {
                    Some((_, seen)) => *seen = reaction,
                    None => seen.push((key, reaction)),
                }
            }
            seen.into_iter().map(|(_, reactor)| reactor).collect()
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

    /// Every sticker the store kept whose file stands on disk, newest
    /// first, with that file: favorites take the file and learn any
    /// sound from them. Read off the UI thread.
    pub fn stored_sticker_files(
        &self,
        cx: &App,
    ) -> Task<Vec<(Sticker, std::path::PathBuf)>> {
        let path = self.store_path.clone();
        cx.background_spawn(async move {
            read(&path, MessageStore::sticker_files)
                .into_iter()
                .filter_map(|message| Some((Sticker::of(message.media?), message.media_file?)))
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
                // Missed calls an earlier run filed under a
                // `@call` pseudo-chat (fix412) do not re-enter
                // the history as an Unknown contact.
                .filter(|message| {
                    message.chat.is_conversation()
                        && !message
                            .sender
                            .as_ref()
                            .is_some_and(|sender| !sender.is_conversation())
                })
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
                        scheduled: None,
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

/// The earlier of two receipt times, either of which may be missing.
fn earliest(kept: Option<i64>, other: Option<i64>) -> Option<i64> {
    match (kept, other) {
        (Some(kept), Some(other)) => Some(kept.min(other)),
        (kept, other) => kept.or(other),
    }
}

/// How a participant of the open chat is named in a message's info:
/// the saved name, else the one they chose after a `~`, each with their
/// number beside it, else the number alone. `reader` is the address the
/// receipt or reaction named, `canonical` their phone-number address
/// where the roster pairs one; the name may be kept under either, so
/// both are asked. Only a person nobody here can name or number — an
/// unpaired LID with no name kept — is `someone`.
fn shown_participant(
    reader: &ChatId,
    canonical: &ChatId,
    chat: Option<&(Vec<ChatId>, String)>,
    names: &HashMap<ChatId, PersonName>,
    someone: &str,
) -> (String, Option<String>) {
    let phone = canonical.phone_number().or_else(|| reader.phone_number());
    if let Some((addresses, title)) = chat
        && (addresses.contains(reader) || addresses.contains(canonical))
    {
        // The chat's own name for its other side; their number beside
        // it unless the title already is that number.
        let beside = phone.filter(|phone| phone != title && !title.starts_with('+'));
        return (title.clone(), beside);
    }
    let saved = [reader, canonical]
        .into_iter()
        .find_map(|address| names.get(address).and_then(|name| name.saved.clone()));
    if let Some(saved) = saved {
        return (saved, phone);
    }
    let business = [reader, canonical]
        .into_iter()
        .find_map(|address| names.get(address).and_then(|name| name.business.clone()));
    if let Some(business) = business {
        return (business, phone);
    }
    let chosen = [reader, canonical]
        .into_iter()
        .find_map(|address| names.get(address).and_then(|name| name.chosen.clone()));
    if let Some(chosen) = chosen {
        return (format!("~ {chosen}"), phone);
    }
    match phone {
        Some(phone) => (phone, None),
        None => (someone.to_owned(), None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(entries: &[(&str, Option<&str>, Option<&str>)]) -> HashMap<ChatId, PersonName> {
        entries
            .iter()
            .map(|(address, saved, chosen)| {
                (
                    ChatId::new(address),
                    PersonName {
                        saved: saved.map(str::to_owned),
                        chosen: chosen.map(str::to_owned),
                        business: None,
                        username: None,
                    },
                )
            })
            .collect()
    }

    #[test]
    fn a_lid_reader_is_named_by_their_phone_address() {
        let lid = ChatId::new("211862499156117@lid");
        let phone = ChatId::new("260964124007@s.whatsapp.net");
        // Saved under the phone address: name and number both.
        let kept = names(&[("260964124007@s.whatsapp.net", Some("John Kabaghe"), None)]);
        assert_eq!(
            shown_participant(&lid, &phone, None, &kept, "Someone"),
            (
                "John Kabaghe".to_owned(),
                Some("+260 964 124 007".to_owned())
            )
        );
        // Only chosen: "~ name" and number both.
        let kept = names(&[("260964124007@s.whatsapp.net", None, Some("John Kabaghe"))]);
        assert_eq!(
            shown_participant(&lid, &phone, None, &kept, "Someone"),
            (
                "~ John Kabaghe".to_owned(),
                Some("+260 964 124 007".to_owned())
            )
        );
        // No name kept, but the roster pairs the number: number alone.
        assert_eq!(
            shown_participant(&lid, &phone, None, &HashMap::new(), "Someone"),
            ("+260 964 124 007".to_owned(), None)
        );
        // Truly unknown: an unpaired LID nobody named.
        assert_eq!(
            shown_participant(&lid, &lid, None, &HashMap::new(), "Someone"),
            ("Someone".to_owned(), None)
        );
    }
}
