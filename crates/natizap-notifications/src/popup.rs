//! What a system notification says about the messages that arrived.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::{SharedString, SystemNotification, SystemNotificationAction};
use natizap_protocol::{ChatId, Marked, PersonName};
use natizap_ui::fill;

use crate::Preferences;
use crate::heard::Arrival;
use crate::reply::ReplyLine;

/// The tag of the notification about messages queued while offline, which
/// opens no chat in particular.
pub(crate) const AWAY_TAG: &str = "natizap:away";

/// The tag of a notification that names no chat, for a locked one or
/// while YAYAChats is locked; it opens no chat either.
pub(crate) const HIDDEN_TAG: &str = "natizap:hidden";

/// The id of the button marking a chat's messages read.
pub(crate) const MARK_READ: &str = "read";
/// The id of the button answering a chat in natizap's reply window.
pub(crate) const REPLY: &str = "reply";

/// The names notifications show, as the chat list knows them.
#[derive(Debug, Default)]
pub(crate) struct Directory {
    /// Each chat's title, by every address it is known under.
    pub(crate) titles: HashMap<ChatId, SharedString>,
    /// Everyone's names, by every address they are known under.
    pub(crate) names: Arc<HashMap<ChatId, PersonName>>,
    /// Every address of the locked chats, whose notifications say only
    /// that a message arrived.
    pub(crate) hidden: HashSet<ChatId>,
    /// YAYAChats is locked: no notification says who or what.
    pub(crate) private: bool,
    /// The account these notifications are for, named when more
    /// than one account runs, so a popup says which one spoke.
    pub(crate) account: Option<SharedString>,
}

impl Directory {
    /// The notifications for `arrivals`, one per chat, in the order the
    /// chats first appear; each shows the chat's newest message as far
    /// as `preferences` let that kind of chat show it, or only that
    /// there is one. `tr` reads their text in the interface's language.
    pub(crate) fn popups(
        &self,
        arrivals: &[&Arrival],
        preferences: &Preferences,
        tr: &dyn Fn(&'static str) -> &'static str,
    ) -> Vec<SystemNotification> {
        let (hidden, arrivals): (Vec<&Arrival>, Vec<&Arrival>) = arrivals
            .iter()
            .partition(|arrival| self.is_hidden(&arrival.chat));
        // Each chat's newest message, how many came, and the first alert
        // word any of them holds.
        let mut chats: Vec<(&Arrival, usize, Option<&str>)> = Vec::new();
        for arrival in arrivals {
            match chats
                .iter_mut()
                .find(|(seen, _, _)| seen.chat.first() == arrival.chat.first())
            {
                Some((newest, count, alert)) => {
                    *newest = arrival;
                    *count += 1;
                    *alert = alert.or(arrival.alert.as_deref());
                }
                None => chats.push((arrival, 1, arrival.alert.as_deref())),
            }
        }
        chats
            .into_iter()
            .map(|(arrival, count, alert)| self.popup(arrival, count, alert, preferences, tr))
            .chain((!hidden.is_empty()).then(|| nameless(hidden.len(), tr)))
            .collect()
    }

    /// Whether the chat at `addresses` is locked.
    pub(crate) fn is_locked(&self, addresses: &[ChatId]) -> bool {
        addresses
            .iter()
            .any(|address| self.hidden.contains(address))
    }

    /// Whether a notification about the chat at `addresses` must not say
    /// who or what.
    fn is_hidden(&self, addresses: &[ChatId]) -> bool {
        self.private || self.is_locked(addresses)
    }

    fn popup(
        &self,
        arrival: &Arrival,
        count: usize,
        alert: Option<&str>,
        preferences: &Preferences,
        tr: &dyn Fn(&'static str) -> &'static str,
    ) -> SystemNotification {
        let chat = self.chat_title(arrival, tr);
        let title = if count > 1 {
            fill(
                tr("{chat} · {count} messages"),
                &[("chat", &chat), ("count", &count.to_string())],
            )
        } else {
            chat
        };
        let shows = preferences.shows_preview(arrival.group, arrival.image, &arrival.chat);
        // Says which word, so the user knows why a muted chat spoke
        // up; a preview kept hidden keeps the word hidden too.
        let title = match alert.filter(|_| shows) {
            Some(word) => fill(
                tr("Alert: {word} · {chat}"),
                &[("word", word), ("chat", &title)],
            ),
            None => title,
        };
        let title = match &self.account {
            Some(account) => format!("{title} · {account}"),
            None => title,
        };
        let body = if !shows {
            tr("New message").to_owned()
        } else if arrival.group {
            format!(
                "{}: {}",
                self.author_name(arrival, tr),
                self.named(&arrival.summary)
            )
        } else {
            self.named(&arrival.summary)
        };
        SystemNotification {
            tag: arrival
                .chat
                .first()
                .map_or_else(SharedString::default, |id| id.as_str().to_owned().into()),
            title: escaped(&title).into(),
            body: escaped(&body).into(),
            actions: vec![
                SystemNotificationAction {
                    id: REPLY.into(),
                    label: tr("Reply").into(),
                },
                SystemNotificationAction {
                    id: MARK_READ.into(),
                    label: tr("Mark as read").into(),
                },
            ],
        }
    }

    /// The photo preview a floating card may draw for `arrival`:
    /// `Some` only where the image-preview choice for its kind of
    /// chat shows it and the chat is no exception, and never for a
    /// locked chat or while YAYAChats is locked -- the same gate
    /// the card's words pass, so the picture shows no more than
    /// the caption beside it. The bytes inside are `None` where
    /// WhatsApp sent no thumbnail; the card then draws its photo
    /// mark instead. Do Not Disturb and muting are decided before
    /// a popup exists at all, so they need no second gate here.
    pub(crate) fn thumbnail(
        &self,
        arrival: &Arrival,
        preferences: &Preferences,
    ) -> Option<Option<Arc<[u8]>>> {
        if !arrival.image
            || self.is_hidden(&arrival.chat)
            || !preferences.shows_preview(arrival.group, true, &arrival.chat)
        {
            return None;
        }
        Some(arrival.thumbnail.clone())
    }

    /// `arrival` as the reply window quotes it, under its chat's title;
    /// `None` for a chat whose notifications say nothing. The line is
    /// `None` where `preferences` keep this message's preview hidden,
    /// so the reply window shows no more than the notification did.
    pub(crate) fn quoted(
        &self,
        arrival: &Arrival,
        preferences: &Preferences,
        tr: &dyn Fn(&'static str) -> &'static str,
    ) -> Option<(String, Option<ReplyLine>)> {
        if self.is_hidden(&arrival.chat) {
            return None;
        }
        let line = preferences
            .shows_preview(arrival.group, arrival.image, &arrival.chat)
            .then(|| ReplyLine {
                author: arrival.group.then(|| self.author_name(arrival, tr)),
                text: self.named(&arrival.summary),
            });
        Some((self.chat_title(arrival, tr), line))
    }

    /// The notification of a message in `chat` the user asked to be
    /// reminded of, saying `summary` of it when `preferences` let that
    /// kind of chat show its text and the chat is no exception.
    pub(crate) fn reminder(
        &self,
        chat: &ChatId,
        summary: &str,
        preferences: &Preferences,
        tr: &dyn Fn(&'static str) -> &'static str,
    ) -> SystemNotification {
        if self.is_hidden(std::slice::from_ref(chat)) {
            return SystemNotification {
                tag: HIDDEN_TAG.into(),
                title: "YAYAChats".into(),
                body: tr("A message you asked to be reminded of").into(),
                actions: Vec::new(),
            };
        }
        let title = self
            .titles
            .get(chat)
            .map(ToString::to_string)
            .or_else(|| chat.phone_number())
            .unwrap_or_else(|| tr("Someone").to_owned());
        let body = if preferences.shows_preview(chat.is_group(), false, std::slice::from_ref(chat))
        {
            self.named(summary)
        } else {
            tr("A message you asked to be reminded of").to_owned()
        };
        SystemNotification {
            tag: chat.as_str().to_owned().into(),
            title: escaped(&fill(tr("Reminder · {chat}"), &[("chat", &title)])).into(),
            body: escaped(&body).into(),
            actions: Vec::new(),
        }
    }

    fn chat_title(&self, arrival: &Arrival, tr: &dyn Fn(&'static str) -> &'static str) -> String {
        arrival
            .chat
            .iter()
            .find_map(|id| self.titles.get(id))
            .map_or_else(|| self.author_name(arrival, tr), ToString::to_string)
    }

    /// The author's name as the phone shows it: as saved in the user's
    /// contacts, else as they chose it, else their number.
    pub(crate) fn author_name(&self, arrival: &Arrival, tr: &dyn Fn(&'static str) -> &'static str) -> String {
        let known = PersonName::among(&self.names, &arrival.author);
        known
            .saved
            .or(known.business)
            .or(known.chosen)
            .or_else(|| (!arrival.push_name.is_empty()).then(|| arrival.push_name.clone()))
            .or_else(|| arrival.author.iter().find_map(ChatId::phone_number))
            .unwrap_or_else(|| tr("Someone").to_owned())
    }

    /// `text` with its mentions named, as their bubble and the chat
    /// list's preview name them: WhatsApp writes `@` and the person's
    /// number (or their LID's digits), and the notification shows the
    /// name saved for either address, else the one they chose, else
    /// their number as its country writes it, keeping the digits only
    /// when nobody is known by them.
    pub(crate) fn named(&self, text: &str) -> String {
        let mut marked = Marked::parse(text);
        marked.name_mentions(|digits| {
            let addresses = [
                ChatId::new(&format!("{digits}@lid")),
                ChatId::new(&format!("{digits}@s.whatsapp.net")),
            ];
            let known = |pick: fn(&PersonName) -> &Option<String>| {
                addresses
                    .iter()
                    .find_map(|address| self.names.get(address).and_then(|name| pick(name).clone()))
            };
            known(|name| &name.saved)
                .or_else(|| known(|name| &name.chosen))
                // Only a number its country's plan knows comes back
                // spaced out: unknown digits may be a LID, and stay
                // digits, as in the bubble.
                .or_else(|| {
                    addresses[1]
                        .phone_number()
                        .filter(|shown| shown.contains(' '))
                })
        });
        marked.text
    }
}

/// The notification about `count` messages in locked chats, or while
/// YAYAChats is locked: that they arrived, and nothing more.
fn nameless(count: usize, tr: &dyn Fn(&'static str) -> &'static str) -> SystemNotification {
    let body = if count == 1 {
        tr("New message").to_owned()
    } else {
        fill(tr("{count} new messages"), &[("count", &count.to_string())])
    };
    SystemNotification {
        tag: HIDDEN_TAG.into(),
        title: "YAYAChats".into(),
        body: body.into(),
        actions: Vec::new(),
    }
}

/// The notification about messages that queued up while YAYAChats was
/// offline: one for all of them, instead of a flood. `tr` reads its text
/// in the interface's language.
pub(crate) fn away(tr: &dyn Fn(&'static str) -> &'static str) -> SystemNotification {
    SystemNotification {
        tag: AWAY_TAG.into(),
        title: "YAYAChats".into(),
        body: tr("New messages arrived while you were offline").into(),
        actions: Vec::new(),
    }
}

/// `text` safe from notification servers that read markup, such as GNOME
/// Shell's, which would otherwise swallow anything that looks like a tag.
fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};
    use std::sync::Arc;

    use natizap_protocol::{ChatId, PersonName};

    use super::Directory;

    /// Reads text in English, as the code writes it.
    fn english(text: &'static str) -> &'static str {
        text
    }
    use crate::heard::tests::{GROUP, PERSON, arrival};
    use crate::{Preferences, Preview};

    fn directory() -> Directory {
        Directory {
            hidden: HashSet::new(),
            private: false,
            account: None,
            titles: HashMap::from([
                (ChatId::new(PERSON), "Ana Souza".into()),
                (ChatId::new(GROUP), "Clube do Livro".into()),
            ]),
            names: Arc::new(HashMap::from([
                (
                    ChatId::new(PERSON),
                    PersonName {
                        saved: Some("Ana".into()),
                        chosen: Some("Aninha".into()),
                        business: None,
                        username: None,
                    },
                ),
                (
                    ChatId::new("75595853598825@lid"),
                    PersonName {
                        saved: None,
                        chosen: Some("Gift TL".into()),
                        business: None,
                        username: None,
                    },
                ),
                (
                    ChatId::new("5511900000002@lid"),
                    PersonName {
                        saved: None,
                        chosen: Some("Beto".into()),
                        business: None,
                        username: None,
                    },
                ),
                (
                    ChatId::new("5511900000002@s.whatsapp.net"),
                    PersonName {
                        saved: Some("Bruno".into()),
                        chosen: None,
                        business: None,
                        username: None,
                    },
                ),
            ])),
        }
    }

    /// Every preview on, as by default.
    fn showing() -> Preferences {
        Preferences::default()
    }

    /// Every preview off.
    fn hiding() -> Preferences {
        Preferences {
            contacts_preview: Preview {
                text: false,
                image: false,
            },
            groups_preview: Preview {
                text: false,
                image: false,
            },
            ..Preferences::default()
        }
    }

    #[test]
    fn names_the_chat_and_shows_the_message() {
        let popups = directory().popups(&[&arrival(&[PERSON])], &showing(), &english);
        assert_eq!(popups.len(), 1);
        assert_eq!(popups[0].title.as_ref(), "Ana Souza");
        assert_eq!(popups[0].body.as_ref(), "Hi");
        assert_eq!(popups[0].tag.as_ref(), PERSON);
    }

    #[test]
    fn a_reminder_names_its_chat_and_keeps_the_message_private_when_asked() {
        let chat = ChatId::new(PERSON);
        let reminder = directory().reminder(&chat, "Call the plumber", &showing(), &english);
        assert_eq!(reminder.title.as_ref(), "Reminder · Ana Souza");
        assert_eq!(reminder.body.as_ref(), "Call the plumber");
        assert_eq!(reminder.tag.as_ref(), PERSON);
        let hidden = directory().reminder(&chat, "Call the plumber", &hiding(), &english);
        assert_eq!(
            hidden.body.as_ref(),
            "A message you asked to be reminded of"
        );
    }

    #[test]
    fn says_who_wrote_in_a_group() {
        let popups = directory().popups(&[&arrival(&[GROUP])], &showing(), &english);
        assert_eq!(popups[0].title.as_ref(), "Clube do Livro");
        assert_eq!(popups[0].body.as_ref(), "Ana: Hi");
    }

    #[test]
    fn a_reply_quotes_who_wrote_in_a_group_but_nothing_of_a_locked_chat() {
        let (title, line) = directory()
            .quoted(&arrival(&[GROUP]), &showing(), &english)
            .expect("the group is quoted");
        assert_eq!(title, "Clube do Livro");
        let line = line.expect("the line is quoted");
        assert_eq!(line.author.as_deref(), Some("Ana"));
        assert_eq!(line.text, "Hi");
        let locked = Directory {
            hidden: HashSet::from([ChatId::new(PERSON)]),
            ..directory()
        };
        assert_eq!(
            locked.quoted(&arrival(&[PERSON]), &showing(), &english),
            None
        );
    }

    #[test]
    fn names_mentions_by_saved_then_chosen_then_number_and_keeps_unknown_digits() {
        // By number the saved name wins over the chosen one, a LID
        // shows the chosen name, a saved name under the number beats
        // a chosen one under the LID of the same digits, an unknown
        // number is written as its country writes it, and digits
        // nobody is known by stay digits. The reply window's quoted
        // line and a reminder name them the same way.
        let mut group = arrival(&[GROUP]);
        group.summary =
            "@5511900000001 @75595853598825 @5511900000002 @5511987654321 @424242 go".into();
        let named = "@Ana @Gift TL @Bruno @+55 11 98765-4321 @424242 go";
        let popups = directory().popups(&[&group], &showing(), &english);
        assert_eq!(popups[0].body.as_ref(), format!("Ana: {named}"));
        let (_, line) = directory()
            .quoted(&group, &showing(), &english)
            .expect("the group is quoted");
        assert_eq!(line.expect("the line is quoted").text, named);
        let reminder =
            directory().reminder(&ChatId::new(GROUP), &group.summary, &showing(), &english);
        assert_eq!(reminder.body.as_ref(), named);
        // A preview kept hidden still shows none of it.
        let popups = directory().popups(&[&group], &hiding(), &english);
        assert_eq!(popups[0].body.as_ref(), "New message");
    }

    #[test]
    fn hides_the_message_without_previews() {
        let popups = directory().popups(&[&arrival(&[GROUP])], &hiding(), &english);
        assert_eq!(popups[0].body.as_ref(), "New message");
    }

    #[test]
    fn shows_one_notification_per_chat_with_the_newest_message() {
        let mut newest = arrival(&[PERSON]);
        newest.summary = "Are you there?".into();
        let (first, group) = (arrival(&[PERSON]), arrival(&[GROUP]));
        let popups = directory().popups(&[&first, &group, &newest], &showing(), &english);
        assert_eq!(popups.len(), 2);
        assert_eq!(popups[0].title.as_ref(), "Ana Souza · 2 messages");
        assert_eq!(popups[0].body.as_ref(), "Are you there?");
    }

    #[test]
    fn keeps_text_that_looks_like_markup() {
        let mut code = arrival(&[PERSON]);
        code.summary = "if a < b && b > c".into();
        let popups = directory().popups(&[&code], &showing(), &english);
        assert_eq!(popups[0].body.as_ref(), "if a &lt; b &amp;&amp; b &gt; c");
    }

    #[test]
    fn a_locked_chat_or_a_locked_app_names_no_one() {
        let mut directory = directory();
        directory.hidden = HashSet::from([ChatId::new(GROUP)]);
        let (person, group) = (arrival(&[PERSON]), arrival(&[GROUP]));
        let popups = directory.popups(&[&person, &group, &group], &showing(), &english);
        assert_eq!(popups.len(), 2);
        assert_eq!(popups[0].title.as_ref(), "Ana Souza");
        assert_eq!(popups[1].title.as_ref(), "YAYAChats");
        assert_eq!(popups[1].body.as_ref(), "2 new messages");
        assert_eq!(popups[1].tag.as_ref(), super::HIDDEN_TAG);
        assert_eq!(popups[1].actions, Vec::new());

        directory.private = true;
        let popups = directory.popups(&[&person], &showing(), &english);
        assert_eq!(popups[0].title.as_ref(), "YAYAChats");
        assert_eq!(popups[0].body.as_ref(), "New message");
        let reminder = directory.reminder(&ChatId::new(PERSON), "Call", &showing(), &english);
        assert_eq!(reminder.title.as_ref(), "YAYAChats");
    }

    #[test]
    fn a_chat_notification_offers_to_reply_and_mark_it_read() {
        let popups = directory().popups(&[&arrival(&[PERSON])], &showing(), &english);
        let labels: Vec<&str> = popups[0]
            .actions
            .iter()
            .map(|action| action.label.as_ref())
            .collect();
        assert_eq!(labels, ["Reply", "Mark as read"]);
        assert_eq!(super::away(&english).actions, Vec::new());
    }

    #[test]
    fn text_and_image_previews_are_chosen_apart_for_contacts_and_groups() {
        let preferences = Preferences {
            contacts_preview: Preview {
                text: true,
                image: false,
            },
            groups_preview: Preview {
                text: false,
                image: true,
            },
            ..Preferences::default()
        };
        let mut photo = arrival(&[PERSON]);
        photo.image = true;
        photo.summary = "Photo: beach".into();
        let mut group_photo = arrival(&[GROUP]);
        group_photo.image = true;
        group_photo.summary = "Photo: beach".into();
        let popups = directory().popups(
            &[
                &arrival(&[PERSON]),
                &photo,
                &arrival(&[GROUP]),
                &group_photo,
            ],
            &preferences,
            &english,
        );
        // One popup per chat, its newest message: the contact's photo
        // is hidden, the group's photo shows with its author.
        assert_eq!(popups.len(), 2);
        assert_eq!(popups[0].body.as_ref(), "New message");
        assert_eq!(popups[1].body.as_ref(), "Ana: Photo: beach");
        // And the other way for text alone.
        let popups = directory().popups(
            &[&arrival(&[PERSON]), &arrival(&[GROUP])],
            &preferences,
            &english,
        );
        assert_eq!(popups[0].body.as_ref(), "Hi");
        assert_eq!(popups[1].body.as_ref(), "New message");
    }

    #[test]
    fn a_hidden_chat_shows_no_text_or_image_even_when_enabled() {
        let preferences = Preferences {
            preview_hidden: vec![ChatId::new(PERSON), ChatId::new(GROUP)],
            ..Preferences::default()
        };
        let mut photo = arrival(&[GROUP]);
        photo.image = true;
        photo.summary = "Photo: beach".into();
        photo.alert = Some("beach".into());
        let popups = directory().popups(&[&arrival(&[PERSON]), &photo], &preferences, &english);
        assert_eq!(popups[0].body.as_ref(), "New message");
        assert_eq!(popups[1].body.as_ref(), "New message");
        // The alert word is message text too: it stays hidden.
        assert_eq!(popups[1].title.as_ref(), "Clube do Livro");
        // The reply window quotes nothing of it either, and a
        // reminder of it says no more.
        let (title, line) = directory()
            .quoted(&arrival(&[PERSON]), &preferences, &english)
            .expect("the chat is named");
        assert_eq!(title, "Ana Souza");
        assert_eq!(line, None);
        let reminder = directory().reminder(&ChatId::new(PERSON), "Call", &preferences, &english);
        assert_eq!(
            reminder.body.as_ref(),
            "A message you asked to be reminded of"
        );
    }

    #[test]
    fn a_photo_thumbnail_shows_only_where_its_preview_may() {
        let mut photo = arrival(&[PERSON]);
        photo.image = true;
        photo.summary = "Photo: beach".into();
        photo.thumbnail = Some(std::sync::Arc::from(&[0xff, 0xd8][..]));
        // Shown where contacts' image preview is on, bytes and all.
        let shown = directory().thumbnail(&photo, &showing()).expect("shown");
        assert_eq!(shown.as_deref(), Some(&[0xff, 0xd8][..]));
        // No thumbnail sent: still a photo card, with its mark.
        photo.thumbnail = None;
        assert_eq!(directory().thumbnail(&photo, &showing()), Some(None));
        photo.thumbnail = Some(std::sync::Arc::from(&[0xff, 0xd8][..]));
        // Image preview off for contacts, a per-chat exception, a
        // locked chat, and a locked app each keep it hidden, as
        // they keep the caption hidden.
        let image_off = Preferences {
            contacts_preview: Preview {
                text: true,
                image: false,
            },
            ..Preferences::default()
        };
        assert_eq!(directory().thumbnail(&photo, &image_off), None);
        let exception = Preferences {
            preview_hidden: vec![ChatId::new(PERSON)],
            ..Preferences::default()
        };
        assert_eq!(directory().thumbnail(&photo, &exception), None);
        let locked = Directory {
            hidden: HashSet::from([ChatId::new(PERSON)]),
            ..directory()
        };
        assert_eq!(locked.thumbnail(&photo, &showing()), None);
        let private = Directory {
            private: true,
            ..directory()
        };
        assert_eq!(private.thumbnail(&photo, &showing()), None);
        // A text message never carries one.
        assert_eq!(directory().thumbnail(&arrival(&[PERSON]), &showing()), None);
    }

    #[test]
    fn names_the_alert_word_but_not_while_the_app_is_locked() {
        let plain = arrival(&[GROUP]);
        let mut alerted = arrival(&[GROUP]);
        alerted.alert = Some("urgente".into());
        let popups = directory().popups(&[&alerted, &plain], &showing(), &english);
        assert_eq!(
            popups[0].title.as_ref(),
            "Alert: urgente · Clube do Livro · 2 messages"
        );
        let locked = Directory {
            private: true,
            ..directory()
        };
        let popups = locked.popups(&[&alerted], &showing(), &english);
        assert_eq!(popups[0].title.as_ref(), "YAYAChats");
    }
}
