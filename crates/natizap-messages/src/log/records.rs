//! Reading what the store keeps for callers outside the conversation on
//! screen: a chat's history page by page, and the messages holding a text.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{App, AppContext as _, AsyncApp, Entity, Task};
use natizap_chats::{lid_ask_now, lid_asks_due, lid_asks_record};
use natizap_protocol::{ChatId, ContentKind, PersonName, Protocol};
use natizap_ui::theme::Theme;

use super::{MessageLog, OpenChat};
use crate::authors::MentionNamer;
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
    /// A sticker's sound file on disk, where kept beside it.
    pub sound: Option<PathBuf>,
    /// Deleted for everyone.
    pub deleted: bool,
}

impl From<Message> for MessageRecord {
    fn from(message: Message) -> Self {
        let sound = sticker_sound_file(&message);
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
            sound,
            deleted: message.deleted,
        }
    }
}

/// A sticker message's sound file where it stands on disk:
/// `<id>-sound.*` beside the sticker (received, and sent since
/// fix332 materializes it), else `<stem>-sound.*` beside the
/// shelf file. `None` where the sticker carries no sound or
/// the file is not here.
fn sticker_sound_file(message: &Message) -> Option<PathBuf> {
    if message.kind != ContentKind::Sticker
        || message
            .media
            .as_ref()
            .is_none_or(|media| media.sound.is_none())
    {
        return None;
    }
    let file = message.media_file.as_ref()?;
    let dir = file.parent()?;
    let id: String = message
        .id
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    let stem = file.file_stem()?.to_string_lossy().into_owned();
    for base in [format!("{id}-sound"), format!("{stem}-sound")] {
        for extension in ["m4a", "ogg", "mp3", "opus", "aac"] {
            let candidate = dir.join(format!("{base}.{extension}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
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

/// LID senders in `senders` (sender, pairing the message carried)
/// that neither the message nor `phones` pairs with a number.
fn unresolved_lids<'a>(
    senders: impl Iterator<Item = (Option<&'a ChatId>, Option<&'a ChatId>)>,
    phones: &HashMap<ChatId, ChatId>,
) -> Vec<ChatId> {
    let mut lids: Vec<ChatId> = Vec::new();
    for (sender, carried) in senders {
        let Some(sender) = sender else { continue };
        if sender.as_str().ends_with("@lid")
            && carried.is_none()
            && !phones.contains_key(sender)
            && !lids.contains(sender)
        {
            lids.push(sender.clone());
        }
    }
    lids
}

/// Names the mentions in `records`' texts, from `names`, the
/// pairings in `phones` and the chosen names the records' own
/// senders carry: an agent read or search answers `@` and the
/// person's name with their number beside it, never the raw digits
/// WhatsApp wrote, where either is known.
fn mention_namer(
    records: &[MessageRecord],
    names: &Arc<HashMap<ChatId, PersonName>>,
    phones: &HashMap<ChatId, ChatId>,
) -> MentionNamer {
    let mut chosen: HashMap<ChatId, String> = HashMap::new();
    for record in records {
        if let Some(author) = &record.author {
            if let Some(sender) = &record.sender {
                chosen
                    .entry(sender.clone())
                    .or_insert_with(|| author.clone());
            }
            if let Some(phone) = &record.sender_phone {
                chosen
                    .entry(phone.clone())
                    .or_insert_with(|| author.clone());
            }
        }
    }
    MentionNamer::new(Arc::clone(names), phones.clone(), chosen)
}

/// `records` with each text's mentions named, as above.
fn named_mentions(
    records: Vec<MessageRecord>,
    names: &Arc<HashMap<ChatId, PersonName>>,
    phones: &HashMap<ChatId, ChatId>,
) -> Vec<MessageRecord> {
    let namer = mention_namer(&records, names, phones);
    records
        .into_iter()
        .map(|mut record| {
            if !record.deleted {
                record.text = record.text.as_deref().map(|text| namer.name_text(text));
            }
            record
        })
        .collect()
}

/// The LIDs `records` mention that `phones` does not pair, to ask
/// for beside the unpaired senders: a mentioned person who sent
/// nothing in the page is asked for nowhere else.
fn unresolved_mention_lids(
    records: &[MessageRecord],
    names: &Arc<HashMap<ChatId, PersonName>>,
    phones: &HashMap<ChatId, ChatId>,
) -> Vec<ChatId> {
    mention_namer(records, names, phones)
        .unresolved_lids(records.iter().map(|record| record.text.as_deref()))
}

/// Asks WhatsApp for the pairing behind each of `lids`, fifty at a
/// time as the chat list asks: first the mappings the library keeps
/// on disk, then the contacts service. A group sender who left the
/// group, or whose number the roster would not resolve, is asked
/// nowhere else — the chat list asks only for chats and saved
/// contacts — so without this an export or an agent read left them
/// a raw `@lid` even where WhatsApp would disclose the number.
/// Undisclosed stays undisclosed: no pair comes back. The
/// persisted cap in the chat cache at `chats_db` is shared with
/// the chat list, roster and bubble asks: a sender already asked
/// undisclosed the cap of times in total is not asked again on
/// every read or export, only after the retry horizon, and an
/// answered ask here counts toward that cap.
async fn ask_pairs(
    protocol: &Entity<Protocol>,
    chats_db: &Path,
    lids: &[ChatId],
    cx: &mut AsyncApp,
) -> (HashMap<ChatId, ChatId>, Vec<(ChatId, String)>) {
    let due_path = chats_db.to_path_buf();
    let wanted: Vec<ChatId> = lids.to_vec();
    let wanted_count = wanted.len();
    let lids = cx
        .background_executor()
        .spawn(async move { lid_asks_due(&due_path, &wanted, lid_ask_now()) })
        .await;
    let capped = wanted_count - lids.len();
    let mut phones = HashMap::new();
    let mut usernames = Vec::new();
    let mut answered: Vec<ChatId> = Vec::new();
    for batch in lids.chunks(50) {
        let asking = protocol.read_with(cx, |protocol, cx| protocol.lid_pairs(batch, cx));
        match asking.await {
            Ok(found) => {
                answered.extend(batch.iter().cloned());
                phones.extend(found.pairs);
                usernames.extend(found.usernames);
            }
            // Never swallowed: a refused ask and an undisclosed
            // pairing leave the same raw `@lid`, and only the log
            // tells them apart.
            Err(error) => {
                natizap_ui::log_note(&format!("lid pairing: sender ask refused: {error}"));
            }
        }
    }
    // Count the answered ask toward the persisted cap; a
    // refused batch counts nothing.
    let record_path = chats_db.to_path_buf();
    let disclosed: Vec<(ChatId, ChatId)> = phones
        .iter()
        .map(|(lid, phone)| (lid.clone(), phone.clone()))
        .collect();
    cx.background_executor()
        .spawn(async move {
            lid_asks_record(&record_path, &answered, &disclosed, lid_ask_now());
        })
        .await;
    if !lids.is_empty() || capped > 0 {
        natizap_ui::log_note(&format!(
            "lid pairing: senders asked {}, capped {capped}, disclosed {}",
            lids.len(),
            phones.len()
        ));
    }
    (phones, usernames)
}

/// `names` with the usernames a pairing ask learned merged in,
/// so a written-out sender reads `@username` beside their
/// number, not the number alone.
fn with_usernames(
    names: &Arc<HashMap<ChatId, PersonName>>,
    usernames: &[(ChatId, String)],
) -> Arc<HashMap<ChatId, PersonName>> {
    if usernames.is_empty() {
        return Arc::clone(names);
    }
    let mut merged = (**names).clone();
    for (address, username) in usernames {
        let entry = merged.entry(address.clone()).or_default();
        if entry.username.is_none() {
            entry.username = Some(username.clone());
        }
    }
    Arc::new(merged)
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
        let protocol = self.protocol.clone();
        let chats_db = self.store_path.with_file_name("chats.db");
        let reading = cx.background_spawn(async move {
            MessageStore::open_reading(&path)
                .and_then(|store| {
                    let phones: HashMap<_, _> = store
                        .sender_phones()
                        .unwrap_or_default()
                        .into_iter()
                        .collect();
                    store.history(&chats, before, limit).map(|messages| {
                        (
                            paired(
                                messages.into_iter().map(MessageRecord::from).collect(),
                                &phones,
                            ),
                            phones,
                        )
                    })
                })
                .map_or_else(
                    |error| {
                        tracing::warn!(%error, "could not read a chat's history");
                        (Vec::new(), HashMap::new())
                    },
                    |records| records,
                )
        });
        let names = Arc::clone(&self.names);
        cx.spawn(async move |cx| {
            let (records, mut phones) = reading.await;
            let mut lids = unresolved_lids(
                records
                    .iter()
                    .map(|record| (record.sender.as_ref(), record.sender_phone.as_ref())),
                &phones,
            );
            for lid in unresolved_mention_lids(&records, &names, &phones) {
                if !lids.contains(&lid) {
                    lids.push(lid);
                }
            }
            let (asked, usernames) = ask_pairs(&protocol, &chats_db, &lids, cx).await;
            let records = paired(records, &asked);
            phones.extend(asked);
            named_mentions(records, &with_usernames(&names, &usernames), &phones)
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
        let protocol = self.protocol.clone();
        let chats_db = self.store_path.with_file_name("chats.db");
        let reading = cx.background_spawn(async move {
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
                            (
                                paired(
                                    messages.into_iter().map(MessageRecord::from).collect(),
                                    &phones,
                                ),
                                phones,
                            )
                        })
                })
                .map_or_else(
                    |error| {
                        tracing::warn!(%error, "could not read a chat's history");
                        (Vec::new(), HashMap::new())
                    },
                    |records| records,
                )
        });
        let names = Arc::clone(&self.names);
        cx.spawn(async move |cx| {
            let (records, mut phones) = reading.await;
            let mut lids = unresolved_lids(
                records
                    .iter()
                    .map(|record| (record.sender.as_ref(), record.sender_phone.as_ref())),
                &phones,
            );
            for lid in unresolved_mention_lids(&records, &names, &phones) {
                if !lids.contains(&lid) {
                    lids.push(lid);
                }
            }
            let (asked, usernames) = ask_pairs(&protocol, &chats_db, &lids, cx).await;
            let records = paired(records, &asked);
            phones.extend(asked);
            named_mentions(records, &with_usernames(&names, &usernames), &phones)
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
        let protocol = self.protocol.clone();
        let chats_db = self.store_path.with_file_name("chats.db");
        let reading = cx.background_spawn(async move {
            let phones: HashMap<_, _> = MessageStore::open_reading(&path)
                .and_then(|store| store.sender_phones())
                .unwrap_or_default()
                .into_iter()
                .collect();
            (
                paired(
                    searching
                        .await
                        .into_iter()
                        .map(MessageRecord::from)
                        .collect(),
                    &phones,
                ),
                phones,
            )
        });
        let names = Arc::clone(&self.names);
        cx.spawn(async move |cx| {
            let (records, mut phones) = reading.await;
            let mut lids = unresolved_lids(
                records
                    .iter()
                    .map(|record| (record.sender.as_ref(), record.sender_phone.as_ref())),
                &phones,
            );
            for lid in unresolved_mention_lids(&records, &names, &phones) {
                if !lids.contains(&lid) {
                    lids.push(lid);
                }
            }
            let (asked, usernames) = ask_pairs(&protocol, &chats_db, &lids, cx).await;
            let records = paired(records, &asked);
            phones.extend(asked);
            named_mentions(records, &with_usernames(&names, &usernames), &phones)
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
            live: Some((path.clone(), addresses.clone())),
        };
        let protocol = self.protocol.clone();
        let chats_db = self.store_path.with_file_name("chats.db");
        let group = chat.id.is_group().then(|| chat.id.clone());
        let reading = cx.background_spawn(async move {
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
            Ok::<_, std::io::Error>((export, messages))
        });
        cx.spawn(async move |cx| {
            let (mut export, messages) = reading.await?;
            // The roster as WhatsApp reports it now, not only as
            // the pane last loaded it: an export pressed before
            // the group metadata landed, or after it changed,
            // named senders from an empty or stale roster.
            if let Some(group) = &group {
                let loading = protocol.read_with(cx, |protocol, cx| protocol.group_info(group, cx));
                if let Ok(info) = loading.await {
                    for (lid, phone) in info.phones {
                        export.phones.entry(lid).or_insert(phone);
                    }
                    // Roster usernames name undisclosed senders in
                    // the export too, before any pairing ask.
                    export.names = with_usernames(&export.names, &info.usernames);
                }
            }
            // Whoever is still unpaired — left the group, or the
            // roster would not resolve their number — is asked
            // for directly, as the chat list asks for a chat.
            let mut lids = unresolved_lids(
                messages
                    .iter()
                    .map(|message| (message.sender.as_ref(), message.sender_phone.as_ref())),
                &export.phones,
            );
            // A mentioned person who sent nothing here is asked
            // for the same way, so their mention is written with
            // their number beside their name too.
            let namer = MentionNamer::new(
                Arc::clone(&export.names),
                export.phones.clone(),
                HashMap::new(),
            );
            for lid in namer.unresolved_lids(messages.iter().map(|m| m.text.as_deref())) {
                if !lids.contains(&lid) {
                    lids.push(lid);
                }
            }
            let (asked, usernames) = ask_pairs(&protocol, &chats_db, &lids, cx).await;
            for (lid, phone) in asked {
                export.phones.entry(lid).or_insert(phone);
            }
            export.names = with_usernames(&export.names, &usernames);
            cx.background_executor()
                .spawn(async move { export.write(&messages, &into) })
                .await
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unresolved_lids_are_the_unpaired_lid_senders_once() {
        let lid = ChatId::new("270450215149696@lid");
        let phone = ChatId::new("260777000000@s.whatsapp.net");
        let paired_lid = ChatId::new("111@lid");
        let phones = HashMap::from([(paired_lid.clone(), phone.clone())]);
        let senders = [
            (Some(&lid), None),
            (Some(&lid), None),
            (Some(&paired_lid), None),
            (Some(&phone), None),
            (None, None),
        ];
        assert_eq!(unresolved_lids(senders.into_iter(), &phones), [lid]);
    }
}
