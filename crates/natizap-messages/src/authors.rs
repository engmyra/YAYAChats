//! Who wrote each group message: their name, number, color and role.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::SharedString;
use natizap_protocol::{ChatId, PersonName};
use natizap_ui::name_tint;
use natizap_ui::theme::Theme;

use crate::message::Message;

/// Who wrote a group message, as its bubble names them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Author {
    /// Their address, for their picture.
    pub(crate) id: ChatId,
    /// Where their profile is asked for: their phone-number address when
    /// known, as a LID tells less.
    pub(crate) profile: ChatId,
    /// The name they chose, marked with `~` as the phone does for people not
    /// in the address book, or else their number.
    pub(crate) name: SharedString,
    /// Their number beside a chosen name, when known.
    pub(crate) phone: Option<SharedString>,
    pub(crate) color: Tint,
    /// Their role under their name, e.g. "Community admin", in English
    /// to translate where drawn.
    pub(crate) role: Option<&'static str>,
}

/// The colour a name is drawn in, chosen while the theme is not at hand
/// and read from it when drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tint {
    /// The accent, for this account.
    Accent,
    /// Secondary text, for someone unknown.
    Muted,
    /// One of the theme's name tints, by place.
    Name(usize),
}

impl Tint {
    /// The colour `self` is in `theme`.
    pub(crate) fn of(self, theme: Theme) -> u32 {
        match self {
            Self::Accent => theme.accent,
            Self::Muted => theme.muted,
            Self::Name(place) => theme.name_tints[place % theme.name_tints.len()],
        }
    }

    /// The tint of the person at `seed`.
    pub(crate) fn person(seed: &str) -> Self {
        Self::Name(name_tint(seed))
    }
}

/// What the group says about its members, beyond each message.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Members {
    /// When the chat is a community's announcements group, its admins.
    pub(crate) community_admins: Vec<ChatId>,
    /// Each member's phone-number address by their other address.
    pub(crate) phones: HashMap<ChatId, ChatId>,
    /// What people are called, by address, for messages that came without
    /// a name and for names saved in the address book.
    pub(crate) names: Arc<HashMap<ChatId, PersonName>>,
}

/// Everything known about who wrote the messages laid out together.
pub(crate) struct Senders<'a> {
    members: &'a Members,
    /// The name each sender chose, from whichever of their messages carries
    /// one: older messages may have come without it.
    names: HashMap<&'a ChatId, &'a str>,
    /// Each sender's phone-number address by their other address, from
    /// whichever of their messages carries it: an export is written
    /// without the group's roster, so this is the pairing it has.
    phones: HashMap<ChatId, ChatId>,
}

impl<'a> Senders<'a> {
    pub(crate) fn of(messages: &'a [Message], members: &'a Members) -> Self {
        let names = messages
            .iter()
            .filter_map(|message| Some((message.sender.as_ref()?, message.author.as_deref()?)))
            .collect();
        let phones = messages
            .iter()
            .filter_map(|message| Some((message.sender.clone()?, message.sender_phone.clone()?)))
            .collect();
        Self {
            members,
            names,
            phones,
        }
    }

    /// `person`'s phone-number address when known, else `person`.
    fn phone_address(&self, person: &ChatId) -> ChatId {
        self.members
            .phones
            .get(person)
            .or_else(|| self.phones.get(person))
            .cloned()
            .unwrap_or_else(|| person.clone())
    }

    /// What is known of `person`'s name, under either address, and the
    /// name they chose on a message here under either address.
    fn naming(
        &self,
        person: &ChatId,
    ) -> (
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        ChatId,
    ) {
        let phone_address = self.phone_address(person);
        // Merged field by field across both addresses, so the result
        // is owned: no part of it may borrow from the local merge.
        let known = PersonName::among(&self.members.names, [person, &phone_address]);
        let chosen = self
            .names
            .get(person)
            .copied()
            .or_else(|| self.names.get(&phone_address).copied())
            .map(str::to_owned)
            .or(known.chosen);
        (known.saved, chosen, known.business, known.username, phone_address)
    }
}

impl Senders<'_> {
    /// What `person` is called, as their messages would name them.
    pub(crate) fn name_of(&self, person: &ChatId) -> SharedString {
        let (saved, chosen, business, username, phone_address) = self.naming(person);
        shown_name(
            saved.as_deref(),
            chosen.as_deref(),
            business.as_deref(),
            username.as_deref(),
            phone_address.phone_number(),
            person,
        )
        .0
        .into()
    }

    /// What `person` is called with their number beside it, for an
    /// export: the saved name or `~ chosen` and the number when both
    /// are known, else whichever one is, and the raw address only for
    /// a LID nobody here can pair or name.
    pub(crate) fn name_and_number(&self, person: &ChatId) -> String {
        let (saved, chosen, business, username, phone_address) = self.naming(person);
        let phone = phone_address.phone_number();
        let (name, beside) = shown_name(
            saved.as_deref(),
            chosen.as_deref(),
            business.as_deref(),
            username.as_deref(),
            phone.clone(),
            person,
        );
        // The username rides beside the name with the number:
        // written out, a non-contact is `~ chosen  @username
        // +number`, never the number alone.
        let phone = beside.or(phone);
        match phone {
            Some(phone) if name != phone => format!("{name}  {phone}"),
            _ => name,
        }
    }
}

/// Someone a message mentions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Mentioned {
    /// Where their profile is asked for: their phone-number address when
    /// known, as for authors.
    pub(crate) profile: ChatId,
    /// The address book's name, else the one they chose, else their
    /// number; `None` for a LID nobody here knows.
    pub(crate) name: Option<String>,
}

impl Senders<'_> {
    /// Who a mention's `digits` name.
    pub(crate) fn mentioned(&self, digits: &str) -> Mentioned {
        let lid = ChatId::new(&format!("{digits}@lid"));
        let numbered = ChatId::new(&format!("{digits}@s.whatsapp.net"));
        // The mention may carry either address's digits while the
        // pairing is known only the other way round (fix422): a
        // sender filed under their LID, mentioned by their number,
        // or named under their number, mentioned by their LID.
        // Sweep both pairings backwards too, as the export namer
        // already does, or the bubble keeps the raw code.
        let reverse: Vec<ChatId> = self
            .members
            .phones
            .iter()
            .chain(self.phones.iter())
            .filter(|(_, phone)| **phone == numbered || **phone == lid)
            .map(|(other, _)| other.clone())
            .collect();
        let named = [lid.clone(), numbered]
            .into_iter()
            .chain(reverse)
            .find_map(|person| {
                let phone = self.phone_address(&person);
                let known = PersonName::among(&self.members.names, [&person, &phone]);
                let name = known
                    .saved
                    .or(known.business)
                    .or_else(|| {
                        self.names
                            .get(&person)
                            .or_else(|| self.names.get(&phone))
                            .map(|&chosen| chosen.to_owned())
                    })
                    .or(known.chosen)
                    .or(known.username)
                    // Only a number its country's plan knows comes back
                    // spaced out: unknown digits may be a LID, and stay
                    // digits.
                    .or_else(|| phone.phone_number().filter(|shown| shown.contains(' ')))?;
                Some((phone.clone(), name))
            });
        match named {
            Some((profile, name)) => Mentioned {
                profile,
                name: Some(name),
            },
            None => Mentioned {
                profile: lid,
                name: None,
            },
        }
    }
}

/// As on the phone: the address book's name, else the one the person
/// chose, marked with `~` and shown with their `phone`, else the number.
fn shown_name(
    saved: Option<&str>,
    chosen: Option<&str>,
    business: Option<&str>,
    username: Option<&str>,
    phone: Option<String>,
    id: &ChatId,
) -> (String, Option<String>) {
    // Beside a name that is not the username itself, the
    // username stands with the number: a non-contact sender
    // reads `~ chosen` over `@username · +number`, not the
    // number alone. With no other name, the username is the
    // name and the number stands beside it.
    let beside = match (username, &phone) {
        (Some(username), Some(phone)) => Some(format!("@{username} · {phone}")),
        (Some(username), None) => Some(format!("@{username}")),
        (None, phone) => phone.clone(),
    };
    match (saved, business, chosen, username) {
        (Some(saved), _, _, _) => (saved.to_owned(), None),
        (None, Some(business), _, _) => (business.to_owned(), beside),
        (None, None, Some(chosen), _) => (format!("~ {chosen}"), beside),
        (None, None, None, Some(username)) => (format!("@{username}"), phone),
        (None, None, None, None) => (phone.unwrap_or_else(|| id.as_str().to_owned()), None),
    }
}

impl Author {
    /// The author of `message`, sent by `sender` in a group.
    pub(crate) fn of(message: &Message, sender: &ChatId, senders: &Senders<'_>) -> Self {
        let paired = senders.phone_address(sender);
        let phone_address = message.sender_phone.as_ref().unwrap_or(&paired);
        let phone = phone_address.phone_number();
        let known = PersonName::among(&senders.members.names, [sender, phone_address]);
        // As on the phone: the address book's name, else the one the
        // person chose, marked with `~` and shown with their number.
        let saved = known.saved.as_deref();
        let business = known.business.as_deref();
        let chosen = message
            .author
            .as_deref()
            .or_else(|| senders.names.get(sender).copied())
            .or_else(|| senders.names.get(phone_address).copied())
            .or(known.chosen.as_deref());
        let (name, phone) = shown_name(
            saved,
            chosen,
            business,
            known.username.as_deref(),
            phone,
            sender,
        );
        Self {
            id: sender.clone(),
            profile: phone_address.clone(),
            name: name.into(),
            phone: phone.map(Into::into),
            color: Tint::person(sender.as_str()),
            role: senders
                .members
                .community_admins
                .iter()
                .any(|admin| admin == sender || admin == phone_address)
                .then_some("Community admin"),
        }
    }
}

/// Names the people a text mentions, for writing a message out where
/// its bubble is not there to name them: an export, an agent read or
/// search. WhatsApp writes `@` and the person's number, or their
/// LID's digits; written out, the mention reads `@` and their name
/// with their number beside it, as a sender is named — saved name,
/// else verified business name, else `~ chosen`, else the number
/// alone — and keeps its digits only when nobody can pair or name
/// them, never inventing a phone number out of a LID's digits.
pub(crate) struct MentionNamer {
    names: Arc<HashMap<ChatId, PersonName>>,
    /// Each person's phone-number address by their other address.
    phones: HashMap<ChatId, ChatId>,
    /// The name each sender chose, by either of their addresses.
    chosen: HashMap<ChatId, String>,
}

impl MentionNamer {
    pub(crate) fn new(
        names: Arc<HashMap<ChatId, PersonName>>,
        phones: HashMap<ChatId, ChatId>,
        chosen: HashMap<ChatId, String>,
    ) -> Self {
        Self {
            names,
            phones,
            chosen,
        }
    }

    /// `text` with each mention named, as above.
    pub(crate) fn name_text(&self, text: &str) -> String {
        if !text.contains('@') {
            return text.to_owned();
        }
        let mut marked = natizap_protocol::Marked::parse(text);
        marked.name_mentions(|digits| self.mentioned(digits));
        marked.text
    }

    /// The LID addresses `texts` mention that no pairing here pairs
    /// with a number, once each: asked for directly before the
    /// writing, as an unpaired sender is, so a mentioned person who
    /// sent nothing in the page still gets their number beside
    /// their name where WhatsApp discloses it. Digits a country's
    /// plan knows are a number already, not a LID to ask after.
    pub(crate) fn unresolved_lids<'a>(
        &self,
        texts: impl Iterator<Item = Option<&'a str>>,
    ) -> Vec<ChatId> {
        let mut lids: Vec<ChatId> = Vec::new();
        for text in texts.flatten() {
            if !text.contains('@') {
                continue;
            }
            let mut marked = natizap_protocol::Marked::parse(text);
            let mentions = marked.name_mentions(|_| None);
            for (_, digits) in mentions {
                let lid = ChatId::new(&format!("{digits}@lid"));
                let numbered = ChatId::new(&format!("{digits}@s.whatsapp.net"))
                    .phone_number()
                    .is_some_and(|shown| shown.contains(' '));
                if !numbered && !self.phones.contains_key(&lid) && !lids.contains(&lid) {
                    lids.push(lid);
                }
            }
        }
        lids
    }

    /// What a mention's `digits` are written as, without the `@`.
    fn mentioned(&self, digits: &str) -> Option<String> {
        let lid = ChatId::new(&format!("{digits}@lid"));
        let numbered = ChatId::new(&format!("{digits}@s.whatsapp.net"));
        // The mention may be written with either address's digits,
        // and the pairing may be known only the other way round: a
        // sender filed under their LID, mentioned by their number.
        let reverse = self
            .phones
            .iter()
            .find(|(_, phone)| **phone == numbered)
            .map(|(other, _)| other.clone());
        for person in [Some(lid), reverse, Some(numbered.clone())]
            .into_iter()
            .flatten()
        {
            if let Some(named) = self.named(&person) {
                // Mentioned by their number, named from their other
                // address, with no pairing kept: the number is the
                // digits themselves, and still sits beside the name.
                let known_number = self.phones.values().any(|phone| *phone == numbered)
                    || self.names.contains_key(&numbered)
                    || self.chosen.contains_key(&numbered);
                if known_number
                    && let Some(phone) =
                        numbered.phone_number().filter(|shown| shown.contains(' '))
                    && named != phone
                    && !named.ends_with(&phone)
                {
                    return Some(format!("{named}  {phone}"));
                }
                return Some(named);
            }
        }
        None
    }

    /// What `person` is written as, when a name or a pairing knows
    /// them; `None` for an address nobody here can pair or name, so
    /// the mention keeps its digits rather than a made-up number.
    fn named(&self, person: &ChatId) -> Option<String> {
        let phone_address = self
            .phones
            .get(person)
            .cloned()
            .unwrap_or_else(|| person.clone());
        let known = self
            .names
            .get(person)
            .or_else(|| self.names.get(&phone_address));
        let saved = known.and_then(|known| known.saved.as_deref());
        let business = known.and_then(|known| known.business.as_deref());
        let chosen = self
            .chosen
            .get(person)
            .map(String::as_str)
            .or_else(|| self.chosen.get(&phone_address).map(String::as_str))
            .or_else(|| known.and_then(|known| known.chosen.as_deref()));
        let username = known.and_then(|known| known.username.as_deref());
        let phone = phone_address.phone_number();
        let name = match (saved, business, chosen, username) {
            (Some(saved), _, _, _) => saved.to_owned(),
            (None, Some(business), _, _) => business.to_owned(),
            (None, None, Some(chosen), _) => format!("~ {chosen}"),
            (None, None, None, Some(username)) => username.to_owned(),
            (None, None, None, None) => {
                // The number alone, only where it is truly theirs: a
                // pairing says so, or the digits are a number their
                // country's plan knows, spaced as it writes it. An
                // unpaired LID's digits are not a number.
                let paired = self.phones.contains_key(person);
                return phone.filter(|shown| paired || shown.contains(' '));
            }
        };
        match (username, phone) {
            (Some(username), Some(phone)) if name != username => {
                Some(format!("{name}  @{username}  {phone}"))
            }
            (_, Some(phone)) if name != phone => Some(format!("{name}  {phone}")),
            _ => Some(name),
        }
    }
}

impl Senders<'_> {
    /// Names mentions in the messages laid out together, from the
    /// same names, pairings and chosen names their senders are
    /// named from.
    pub(crate) fn mention_namer(&self) -> MentionNamer {
        let mut phones = self.members.phones.clone();
        for (other, phone) in &self.phones {
            phones.entry(other.clone()).or_insert_with(|| phone.clone());
        }
        MentionNamer::new(
            Arc::clone(&self.members.names),
            phones,
            self.names
                .iter()
                .map(|(person, chosen)| ((*person).clone(), (*chosen).to_owned()))
                .collect(),
        )
    }
}

#[cfg(test)]
mod mention_tests {
    use super::*;

    fn person(saved: Option<&str>, chosen: Option<&str>) -> PersonName {
        PersonName {
            saved: saved.map(str::to_owned),
            chosen: chosen.map(str::to_owned),
            business: None,
            username: None,
        }
    }

    #[test]
    fn mentions_are_written_with_name_and_number() {
        let lid = ChatId::new("63639285448766@lid");
        let phone = ChatId::new("260978754792@s.whatsapp.net");
        let namer = MentionNamer::new(
            Arc::new(HashMap::from([(
                lid.clone(),
                person(Some("John Kabaghe"), None),
            )])),
            HashMap::from([(lid, phone)]),
            HashMap::new(),
        );
        // By LID digits, as WhatsApp writes a group mention, and by
        // number digits: both name the person with their number.
        assert_eq!(
            namer.name_text("Approved 70 @63639285448766"),
            "Approved 70 @John Kabaghe  +260 978 754 792"
        );
        assert_eq!(
            namer.name_text("Approved 70 @260978754792"),
            "Approved 70 @John Kabaghe  +260 978 754 792"
        );
        // Nobody known: the digits stay, no number invented from a LID.
        assert_eq!(
            namer.name_text("ask @11122233344455"),
            "ask @11122233344455"
        );
        assert_eq!(
            namer.unresolved_lids(
                [
                    Some("Approved 70 @63639285448766"),
                    Some("ask @11122233344455")
                ]
                .into_iter()
            ),
            [ChatId::new("11122233344455@lid")]
        );
    }

    #[test]
    fn a_username_stands_beside_the_number() {
        let lid = ChatId::new("1065235796177@lid");
        // Non-contact with a chosen name: username with number.
        assert_eq!(
            shown_name(
                None,
                Some("Ana"),
                None,
                Some("ana.k"),
                Some("+260 978 000 000".into()),
                &lid,
            ),
            (
                "~ Ana".to_owned(),
                Some("@ana.k · +260 978 000 000".to_owned())
            )
        );
        // No other name: username is the name, number beside it,
        // never the raw `@lid`.
        assert_eq!(
            shown_name(None, None, None, Some("ana.k"), None, &lid),
            ("@ana.k".to_owned(), None)
        );
    }

    #[test]
    fn a_chosen_name_keeps_its_mark_and_number() {
        let phone = ChatId::new("260964124007@s.whatsapp.net");
        let namer = MentionNamer::new(
            Arc::new(HashMap::from([(
                phone.clone(),
                person(None, Some("John K")),
            )])),
            HashMap::new(),
            HashMap::new(),
        );
        assert_eq!(
            namer.name_text("@260964124007 done"),
            "@~ John K  +260 964 124 007 done"
        );
    }
}
