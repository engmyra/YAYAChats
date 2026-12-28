//! Who and what an agent names: the chats and people the app knows, found
//! by id, phone number or name, and written out the way agents read them.

use std::collections::HashMap;
use std::path::PathBuf;

use chrono::{Local, TimeZone as _};
use natizap_protocol::{ChatId, ContentKind, PersonName};
use serde_json::{Value, json};

/// A chat as the chat list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chat {
    /// The address to send to.
    pub id: ChatId,
    /// Every address its messages may be filed under, `id` included.
    pub addresses: Vec<ChatId>,
    /// What the chat list calls it.
    pub title: String,
    /// Messages received since it was last read.
    pub unread: u32,
    pub pinned: bool,
    pub muted: bool,
    pub archived: bool,
    /// Its latest message, as the chat list summarizes it.
    pub preview: Option<String>,
    /// When the latest message was sent, in Unix seconds.
    pub sent_at: Option<i64>,
}

/// A message as the store keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    /// The address it was filed under.
    pub chat: ChatId,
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
    pub kind: ContentKind,
    /// Its text or caption.
    pub text: Option<String>,
    /// Where its attachment was saved, once downloaded.
    pub file: Option<PathBuf>,
    /// Deleted for everyone.
    pub deleted: bool,
}

/// A chat to read or write to, found from what an agent named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Target {
    pub(crate) id: ChatId,
    pub(crate) addresses: Vec<ChatId>,
    pub(crate) title: String,
}

impl Target {
    fn of(chat: &Chat) -> Self {
        Self {
            id: chat.id.clone(),
            addresses: chat.addresses.clone(),
            title: chat.title.clone(),
        }
    }
}

/// Why what an agent named is not one chat.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum NotFound {
    #[error("no chat or contact matches \"{0}\"; list_chats or list_contacts shows who there is")]
    Nobody(String),
    #[error("\"{named}\" matches several chats, name one by its id: {}", .candidates.join("; "))]
    Several {
        named: String,
        candidates: Vec<String>,
    },
}

/// The fewest digits a phone number has, so a short name made of digits is
/// not taken for one.
const SHORTEST_NUMBER: usize = 7;
/// Candidates listed when a name is ambiguous.
const LISTED_CANDIDATES: usize = 10;

/// The chat `named`: an address, a phone number, or a chat's or person's
/// name, exact or a unique part of it, whatever its case.
pub(crate) fn find(
    named: &str,
    chats: &[Chat],
    people: &HashMap<ChatId, PersonName>,
) -> Result<Target, NotFound> {
    let named = named.trim();
    if let Some(id) = address(named) {
        let chat = chats
            .iter()
            .find(|chat| chat.id == id || chat.addresses.contains(&id));
        return Ok(chat.map_or_else(
            || Target {
                title: name_of(people, &id).unwrap_or_else(|| id.as_str().to_owned()),
                addresses: vec![id.clone()],
                id,
            },
            Target::of,
        ));
    }
    let wanted = named.to_lowercase();
    let candidates = candidates(chats, people);
    let exact: Vec<&Target> = candidates
        .iter()
        .filter(|candidate| candidate.title.to_lowercase() == wanted)
        .collect();
    let matching = if exact.is_empty() {
        candidates
            .iter()
            .filter(|candidate| candidate.title.to_lowercase().contains(&wanted))
            .collect()
    } else {
        exact
    };
    match matching.as_slice() {
        [] => Err(NotFound::Nobody(named.to_owned())),
        [one] => Ok((*one).clone()),
        several => Err(NotFound::Several {
            named: named.to_owned(),
            candidates: several
                .iter()
                .take(LISTED_CANDIDATES)
                .map(|candidate| format!("{} ({})", candidate.title, candidate.id.as_str()))
                .collect(),
        }),
    }
}

/// The address `named` spells out: a JID, or a phone number in any
/// writing.
fn address(named: &str) -> Option<ChatId> {
    if named.contains('@') {
        return Some(ChatId::new(named));
    }
    let digits: String = named.chars().filter(char::is_ascii_digit).collect();
    let only_number = named
        .chars()
        .all(|c| c.is_ascii_digit() || " +-().".contains(c));
    (only_number && digits.len() >= SHORTEST_NUMBER)
        .then(|| ChatId::new(&format!("{digits}@s.whatsapp.net")))
}

/// Every chat, and every person without one who can be written to by
/// phone number, under the name an agent would use.
fn candidates(chats: &[Chat], names: &HashMap<ChatId, PersonName>) -> Vec<Target> {
    let with_chat = |id: &ChatId| chats.iter().any(|chat| chat.addresses.contains(id));
    chats
        .iter()
        .map(Target::of)
        .chain(
            names
                .keys()
                // A privacy-preserving LID is no way to start a chat.
                .filter(|id| id.as_str().ends_with("@s.whatsapp.net") && !with_chat(id))
                .filter_map(|id| {
                    Some(Target {
                        title: name_of(names, id)?,
                        addresses: vec![id.clone()],
                        id: id.clone(),
                    })
                }),
        )
        .collect()
}

/// What the user calls a person: the name saved in the address book, else
/// the one they chose.
pub(crate) fn name_of(names: &HashMap<ChatId, PersonName>, id: &ChatId) -> Option<String> {
    let name = names.get(id)?;
    name.saved
        .clone()
        .or_else(|| name.business.clone())
        .or_else(|| name.chosen.clone())
}

/// A chat, for `list_chats`.
pub(crate) fn chat_entry(chat: &Chat) -> Value {
    json!({
        "chat": chat.id.as_str(),
        "title": chat.title,
        "group": chat.id.is_group(),
        "phone": chat.id.phone_number(),
        "unread": chat.unread,
        "pinned": chat.pinned,
        "muted": chat.muted,
        "archived": chat.archived,
        "last_message": chat.preview,
        "last_at": chat.sent_at.map(time),
    })
}

/// A person, for `list_contacts`.
pub(crate) fn contact_entry(id: &ChatId, name: &PersonName) -> Value {
    json!({
        "chat": id.as_str(),
        "name": name.saved,
        "chosen_name": name.chosen,
        "business_name": name.business,
        "phone": id.phone_number(),
    })
}

/// Everything known about who wrote the messages read together: each
/// sender's phone-number address and chosen name, from whichever of
/// their messages carries them. A sender filed under a
/// privacy-preserving LID is paired with their number this way, as an
/// export pairs them, so no raw `@lid` shows where a pairing is known.
pub(crate) struct Senders {
    phones: HashMap<ChatId, ChatId>,
    chosen: HashMap<ChatId, String>,
}

impl Senders {
    pub(crate) fn of(messages: &[Message]) -> Self {
        Self {
            phones: messages
                .iter()
                .filter_map(|message| {
                    Some((message.sender.clone()?, message.sender_phone.clone()?))
                })
                .collect(),
            chosen: messages
                .iter()
                .filter_map(|message| Some((message.sender.clone()?, message.author.clone()?)))
                .collect(),
        }
    }

    /// What `sender` is called with their number beside it: the saved
    /// name or `~ chosen` and the number when both are known, else
    /// whichever one is, and the raw address only for a LID nobody
    /// here can pair or name.
    fn name_and_number(
        &self,
        message: &Message,
        sender: &ChatId,
        names: &HashMap<ChatId, PersonName>,
    ) -> String {
        let phone_address = message
            .sender_phone
            .clone()
            .or_else(|| self.phones.get(sender).cloned())
            .unwrap_or_else(|| sender.clone());
        let known = names.get(sender).or_else(|| names.get(&phone_address));
        let saved = known.and_then(|known| known.saved.as_deref());
        let business = known.and_then(|known| known.business.as_deref());
        let chosen = message
            .author
            .as_deref()
            .or_else(|| self.chosen.get(sender).map(String::as_str))
            .or_else(|| self.chosen.get(&phone_address).map(String::as_str))
            .or_else(|| known.and_then(|known| known.chosen.as_deref()));
        let phone = phone_address.phone_number();
        let name = match (saved, business, chosen) {
            (Some(saved), _, _) => saved.to_owned(),
            (None, Some(business), _) => business.to_owned(),
            (None, None, Some(chosen)) => format!("~ {chosen}"),
            (None, None, None) => {
                return phone.unwrap_or_else(|| sender.as_str().to_owned());
            }
        };
        match phone {
            Some(phone) => format!("{name}  {phone}"),
            None => name,
        }
    }
}

/// A message in `chat_title`'s chat, for `read_messages` and
/// `search_messages`.
pub(crate) fn message_entry(
    message: &Message,
    chat_title: &str,
    names: &HashMap<ChatId, PersonName>,
    senders: &Senders,
) -> Value {
    let from = if message.from_me {
        "me".to_owned()
    } else {
        match &message.sender {
            Some(sender) => senders.name_and_number(message, sender, names),
            None => chat_title.to_owned(),
        }
    };
    let mut entry = json!({
        "id": message.id,
        "sent_at": message.sent_at,
        "time": time(message.sent_at),
        "from": from,
        "text": message.text,
    });
    if message.kind != ContentKind::Text {
        entry["kind"] = json!(message.kind.label());
    }
    if let Some(file) = &message.file {
        entry["file"] = json!(file);
    }
    if message.deleted {
        entry["deleted"] = json!(true);
    }
    entry
}

/// A Unix second in the user's time zone, as people read it.
fn time(unix: i64) -> String {
    Local.timestamp_opt(unix, 0).single().map_or_else(
        || unix.to_string(),
        |time| time.format("%Y-%m-%d %H:%M").to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(id: &str, title: &str) -> Chat {
        Chat {
            id: ChatId::new(id),
            addresses: vec![ChatId::new(id)],
            title: title.to_owned(),
            unread: 0,
            pinned: false,
            muted: false,
            archived: false,
            preview: None,
            sent_at: None,
        }
    }

    fn saved(name: &str) -> PersonName {
        PersonName {
            saved: Some(name.to_owned()),
            chosen: None,
            business: None,
            username: None,
        }
    }

    #[test]
    fn finds_a_chat_by_address_number_or_name() -> Result<(), NotFound> {
        let mut ana = chat("5511987654321@s.whatsapp.net", "Ana Souza");
        ana.addresses.push(ChatId::new("123@lid"));
        let chats = [ana, chat("1203@g.us", "Family")];
        let names = HashMap::new();

        let by_lid = find("123@lid", &chats, &names)?;
        assert_eq!(by_lid.id.as_str(), "5511987654321@s.whatsapp.net");
        let by_number = find("+55 (11) 98765-4321", &chats, &names)?;
        assert_eq!(by_number.title, "Ana Souza");
        assert_eq!(find("family", &chats, &names)?.id.as_str(), "1203@g.us");
        assert_eq!(find("souza", &chats, &names)?.title, "Ana Souza");
        Ok(())
    }

    #[test]
    fn an_exact_name_wins_over_names_holding_it() -> Result<(), NotFound> {
        let chats = [chat("1@g.us", "Work"), chat("2@g.us", "Work trip")];
        assert_eq!(find("work", &chats, &HashMap::new())?.id.as_str(), "1@g.us");
        assert!(matches!(
            find("wor", &chats, &HashMap::new()),
            Err(NotFound::Several { .. })
        ));
        Ok(())
    }

    #[test]
    fn reaches_a_saved_contact_without_a_chat_by_name() -> Result<(), NotFound> {
        let names = HashMap::from([
            (ChatId::new("5521912345678@s.whatsapp.net"), saved("Bruno")),
            (ChatId::new("999@lid"), saved("Bruno")),
        ]);
        let found = find("bruno", &[], &names)?;
        assert_eq!(found.id.as_str(), "5521912345678@s.whatsapp.net");
        assert_eq!(
            find("Carla", &[], &names),
            Err(NotFound::Nobody("Carla".into()))
        );
        Ok(())
    }

    #[test]
    fn names_a_group_messages_sender_and_marks_what_is_not_text() {
        let sender = ChatId::new("5521912345678@s.whatsapp.net");
        let names = HashMap::from([(sender.clone(), saved("Bruno"))]);
        let message = Message {
            chat: ChatId::new("1@g.us"),
            id: "A1".into(),
            from_me: false,
            sender: Some(sender),
            sender_phone: None,
            author: Some("bruno_chosen".into()),
            sent_at: 0,
            kind: ContentKind::Photo,
            text: Some("look".into()),
            file: None,
            deleted: false,
        };
        let entry = message_entry(&message, "Family", &names, &Senders::of(&[message.clone()]));
        assert_eq!(entry["from"], "Bruno  +55 21 91234-5678");
        assert_eq!(entry["kind"], "Photo");
        assert!(entry.get("deleted").is_none());
    }

    #[test]
    fn a_lid_sender_is_named_by_the_pairing_another_message_carries() {
        let lid = ChatId::new("78375167217883@lid");
        let phone = ChatId::new("260978754792@s.whatsapp.net");
        let names = HashMap::from([(
            phone.clone(),
            PersonName {
                saved: None,
                chosen: Some("Fleet".into()),
                business: None,
                username: None,
            },
        )]);
        let bare = Message {
            chat: ChatId::new("1@g.us"),
            id: "A1".into(),
            from_me: false,
            sender: Some(lid.clone()),
            sender_phone: None,
            author: None,
            sent_at: 0,
            kind: ContentKind::Text,
            text: Some("voucher".into()),
            file: None,
            deleted: false,
        };
        let paired = Message {
            sender_phone: Some(phone),
            ..bare.clone()
        };
        let senders = Senders::of(&[bare.clone(), paired]);
        let entry = message_entry(&bare, "Fuel", &names, &senders);
        assert_eq!(entry["from"], "~ Fleet  +260 978 754 792");
        // Nobody paired or named: the raw address is all there is.
        let alone = message_entry(&bare, "Fuel", &HashMap::new(), &Senders::of(&[]));
        assert_eq!(alone["from"], "78375167217883@lid");
    }
}
