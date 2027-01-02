//! How the user likes the conversation shown, kept in the chat settings
//! file as `key=value` lines, so a key this version does not know stays
//! harmless.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use natizap_protocol::ContentKind;

use super::typing::TypingLook;

/// What draws behind the messages.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Backdrop {
    /// The pane's colour alone.
    #[default]
    Plain,
    /// A faint grid of dots.
    Dots,
}

impl Backdrop {
    const ALL: [Self; 2] = [Self::Plain, Self::Dots];

    fn key(self) -> &'static str {
        match self {
            Self::Plain => "plain",
            Self::Dots => "dots",
        }
    }
}

/// The language voice notes are transcribed in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum SpeechLanguage {
    /// Told from each note, which goes wrong on short ones.
    #[default]
    Auto,
    Portuguese,
    English,
    Spanish,
    Arabic,
}

impl SpeechLanguage {
    pub(crate) const ALL: [Self; 5] = [
        Self::Auto,
        Self::Portuguese,
        Self::English,
        Self::Spanish,
        Self::Arabic,
    ];

    fn key(self) -> &'static str {
        self.code().unwrap_or("auto")
    }

    /// The ISO 639-1 code the speech model takes, `None` to tell it.
    pub(crate) fn code(self) -> Option<&'static str> {
        match self {
            Self::Auto => None,
            Self::Portuguese => Some("pt"),
            Self::English => Some("en"),
            Self::Spanish => Some("es"),
            Self::Arabic => Some("ar"),
        }
    }

    /// How the settings name it, each in its own language.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Portuguese => "Português",
            Self::English => "English",
            Self::Spanish => "Español",
            Self::Arabic => "العربية",
        }
    }
}

/// How old a message may be and still download on its own; anything
/// older waits until the reader opens it, so scrolling back does not
/// pull old files.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum AutoAge {
    /// Only messages that arrive while natizap runs.
    NewOnly,
    /// Sent in the last day.
    Day,
    /// Sent in the last week.
    Week,
    /// Sent in the last month.
    Month,
    /// However old.
    #[default]
    NoLimit,
}

impl AutoAge {
    pub(crate) const ALL: [Self; 5] = [
        Self::NewOnly,
        Self::Day,
        Self::Week,
        Self::Month,
        Self::NoLimit,
    ];

    fn key(self) -> &'static str {
        match self {
            Self::NewOnly => "new",
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
            Self::NoLimit => "all",
        }
    }

    /// How the settings name it.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::NewOnly => "New messages only",
            Self::Day => "Last day",
            Self::Week => "Last week",
            Self::Month => "Last month",
            Self::NoLimit => "No limit",
        }
    }

    /// Whether a message sent at `sent_at` (Unix seconds) is young
    /// enough at `now`, natizap having opened at `opened_at`.
    pub(crate) fn takes(self, sent_at: i64, now: i64, opened_at: i64) -> bool {
        let span = match self {
            // A little grace, for a message sent as natizap opened.
            Self::NewOnly => return sent_at >= opened_at - 300,
            Self::Day => 24 * 60 * 60,
            Self::Week => 7 * 24 * 60 * 60,
            Self::Month => 30 * 24 * 60 * 60,
            Self::NoLimit => return true,
        };
        sent_at >= now - span
    }
}

/// Files larger than this (130 MiB) never download on their own; a
/// press fetches them whatever their size.
pub(crate) const AUTO_SIZE_LIMIT: u64 = 130 * 1024 * 1024;

/// Whether this account's media downloads as soon as it shows, and which
/// kinds; the rest waits for a click, as the phone's automatic download
/// settings do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AutoDownload {
    /// The account's own switch: off, nothing starts by itself in a
    /// chat that follows the account setting.
    pub(crate) enabled: bool,
    /// Photos.
    pub(crate) photos: bool,
    /// Stickers.
    pub(crate) stickers: bool,
    /// GIFs, video notes and short videos with nothing else to show.
    pub(crate) videos: bool,
    /// Documents and other files.
    pub(crate) documents: bool,
    /// Voice notes and audio files.
    pub(crate) voice: bool,
    /// How old a message may be and still start on its own.
    pub(crate) age: AutoAge,
}

impl Default for AutoDownload {
    fn default() -> Self {
        Self {
            enabled: true,
            photos: true,
            stickers: true,
            videos: true,
            documents: true,
            voice: true,
            age: AutoAge::default(),
        }
    }
}

impl AutoDownload {
    /// Whether media of `kind` downloads as soon as it shows, in a chat
    /// that follows the account setting.
    pub(crate) fn takes(self, kind: ContentKind) -> bool {
        self.enabled
            && match kind {
                ContentKind::Photo => self.photos,
                ContentKind::Sticker => self.stickers,
                ContentKind::Video => self.videos,
                ContentKind::Document => self.documents,
                ContentKind::VoiceMessage | ContentKind::Audio => self.voice,
                _ => false,
            }
    }

    fn parse(value: &str) -> Self {
        // `off` first means the account switch is off; the kinds after
        // it are kept for when it comes back on. A file from before the
        // switch existed names only kinds, and means on.
        let (enabled, kinds) = match value.strip_prefix("off") {
            Some(rest) => (false, rest.trim_start_matches(',')),
            None => (true, value),
        };
        let kinds: Vec<&str> = kinds.split(',').map(str::trim).collect();
        Self {
            enabled,
            photos: kinds.contains(&"photos"),
            stickers: kinds.contains(&"stickers"),
            videos: kinds.contains(&"videos"),
            documents: kinds.contains(&"documents"),
            voice: kinds.contains(&"voice"),
            age: AutoAge::default(),
        }
    }

    fn key(self) -> String {
        let mut parts: Vec<&str> = Vec::new();
        if !self.enabled {
            parts.push("off");
        }
        parts.extend(
            [
                (self.photos, "photos"),
                (self.stickers, "stickers"),
                (self.videos, "videos"),
                (self.documents, "documents"),
                (self.voice, "voice"),
            ]
            .into_iter()
            .filter_map(|(on, name)| on.then_some(name)),
        );
        parts.join(",")
    }
}

/// The language messages are translated into.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum TranslateTarget {
    /// Arabic becomes English and anything else Arabic, by the script
    /// the message is written in.
    #[default]
    Auto,
    English,
    Arabic,
    /// The interface's language, as translation first worked.
    Interface,
}

impl TranslateTarget {
    pub(crate) const ALL: [Self; 4] = [Self::Auto, Self::English, Self::Arabic, Self::Interface];

    fn key(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::English => "en",
            Self::Arabic => "ar",
            Self::Interface => "interface",
        }
    }

    /// How the settings name it; Arabic in its own language.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto (Arabic / English)",
            Self::English => "English",
            Self::Arabic => "العربية",
            Self::Interface => "Interface language",
        }
    }
}

/// Where new media lives: normal account/chat/date folders
/// (default), or a hashed app cache with no names or extensions,
/// exported back to normal folders when needed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum MediaStorage {
    #[default]
    Folder,
    Hashed,
}

impl MediaStorage {
    pub(crate) const ALL: [Self; 2] = [Self::Folder, Self::Hashed];
    fn key(self) -> &'static str {
        match self {
            Self::Folder => "folder",
            Self::Hashed => "hashed",
        }
    }
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Folder => "Download folder",
            Self::Hashed => "Hashed app cache",
        }
    }
}

/// One smart-reply template the user keeps: when an incoming message
/// holds `trigger` (any case), `reply` is offered as a chip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SmartTemplate {
    pub(crate) trigger: String,
    pub(crate) reply: String,
}

/// The templates kept before the user edits any.
fn default_smart_templates() -> Vec<SmartTemplate> {
    [
        ("price", "Please send me the price."),
        ("السعر", "من فضلك أرسل لي السعر."),
        ("invoice", "Please send the invoice."),
        ("الفاتورة", "من فضلك أرسل الفاتورة."),
        ("site", "I will check on site and confirm."),
        ("الموقع", "سأتحقق في الموقع وأؤكد لك."),
    ]
    .into_iter()
    .map(|(trigger, reply)| SmartTemplate {
        trigger: trigger.to_owned(),
        reply: reply.to_owned(),
    })
    .collect()
}

/// Every chat setting, read and written together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ChatPrefs {
    pub(super) typing: TypingLook,
    /// Who is typing or recording shows in the list, header and chat.
    pub(super) typing_indicators: bool,
    pub(super) backdrop: Backdrop,
    /// Messages wait a moment before going, so they can be taken back.
    pub(super) undo_send: bool,
    /// The language voice notes are transcribed in.
    pub(super) speech: SpeechLanguage,
    /// Misspelled words are underlined in the composer.
    pub(super) spell_check: bool,
    /// Completions are offered over the composer while typing, from
    /// this account's learned words and the bundled list, all local.
    pub(super) typing_suggestions: bool,
    /// Photos are read, so a search finds them by their words.
    pub(super) photo_text: bool,
    /// Which media downloads as soon as it shows.
    pub(super) auto_download: AutoDownload,
    /// The folder downloads live in when the user chose one, under
    /// the account's number, the chat, the message's date
    /// and its `Download` or `Sent` folder; with none chosen they
    /// live in `Downloads/YAYAChats` in the same shape.
    pub(super) media_copies: Option<PathBuf>,
    /// Folder (default) or hashed cache for new media.
    pub(super) media_storage: MediaStorage,
    /// Chosen hashed-cache folder; none is the data folder's
    /// `media-cache`.
    pub(super) media_cache: Option<PathBuf>,
    /// The user has answered where media goes (default included),
    /// so linking does not ask again.
    pub(super) media_folder_chosen: bool,
    /// A backup restore has actually been put in place and this
    /// account has not linked since. This is deliberately separate
    /// from `media_folder_chosen`: choosing (or keeping) a media
    /// folder at log out is not a restore, and must not hide the
    /// restore options or claim that a backup was restored.
    pub(super) restore_done: bool,
    /// A view-once photo or video this account sends is also kept
    /// in the chat's `Sent` folder. On unless turned off: the
    /// sender keeping their own copy is the user's choice, and
    /// turning it off removes nothing already kept.
    pub(super) keep_view_once_sent: bool,
    /// The language messages are translated into.
    pub(super) translate_target: TranslateTarget,
    /// Messages translate by Google's free online service, the
    /// text leaving the computer, instead of by the local models.
    /// Off by default: translation is the user's choice to enable,
    /// and no model downloads until they ask to translate. An
    /// explicit `online_translate=on` already kept is preserved.
    pub(super) online_translate: bool,
    /// The user has been told online translation sends message text
    /// to Google and agreed: the first manual translation asks,
    /// and auto-translate sends nothing online before that. Kept
    /// under its own key: agreeing to Microsoft, the provider
    /// before, is not agreeing to Google, so the question is asked
    /// once more after the change.
    pub(super) online_translate_seen: bool,
    /// Chats whose incoming messages translate on their own, by address.
    pub(super) auto_translate: HashSet<String>,
    /// Smart reply chips are offered over the composer.
    pub(super) smart_replies: bool,
    /// Chats with no smart reply chips, by address.
    pub(super) smart_replies_off: HashSet<String>,
    /// The user's smart-reply templates, in the order kept.
    pub(super) smart_templates: Vec<SmartTemplate>,
    /// The templates are the user's own, not the defaults: only then
    /// are they written, so better defaults reach everyone else.
    pub(super) smart_templates_custom: bool,
    /// Each chat's date filter rule, by chat address: kept until
    /// the user resets it in that chat. Quick filters are rules
    /// ("today"), not dates, so they roll over midnight.
    pub(super) date_filters: HashMap<String, String>,
}

impl Default for ChatPrefs {
    fn default() -> Self {
        Self {
            typing: TypingLook::default(),
            typing_indicators: true,
            backdrop: Backdrop::default(),
            undo_send: false,
            speech: SpeechLanguage::default(),
            spell_check: true,
            typing_suggestions: true,
            photo_text: false,
            auto_download: AutoDownload::default(),
            media_copies: None,
            media_storage: MediaStorage::default(),
            media_cache: None,
            media_folder_chosen: false,
            restore_done: false,
            keep_view_once_sent: true,
            translate_target: TranslateTarget::default(),
            online_translate: false,
            online_translate_seen: false,
            auto_translate: HashSet::new(),
            smart_replies: true,
            smart_replies_off: HashSet::new(),
            smart_templates: default_smart_templates(),
            smart_templates_custom: false,
            date_filters: HashMap::new(),
        }
    }
}

impl ChatPrefs {
    /// The settings kept at `path`; the defaults for any it keeps none of.
    pub(super) fn read(path: &Path) -> Self {
        Self::parse(&std::fs::read_to_string(path).unwrap_or_default())
    }

    fn parse(text: &str) -> Self {
        let value = |wanted: &str| {
            text.lines()
                .filter_map(|line| line.split_once('='))
                .find(|(key, _)| key.trim() == wanted)
                .map(|(_, value)| value.trim().to_owned())
        };
        let chats = |wanted: &str| -> HashSet<String> {
            value(wanted)
                .map(|value| {
                    value
                        .split(',')
                        .map(str::trim)
                        .filter(|chat| !chat.is_empty())
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default()
        };
        Self {
            typing: value("typing")
                .and_then(|value| TypingLook::ALL.into_iter().find(|look| look.key() == value))
                .unwrap_or_default(),
            // On unless turned off, files written before it existed too.
            typing_indicators: value("typing_indicators").is_none_or(|value| value != "off"),
            backdrop: value("backdrop")
                .and_then(|value| Backdrop::ALL.into_iter().find(|look| look.key() == value))
                .unwrap_or_default(),
            undo_send: value("undo").is_some_and(|value| value == "on"),
            speech: value("speech")
                .and_then(|value| {
                    SpeechLanguage::ALL
                        .into_iter()
                        .find(|language| language.key() == value)
                })
                .unwrap_or_default(),
            // On unless turned off, files written before it existed too.
            spell_check: value("spelling").is_none_or(|value| value != "off"),
            // On unless turned off, files written before it existed too.
            typing_suggestions: value("typing_suggestions").is_none_or(|value| value != "off"),
            photo_text: value("photo_text").is_some_and(|value| value == "on"),
            // Everything, as before the setting existed, until it is written.
            auto_download: {
                let mut taken = value("autodownload")
                    .map_or_else(AutoDownload::default, |value| AutoDownload::parse(&value));
                taken.age = value("autodownload_age")
                    .and_then(|value| AutoAge::ALL.into_iter().find(|age| age.key() == value))
                    .unwrap_or_default();
                taken
            },
            media_copies: value("media_copies")
                .filter(|folder| !folder.is_empty())
                .map(PathBuf::from),
            media_storage: value("media_storage")
                .and_then(|value| MediaStorage::ALL.into_iter().find(|m| m.key() == value))
                .unwrap_or_default(),
            media_cache: value("media_cache")
                .filter(|folder| !folder.is_empty())
                .map(PathBuf::from),
            media_folder_chosen: value("media_folder_chosen").is_some_and(|v| v == "on"),
            restore_done: value("restore_done").is_some_and(|v| v == "on"),
            keep_view_once_sent: value("keep_view_once_sent").is_none_or(|value| value != "off"),
            translate_target: value("translate_target")
                .and_then(|value| {
                    TranslateTarget::ALL
                        .into_iter()
                        .find(|target| target.key() == value)
                })
                .unwrap_or_default(),
            // Off unless explicitly turned on; a kept explicit
            // choice (on or off) is preserved as written.
            online_translate: value("online_translate").is_some_and(|value| value == "on"),
            online_translate_seen: value("online_translate_google_seen")
                .is_some_and(|value| value == "on"),
            auto_translate: chats("auto_translate"),
            // On unless turned off, files written before it existed too.
            smart_replies: value("smart_replies").is_none_or(|value| value != "off"),
            smart_replies_off: chats("smart_replies_off"),
            // No marker means the templates were never edited, so the
            // defaults stand; with it, the lines after it are the list,
            // empty included. A template is `trigger<TAB>reply`, kept on
            // its own line so commas and equals signs stay free in it.
            smart_templates_custom: value("smart_templates").is_some(),
            smart_templates: if value("smart_templates").is_some() {
                text.lines()
                    .filter_map(|line| line.split_once('='))
                    .filter(|(key, _)| key.trim() == "smart_template")
                    .filter_map(|(_, kept)| kept.split_once('\t'))
                    .map(|(trigger, reply)| SmartTemplate {
                        trigger: trigger.trim().to_owned(),
                        reply: reply.trim().to_owned(),
                    })
                    .filter(|template| !template.trigger.is_empty() && !template.reply.is_empty())
                    .collect()
            } else {
                default_smart_templates()
            },
            // One line per filtered chat: `date_filter=<chat><TAB><rule>`.
            date_filters: text
                .lines()
                .filter_map(|line| line.split_once('='))
                .filter(|(key, _)| key.trim() == "date_filter")
                .filter_map(|(_, kept)| kept.split_once('\t'))
                .map(|(chat, rule)| (chat.trim().to_owned(), rule.trim().to_owned()))
                .filter(|(chat, rule)| !chat.is_empty() && !rule.is_empty())
                .collect(),
        }
    }

    /// The file's text.
    pub(super) fn format(&self) -> String {
        let chats = |chats: &HashSet<String>| {
            let mut chats: Vec<&str> = chats.iter().map(String::as_str).collect();
            chats.sort_unstable();
            chats.join(",")
        };
        let mut text = format!(
            "typing={}\ntyping_indicators={}\nbackdrop={}\nundo={}\nspeech={}\nspelling={}\ntyping_suggestions={}\nphoto_text={}\nautodownload={}\nautodownload_age={}\nmedia_copies={}\nmedia_storage={}\nmedia_cache={}\nmedia_folder_chosen={}\nrestore_done={}\nkeep_view_once_sent={}\ntranslate_target={}\nonline_translate={}\nonline_translate_google_seen={}\nauto_translate={}\nsmart_replies={}\nsmart_replies_off={}\n",
            self.typing.key(),
            if self.typing_indicators { "on" } else { "off" },
            self.backdrop.key(),
            if self.undo_send { "on" } else { "off" },
            self.speech.key(),
            if self.spell_check { "on" } else { "off" },
            if self.typing_suggestions { "on" } else { "off" },
            if self.photo_text { "on" } else { "off" },
            self.auto_download.key(),
            self.auto_download.age.key(),
            self.media_copies
                .as_deref()
                .map_or_else(String::new, |folder| folder.display().to_string()),
            self.media_storage.key(),
            self.media_cache
                .as_deref()
                .map_or_else(String::new, |folder| folder.display().to_string()),
            if self.media_folder_chosen {
                "on"
            } else {
                "off"
            },
            if self.restore_done { "on" } else { "off" },
            if self.keep_view_once_sent {
                "on"
            } else {
                "off"
            },
            self.translate_target.key(),
            if self.online_translate { "on" } else { "off" },
            if self.online_translate_seen {
                "on"
            } else {
                "off"
            },
            chats(&self.auto_translate),
            if self.smart_replies { "on" } else { "off" },
            chats(&self.smart_replies_off),
        );
        let mut filtered: Vec<(&String, &String)> = self.date_filters.iter().collect();
        filtered.sort();
        for (chat, rule) in filtered {
            text.push_str(&format!("date_filter={chat}\t{rule}\n"));
        }
        if self.smart_templates_custom {
            text.push_str("smart_templates=custom\n");
        }
        for template in self
            .smart_templates
            .iter()
            .filter(|_| self.smart_templates_custom)
        {
            // One line each: a newline in a reply would read back as a
            // setting of its own, so it is kept as a space.
            text.push_str(&format!(
                "smart_template={}\t{}\n",
                template.trigger.replace(['\n', '\t'], " "),
                template.reply.replace(['\n', '\t'], " "),
            ));
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_back_what_it_writes_and_defaults_the_rest() {
        let prefs = ChatPrefs {
            typing: TypingLook::FacesOnly,
            typing_indicators: false,
            backdrop: Backdrop::Dots,
            undo_send: true,
            speech: SpeechLanguage::Portuguese,
            spell_check: false,
            typing_suggestions: false,
            photo_text: true,
            auto_download: AutoDownload {
                enabled: false,
                photos: false,
                stickers: true,
                videos: false,
                documents: true,
                voice: false,
                age: AutoAge::Week,
            },
            media_copies: Some(PathBuf::from("/home/ana/WhatsApp files=all")),
            media_storage: MediaStorage::Hashed,
            media_cache: Some(PathBuf::from("D:\\WA_cache")),
            media_folder_chosen: true,
            restore_done: true,
            keep_view_once_sent: false,
            translate_target: TranslateTarget::Arabic,
            online_translate: false,
            online_translate_seen: true,
            auto_translate: ["5511@s.whatsapp.net".to_owned()].into(),
            smart_replies: false,
            smart_replies_off: ["5522@s.whatsapp.net".to_owned()].into(),
            smart_templates: vec![SmartTemplate {
                trigger: "price".to_owned(),
                reply: "It is R$ 10, = final".to_owned(),
            }],
            smart_templates_custom: true,
            date_filters: [("5511@s.whatsapp.net".to_owned(), "today".to_owned())].into(),
        };
        assert_eq!(ChatPrefs::parse(&prefs.format()), prefs);
        // A kept media folder is not a restore.
        let kept_folder = ChatPrefs::parse("media_copies=D:\\WA_Data\nmedia_folder_chosen=on\n");
        assert!(kept_folder.media_folder_chosen);
        assert!(!kept_folder.restore_done);
        // Agreeing to Microsoft, the old provider, does not agree
        // to Google: the old key reads back as not asked yet.
        assert!(!ChatPrefs::parse("online_translate_seen=on\n").online_translate_seen);
        // Files written before the backdrop existed.
        assert_eq!(
            ChatPrefs::parse("typing=faces\n"),
            ChatPrefs {
                typing: TypingLook::FacesOnly,
                typing_indicators: true,
                backdrop: Backdrop::Plain,
                undo_send: false,
                speech: SpeechLanguage::Auto,
                spell_check: true,
                typing_suggestions: true,
                photo_text: false,
                auto_download: AutoDownload::default(),
                media_copies: None,
                media_storage: MediaStorage::Folder,
                media_cache: None,
                media_folder_chosen: false,
                restore_done: false,
                keep_view_once_sent: true,
                translate_target: TranslateTarget::Auto,
                online_translate: false,
                online_translate_seen: false,
                auto_translate: HashSet::new(),
                smart_replies: true,
                smart_replies_off: HashSet::new(),
                smart_templates: default_smart_templates(),
                smart_templates_custom: false,
                date_filters: HashMap::new(),
            }
        );
        // Until written, every kind downloads on its own, documents
        // and voice included, as before the setting existed.
        let taken = AutoDownload::default();
        assert!(taken.takes(ContentKind::Document));
        assert!(taken.takes(ContentKind::VoiceMessage));
        // Every kind turned off is kept as such, not read back as the default.
        let none = ChatPrefs {
            auto_download: AutoDownload {
                enabled: true,
                photos: false,
                stickers: false,
                videos: false,
                documents: false,
                voice: false,
                age: AutoAge::default(),
            },
            ..ChatPrefs::default()
        };
        assert_eq!(ChatPrefs::parse(&none.format()), none);
        assert_eq!(AUTO_SIZE_LIMIT, 130 * 1024 * 1024);
    }
}
