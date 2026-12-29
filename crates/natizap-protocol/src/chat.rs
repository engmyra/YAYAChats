use std::collections::HashMap;
use std::sync::Arc;

mod phone;

/// A chat's address: the WhatsApp JID of the person, group or broadcast list,
/// without a device suffix.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ChatId(Arc<str>);

impl ChatId {
    /// Normalizes a JID string: `5511999:3@s.whatsapp.net` and
    /// `5511999@s.whatsapp.net` address the same chat.
    #[must_use]
    pub fn new(jid: &str) -> Self {
        match jid.split_once('@') {
            Some((user, server)) => {
                let user = user.split_once(':').map_or(user, |(user, _device)| user);
                Self(format!("{user}@{server}").into())
            }
            None => Self(jid.into()),
        }
    }

    /// The JID as a string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether this is a group chat.
    #[must_use]
    pub fn is_group(&self) -> bool {
        self.0.ends_with("@g.us")
    }

    /// The phone number behind a person's JID, when the JID carries one,
    /// written the way its country writes it (`+55 11 98765-4321`);
    /// privacy-preserving LID addresses carry none.
    #[must_use]
    pub fn phone_number(&self) -> Option<String> {
        let user = self.0.strip_suffix("@s.whatsapp.net")?;
        Some(phone::format(user).unwrap_or_else(|| format!("+{user}")))
    }

    /// Whether this is an AI bot chat (Meta AI and kin), addressed
    /// by its `@bot` JID. A bot also goes by a phone-number
    /// address, but that number is only an alias: messages sent
    /// to it are not received by the bot, while the `@bot`
    /// address sends and receives. The bot address is therefore
    /// the chat's real name, the number its alias — the reverse
    /// of a person's LID and phone number.
    #[must_use]
    pub fn is_bot(&self) -> bool {
        self.0.ends_with("@bot")
    }

    /// Whether this is a conversation with people. Status updates and
    /// channels are not: they have their own screens.
    #[must_use]
    pub fn is_conversation(&self) -> bool {
        !(self.0.ends_with("@broadcast")
            || self.0.ends_with("@newsletter")
            || self.is_call_pseudo())
    }

    /// Whether this is a call's own pseudo-address
    /// (`<call-id>@call`), which WhatsApp puts in a call stanza's
    /// `from` for link/scheduled calls (fix412). It names the
    /// call, never a person: filing a missed call under it made
    /// an "Unknown contact" chat/tab/header and history recovery
    /// asked the phone for its messages. The caller is the
    /// stanza's call creator / caller number instead.
    #[must_use]
    pub fn is_call_pseudo(&self) -> bool {
        self.0.ends_with("@call")
    }

    /// Whether this is a broadcast list (`<created>@broadcast`),
    /// not the status broadcast. WhatsApp delivers a scheduled
    /// call invitation to its invitees through such a list, with
    /// the organiser as the participant (fix398).
    #[must_use]
    pub fn is_broadcast_list(&self) -> bool {
        self.0.ends_with("@broadcast") && self.0.as_ref() != "status@broadcast"
    }

    /// The conversation a message belongs to: a broadcast-list
    /// message from someone else belongs in that person's own
    /// chat, as the phone files it, never under the list's
    /// timestamp JID, which named nobody ("Unknown contact",
    /// a raw `@broadcast` calling pill, `+<timestamp>` on the
    /// calendar). The account's own broadcast echo stays under
    /// the list: its participant is the account itself.
    #[must_use]
    pub fn of_message(chat: &Self, sender: &Self, from_me: bool) -> Self {
        if chat.is_broadcast_list() && !from_me {
            sender.clone()
        } else {
            chat.clone()
        }
    }
}

/// What someone is called: the name saved in the phone's address book,
/// shown as is, the name WhatsApp verified for their business, shown
/// as is, and the one they chose for themselves, shown after a `~`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PersonName {
    /// Saved in the address book.
    pub saved: Option<String>,
    /// Chosen by the person.
    pub chosen: Option<String>,
    /// Verified by WhatsApp for a business account.
    pub business: Option<String>,
    /// Their Meta username, without the `@`, when WhatsApp
    /// publishes one: shown `@username` beside their number,
    /// so a non-contact is not a bare number or raw `@lid`.
    pub username: Option<String>,
}

impl PersonName {
    /// What the person going by any of `addresses` is called in `names`,
    /// merged field by field: the address book often saves someone under
    /// their phone number while the name they chose, or WhatsApp verified
    /// for their business, is known under their LID. A chosen name under
    /// one address must never hide a saved name under another.
    #[must_use]
    pub fn among<'a>(
        names: &HashMap<ChatId, Self>,
        addresses: impl IntoIterator<Item = &'a ChatId>,
    ) -> Self {
        let mut found = Self::default();
        for known in addresses.into_iter().filter_map(|id| names.get(id)) {
            found.saved = found.saved.or_else(|| known.saved.clone());
            found.chosen = found.chosen.or_else(|| known.chosen.clone());
            found.business = found.business.or_else(|| known.business.clone());
            found.username = found.username.or_else(|| known.username.clone());
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_chosen_under_one_address_does_not_hide_one_saved_under_another() {
        let (lid, phone) = (ChatId::new("5@lid"), ChatId::new("5511@s.whatsapp.net"));
        let name = |saved: Option<&str>, chosen: Option<&str>, business: Option<&str>| PersonName {
            saved: saved.map(Into::into),
            chosen: chosen.map(Into::into),
            business: business.map(Into::into),
            username: None,
        };
        let names = HashMap::from([
            (lid.clone(), name(None, Some("aninha"), Some("Ana Shop"))),
            (phone.clone(), name(Some("Ana Souza"), None, None)),
        ]);
        assert_eq!(
            PersonName::among(&names, [&lid, &phone]),
            name(Some("Ana Souza"), Some("aninha"), Some("Ana Shop"))
        );
    }

    #[test]
    fn device_suffix_does_not_split_a_chat() {
        assert_eq!(
            ChatId::new("5511999:3@s.whatsapp.net"),
            ChatId::new("5511999@s.whatsapp.net")
        );
    }

    #[test]
    fn writes_phone_numbers_the_way_their_country_does() {
        let phone = |jid: &str| ChatId::new(jid).phone_number();
        assert_eq!(
            phone("5511987654321@s.whatsapp.net").as_deref(),
            Some("+55 11 98765-4321")
        );
        assert_eq!(
            phone("554133221100@s.whatsapp.net").as_deref(),
            Some("+55 41 3322-1100")
        );
        assert_eq!(
            phone("14155552671@s.whatsapp.net").as_deref(),
            Some("+1 415-555-2671")
        );
        assert_eq!(
            phone("554199000198@s.whatsapp.net").as_deref(),
            Some("+55 41 9900-0198")
        );
        assert_eq!(phone("5511999@s.whatsapp.net").as_deref(), Some("+5511999"));
        assert_eq!(phone("211862499156117@lid"), None);
    }

    #[test]
    fn a_call_pseudo_address_is_no_conversation() {
        let call = ChatId::new("006FDA0123456789@call");
        assert!(call.is_call_pseudo());
        assert!(!call.is_conversation());
        assert!(!ChatId::new("201120488885@s.whatsapp.net").is_call_pseudo());
    }

    #[test]
    fn a_broadcast_invite_belongs_to_the_organisers_chat() {
        let list = ChatId::new("1798545162@broadcast");
        let organiser = ChatId::new("201120488885@s.whatsapp.net");
        assert!(list.is_broadcast_list());
        assert_eq!(ChatId::of_message(&list, &organiser, false), organiser);
        // The account's own broadcast echo stays under the list.
        assert_eq!(ChatId::of_message(&list, &organiser, true), list);
        // Status is not a broadcast list and is never remapped.
        let status = ChatId::new("status@broadcast");
        assert!(!status.is_broadcast_list());
        assert_eq!(ChatId::of_message(&status, &organiser, false), status);
        // Groups and direct chats pass through.
        let group = ChatId::new("120363@g.us");
        assert_eq!(ChatId::of_message(&group, &organiser, false), group);
        assert_eq!(ChatId::of_message(&organiser, &organiser, false), organiser);
    }
}
