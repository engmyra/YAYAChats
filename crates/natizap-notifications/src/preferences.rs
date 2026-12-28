//! What the user chose about notifications, kept in a small text file of
//! `key=value` lines so it reads back across versions.

use std::path::PathBuf;

use natizap_protocol::ChatId;

use crate::Tone;

/// How natizap notifies.
#[derive(Debug, Clone, PartialEq)]
pub struct Preferences {
    /// Messages in chats with one person.
    pub messages: Alert,
    /// Messages in groups.
    pub groups: Alert,
    /// Whether messages in other chats chime while natizap is in use.
    pub other_chats: bool,
    /// Whether messages show in the system's notifications while natizap
    /// is in the background.
    pub popups: bool,
    /// Where a popup shows: YAYAChats' floating cards, the system's
    /// notifications, or nowhere. `popups` above stays in step for
    /// older versions reading the file.
    pub popup_style: PopupStyle,
    /// Whether the floating cards may be dragged from their corner;
    /// where they rest is remembered either way.
    pub float_movable: bool,
    /// Where the floating stack rests, once dragged there.
    pub float_place: Option<(f32, f32)>,
    /// Bubble column canonical place: left and bottom of closed column.
    pub bubble_place: Option<(f32, f32)>,
    /// What a notification about a chat with one person may show.
    pub contacts_preview: Preview,
    /// What a notification about a group may show.
    pub groups_preview: Preview,
    /// Chats whose notifications show neither text nor image preview,
    /// whatever the choices above say, in the order they were hidden.
    pub preview_hidden: Vec<ChatId>,
    /// Chats whose new messages bubble up as a floating chat-head
    /// pill over the desktop while natizap is in the background,
    /// in the order they were chosen. Local to this computer,
    /// like `preview_hidden`; the phone knows nothing of it.
    pub bubble_chats: Vec<ChatId>,
    /// Whether an archived group still notifies when it mentions the
    /// user or replies to one of their messages. Off keeps archived
    /// chats silent, as before.
    pub archived_mentions: bool,
    /// A sound file the user chose: it chimes instead of the
    /// built-in tones, for messages and groups alike. A file that
    /// cannot be read falls back to the chosen tone.
    pub custom_sound: Option<PathBuf>,
    /// Chats whose notification sound is off, in the order they
    /// were silenced: their notifications still show, they just
    /// never chime. Local to this computer.
    pub sound_off: Vec<ChatId>,
    /// The tone a chat alone chimes with, whatever its kind's
    /// tone is, in the order they were chosen. Local to this
    /// computer.
    pub chat_tones: Vec<(ChatId, Tone)>,
    /// A sound file a chat alone chimes with, instead of a
    /// built-in tone, in the order they were chosen. A chat is
    /// in here or in `chat_tones`, never both: choosing either
    /// lifts the other. A file that cannot be read falls back
    /// to the chat kind's tone. Local to this computer.
    pub chat_tone_files: Vec<(ChatId, PathBuf)>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            messages: Alert::default(),
            groups: Alert::default(),
            other_chats: true,
            popups: true,
            popup_style: PopupStyle::default(),
            float_movable: true,
            float_place: None,
            bubble_place: None,
            contacts_preview: Preview::default(),
            groups_preview: Preview::default(),
            preview_hidden: Vec::new(),
            bubble_chats: Vec::new(),
            archived_mentions: false,
            custom_sound: None,
            sound_off: Vec::new(),
            chat_tones: Vec::new(),
            chat_tone_files: Vec::new(),
        }
    }
}

/// Where a popup shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PopupStyle {
    /// YAYAChats' own floating cards over the desktop's corner,
    /// instead of the system's toast.
    #[default]
    Floating,
    /// The system's notifications, as before.
    System,
    /// No popup at all; the chime still sounds as chosen.
    Off,
}

impl PopupStyle {
    /// The file's word for it.
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Floating => "floating",
            Self::System => "system",
            Self::Off => "off",
        }
    }

    fn from_key(key: &str) -> Option<Self> {
        match key {
            "floating" => Some(Self::Floating),
            "system" => Some(Self::System),
            "off" => Some(Self::Off),
            _ => None,
        }
    }
}

/// What a system notification may show of a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preview {
    /// The message's text.
    pub text: bool,
    /// A photo message's preview: that it is a photo, and its caption.
    pub image: bool,
}

impl Default for Preview {
    fn default() -> Self {
        Self {
            text: true,
            image: true,
        }
    }
}

/// Whether one kind of message chimes, and with what.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Alert {
    /// Whether it chimes at all.
    pub sound: bool,
    /// The chime.
    pub tone: Tone,
}

impl Default for Alert {
    fn default() -> Self {
        Self {
            sound: true,
            tone: Tone::default(),
        }
    }
}

impl Preferences {
    /// Whether a notification about the chat at `addresses` may show
    /// what its message says: a photo's preview when `image`, else its
    /// text, chosen apart for groups and chats with one person. A chat
    /// the user hid the preview for shows neither, even when the
    /// choice for its kind is on.
    #[must_use]
    pub fn shows_preview(&self, group: bool, image: bool, addresses: &[ChatId]) -> bool {
        if addresses
            .iter()
            .any(|address| self.preview_hidden.contains(address))
        {
            return false;
        }
        let preview = if group {
            self.groups_preview
        } else {
            self.contacts_preview
        };
        if image { preview.image } else { preview.text }
    }

    /// Whether a new message in the chat at `addresses` bubbles
    /// up over the desktop while natizap is in the background:
    /// the chat was chosen for it in its profile, under any of
    /// the addresses it is known by.
    #[must_use]
    /// Whether the chat at `addresses` has its notification sound
    /// off: its notifications show, it never chimes.
    #[must_use]
    pub fn sound_off(&self, addresses: &[ChatId]) -> bool {
        addresses
            .iter()
            .any(|address| self.sound_off.contains(address))
    }

    /// The tone chosen for the chat at `addresses` alone, when
    /// one was: it chimes with that instead of its kind's tone
    /// (and instead of a custom sound file).
    #[must_use]
    pub fn chat_tone(&self, addresses: &[ChatId]) -> Option<Tone> {
        // Newest first: a choice made under one address and
        // remade under its twin leaves the older entry standing
        // where the twin was not yet known, and the remake is
        // the one in force (fix393).
        self.chat_tones
            .iter()
            .rev()
            .find(|(chat, _)| addresses.contains(chat))
            .map(|(_, tone)| *tone)
    }

    /// The sound file chosen for the chat at `addresses` alone,
    /// when one was, under any of the addresses it is known by:
    /// it chimes with that instead of a built-in tone (and
    /// instead of the custom sound file for every chat).
    #[must_use]
    pub fn chat_tone_file(&self, addresses: &[ChatId]) -> Option<&PathBuf> {
        // Newest first, as `chat_tone` reads.
        self.chat_tone_files
            .iter()
            .rev()
            .find(|(chat, _)| addresses.contains(chat))
            .map(|(_, file)| file)
    }

    pub fn bubbles(&self, addresses: &[ChatId]) -> bool {
        addresses
            .iter()
            .any(|address| self.bubble_chats.contains(address))
    }

    /// Reads the file's `text`. Unknown lines, such as ones a newer version
    /// wrote, are skipped, and missing ones keep their default.
    pub(crate) fn parse(text: &str) -> Self {
        let mut preferences = Self::default();
        for (key, value) in text
            .lines()
            .filter_map(|line| line.split_once('='))
            .map(|(key, value)| (key.trim(), value.trim()))
        {
            let on = match value {
                "on" => Some(true),
                "off" => Some(false),
                _ => None,
            };
            match (key, on) {
                ("messages", Some(on)) => preferences.messages.sound = on,
                ("groups", Some(on)) => preferences.groups.sound = on,
                ("other_chats", Some(on)) => preferences.other_chats = on,
                ("popups", Some(on)) => {
                    preferences.popups = on;
                    // The one switch older versions kept: off meant
                    // no popup. The finer line below, written after
                    // it, wins where it is present.
                    if !on {
                        preferences.popup_style = PopupStyle::Off;
                    }
                }
                ("popup_style", _) => {
                    if let Some(style) = PopupStyle::from_key(value) {
                        preferences.popup_style = style;
                        preferences.popups = style != PopupStyle::Off;
                    }
                }
                ("float_movable", Some(on)) => preferences.float_movable = on,
                ("float_place", _) => {
                    let mut parts = value.split(',');
                    if let (Some(x), Some(y)) = (parts.next(), parts.next()) {
                        if let (Ok(x), Ok(y)) = (x.parse(), y.parse()) {
                            preferences.float_place = Some((x, y));
                        }
                    }
                }
                ("bubble_place", _) => {
                    let mut parts = value.split(',');
                    if let (Some(x), Some(y)) = (parts.next(), parts.next()) {
                        if let (Ok(x), Ok(y)) = (x.parse(), y.parse()) {
                            preferences.bubble_place = Some((x, y));
                        }
                    }
                }
                // The one preview choice older versions kept: it sets
                // all four, and the finer lines below, written after
                // it, win where they are present.
                ("previews", Some(on)) => {
                    preferences.contacts_preview = Preview {
                        text: on,
                        image: on,
                    };
                    preferences.groups_preview = Preview {
                        text: on,
                        image: on,
                    };
                }
                ("contacts_text", Some(on)) => preferences.contacts_preview.text = on,
                ("contacts_image", Some(on)) => preferences.contacts_preview.image = on,
                ("groups_text", Some(on)) => preferences.groups_preview.text = on,
                ("groups_image", Some(on)) => preferences.groups_preview.image = on,
                ("preview_hidden", _) if !value.is_empty() => {
                    let chat = ChatId::new(value);
                    if !preferences.preview_hidden.contains(&chat) {
                        preferences.preview_hidden.push(chat);
                    }
                }
                ("bubble_chat", _) if !value.is_empty() => {
                    let chat = ChatId::new(value);
                    if !preferences.bubble_chats.contains(&chat) {
                        preferences.bubble_chats.push(chat);
                    }
                }
                ("sound_off", _) if !value.is_empty() => {
                    let chat = ChatId::new(value);
                    if !preferences.sound_off.contains(&chat) {
                        preferences.sound_off.push(chat);
                    }
                }
                ("chat_tone", _) => {
                    if let Some((chat, tone)) = value.rsplit_once(':')
                        && !chat.is_empty()
                        && let Some(tone) = Tone::from_key(tone)
                    {
                        let chat = ChatId::new(chat);
                        preferences.chat_tones.retain(|(kept, _)| *kept != chat);
                        preferences
                            .chat_tone_files
                            .retain(|(kept, _)| *kept != chat);
                        preferences.chat_tones.push((chat, tone));
                    }
                }
                // `chat|path`: a chat id holds no `|`, and a path
                // may hold `:` and `=` (a Windows drive, a name),
                // so the first `|` is the join and the rest of the
                // line is the path as it stands.
                ("chat_tone_file", _) => {
                    if let Some((chat, file)) = value.split_once('|')
                        && !chat.is_empty()
                        && !file.is_empty()
                    {
                        let chat = ChatId::new(chat);
                        preferences.chat_tones.retain(|(kept, _)| *kept != chat);
                        preferences
                            .chat_tone_files
                            .retain(|(kept, _)| *kept != chat);
                        preferences
                            .chat_tone_files
                            .push((chat, PathBuf::from(file)));
                    }
                }
                ("archived_mentions", Some(on)) => preferences.archived_mentions = on,
                ("messages_tone", _) => {
                    if let Some(tone) = Tone::from_key(value) {
                        preferences.messages.tone = tone;
                    }
                }
                ("groups_tone", _) => {
                    if let Some(tone) = Tone::from_key(value) {
                        preferences.groups.tone = tone;
                    }
                }
                ("custom_sound", _) if !value.is_empty() => {
                    preferences.custom_sound = Some(PathBuf::from(value));
                }
                _ => {}
            }
        }
        preferences
    }

    /// The file's text.
    pub(crate) fn format(&self) -> String {
        let on = |on: bool| if on { "on" } else { "off" };
        // `previews` stays for older versions, on only while every
        // finer choice is on, so one reading it never shows more
        // than these choices allow.
        let previews = self.contacts_preview.text
            && self.contacts_preview.image
            && self.groups_preview.text
            && self.groups_preview.image;
        let mut text = format!(
            "messages={}\nmessages_tone={}\ngroups={}\ngroups_tone={}\nother_chats={}\n\
             popups={}\npreviews={}\ncontacts_text={}\ncontacts_image={}\n\
             groups_text={}\ngroups_image={}\narchived_mentions={}\ncustom_sound={}\n             popup_style={}\nfloat_movable={}\nfloat_place={}\nbubble_place={}\n",
            on(self.messages.sound),
            self.messages.tone.key(),
            on(self.groups.sound),
            self.groups.tone.key(),
            on(self.other_chats),
            on(self.popup_style != PopupStyle::Off),
            on(previews),
            on(self.contacts_preview.text),
            on(self.contacts_preview.image),
            on(self.groups_preview.text),
            on(self.groups_preview.image),
            on(self.archived_mentions),
            self.custom_sound
                .as_deref()
                .map_or_else(String::new, |file| file.display().to_string()),
            self.popup_style.key(),
            on(self.float_movable),
            self.float_place
                .map_or_else(String::new, |(x, y)| format!("{x},{y}")),
            self.bubble_place
                .map_or_else(String::new, |(x, y)| format!("{x},{y}")),
        );
        for chat in &self.preview_hidden {
            text.push_str("preview_hidden=");
            text.push_str(chat.as_str());
            text.push('\n');
        }
        for chat in &self.bubble_chats {
            text.push_str("bubble_chat=");
            text.push_str(chat.as_str());
            text.push('\n');
        }
        for chat in &self.sound_off {
            text.push_str("sound_off=");
            text.push_str(chat.as_str());
            text.push('\n');
        }
        for (chat, tone) in &self.chat_tones {
            text.push_str("chat_tone=");
            text.push_str(chat.as_str());
            text.push(':');
            text.push_str(tone.key());
            text.push('\n');
        }
        for (chat, file) in &self.chat_tone_files {
            text.push_str("chat_tone_file=");
            text.push_str(chat.as_str());
            text.push('|');
            text.push_str(&file.display().to_string());
            text.push('\n');
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use natizap_protocol::ChatId;

    use super::{Alert, Preferences, Preview};
    use crate::Tone;

    #[test]
    fn reads_back_what_it_wrote() {
        let preferences = Preferences {
            messages: Alert {
                sound: false,
                tone: Tone::Marimba,
            },
            groups: Alert {
                sound: true,
                tone: Tone::Soft,
            },
            other_chats: false,
            popups: true,
            contacts_preview: Preview {
                text: true,
                image: false,
            },
            groups_preview: Preview {
                text: false,
                image: true,
            },
            preview_hidden: vec![
                ChatId::new("5511900000001@s.whatsapp.net"),
                ChatId::new("120363000000000001@g.us"),
            ],
            bubble_chats: vec![ChatId::new("5511900000001@s.whatsapp.net")],
            archived_mentions: true,
            custom_sound: Some("/home/ana/chime.ogg".into()),
            popup_style: super::PopupStyle::System,
            float_movable: false,
            float_place: Some((120.5, 640.0)),
            bubble_place: Some((900.5, 640.0)),
            sound_off: vec![ChatId::new("120363000000000001@g.us")],
            chat_tones: vec![(ChatId::new("5511900000001@s.whatsapp.net"), Tone::Soft)],
            chat_tone_files: vec![(
                ChatId::new("120363000000000001@g.us"),
                // A Windows path: drive colon, spaces and `=` in
                // the name all read back as they were written.
                PathBuf::from(r"C:\My Tones\ding=dong.mp3"),
            )],
        };
        assert_eq!(Preferences::parse(&preferences.format()), preferences);
    }

    #[test]
    fn a_bubble_chat_is_known_by_either_of_its_addresses() {
        let chosen = ChatId::new("5511900000001@s.whatsapp.net");
        let preferences = Preferences {
            bubble_chats: vec![chosen.clone()],
            ..Preferences::default()
        };
        assert!(preferences.bubbles(&[ChatId::new("1234@lid"), chosen]));
        assert!(!preferences.bubbles(&[ChatId::new("5511900000002@s.whatsapp.net")]));
        assert!(!Preferences::default().bubbles(&[ChatId::new("1234@lid")]));
        // A repeated or empty line in the file chooses it once.
        let read = Preferences::parse(
            "bubble_chat=5511900000001@s.whatsapp.net\nbubble_chat=5511900000001@s.whatsapp.net\nbubble_chat=\n",
        );
        assert_eq!(read.bubble_chats.len(), 1);
    }

    #[test]
    fn a_chats_own_file_is_known_by_either_address_and_wins_last() {
        let chosen = ChatId::new("5511900000001@s.whatsapp.net");
        let preferences = Preferences::parse(
            "chat_tone=5511900000001@s.whatsapp.net:soft\n\
             chat_tone_file=5511900000001@s.whatsapp.net|/home/ana/ding.mp3\n",
        );
        // The file, written last, lifts the built-in tone.
        assert_eq!(preferences.chat_tone(&[chosen.clone()]), None);
        assert_eq!(
            preferences.chat_tone_file(&[ChatId::new("1234@lid"), chosen.clone()]),
            Some(&PathBuf::from("/home/ana/ding.mp3"))
        );
        // And a built-in tone written after it lifts the file.
        let preferences = Preferences::parse(
            "chat_tone_file=5511900000001@s.whatsapp.net|/home/ana/ding.mp3\n\
             chat_tone=5511900000001@s.whatsapp.net:soft\n",
        );
        assert_eq!(preferences.chat_tone(&[chosen.clone()]), Some(Tone::Soft));
        assert_eq!(preferences.chat_tone_file(&[chosen]), None);
        // Garbled lines choose nothing.
        let preferences = Preferences::parse("chat_tone_file=|/x.mp3\nchat_tone_file=a@lid|\n");
        assert!(preferences.chat_tone_files.is_empty());
    }

    #[test]
    fn a_chats_tone_kept_under_every_address_reads_back_and_newest_wins() {
        // Chosen while the row carried both addresses, the tone
        // is kept under the LID and the phone number alike, so
        // either naming of the chat finds it after a restart.
        let preferences = Preferences {
            chat_tones: vec![
                (ChatId::new("1234@lid"), Tone::Soft),
                (ChatId::new("5511900000001@s.whatsapp.net"), Tone::Soft),
            ],
            chat_tone_files: vec![(ChatId::new("120363000000000001@g.us"), "/a/ding.mp3".into())],
            ..Preferences::default()
        };
        let read = Preferences::parse(&preferences.format());
        assert_eq!(read, preferences);
        assert_eq!(read.chat_tone(&[ChatId::new("1234@lid")]), Some(Tone::Soft));
        assert_eq!(
            read.chat_tone(&[ChatId::new("5511900000001@s.whatsapp.net")]),
            Some(Tone::Soft)
        );
        // Remade under the twin alone, the newer choice wins
        // over the older entry an arrival still names.
        let remade = Preferences {
            chat_tones: vec![
                (ChatId::new("1234@lid"), Tone::Bubble),
                (ChatId::new("5511900000001@s.whatsapp.net"), Tone::Marimba),
            ],
            ..Preferences::default()
        };
        assert_eq!(
            remade.chat_tone(&[
                ChatId::new("1234@lid"),
                ChatId::new("5511900000001@s.whatsapp.net"),
            ]),
            Some(Tone::Marimba)
        );
    }

    #[test]
    fn keeps_defaults_for_what_the_file_lacks_or_garbles() {
        let preferences = Preferences::parse("groups=off\nmessages_tone=kazoo\nvolume=11\n");
        assert!(!preferences.groups.sound);
        assert_eq!(preferences.messages, Alert::default());
        assert!(preferences.other_chats);
    }

    #[test]
    fn the_old_one_preview_choice_sets_all_four() {
        let preferences = Preferences::parse("previews=off\n");
        assert!(!preferences.shows_preview(false, false, &[]));
        assert!(!preferences.shows_preview(false, true, &[]));
        assert!(!preferences.shows_preview(true, false, &[]));
        assert!(!preferences.shows_preview(true, true, &[]));
        // A finer line after it wins for its own choice alone.
        let preferences = Preferences::parse("previews=off\ngroups_image=on\n");
        assert!(preferences.shows_preview(true, true, &[]));
        assert!(!preferences.shows_preview(true, false, &[]));
        assert!(!preferences.shows_preview(false, true, &[]));
    }

    #[test]
    fn text_and_image_are_chosen_apart_for_contacts_and_groups() {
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
        assert!(preferences.shows_preview(false, false, &[]));
        assert!(!preferences.shows_preview(false, true, &[]));
        assert!(!preferences.shows_preview(true, false, &[]));
        assert!(preferences.shows_preview(true, true, &[]));
    }

    #[test]
    fn a_hidden_chat_shows_neither_even_when_its_kind_may() {
        let hidden = ChatId::new("5511900000001@s.whatsapp.net");
        let preferences = Preferences {
            preview_hidden: vec![hidden.clone()],
            ..Preferences::default()
        };
        // Known by either of its addresses, text and image alike.
        let addresses = [ChatId::new("1234@lid"), hidden];
        assert!(!preferences.shows_preview(false, false, &addresses));
        assert!(!preferences.shows_preview(false, true, &addresses));
        assert!(preferences.shows_preview(
            false,
            false,
            &[ChatId::new("5511900000002@s.whatsapp.net")]
        ));
    }
}
