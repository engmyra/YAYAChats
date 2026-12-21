//! Who is typing or recording in the open chat, as the conversation shows
//! them, and how the user likes that shown.

use gpui::{App, AppContext as _, Context, SharedString};
use natizap_protocol::ChatId;
use natizap_ui::Tr as _;

use super::Pane;
use super::prefs::{AutoDownload, Backdrop, SpeechLanguage};
use super::{MessageLog, TypingIndicatorsChanged};
use natizap_protocol::Activity;

/// How the conversation shows who is typing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TypingLook {
    /// Their faces and first names.
    #[default]
    NamesAndFaces,
    /// Their faces alone.
    FacesOnly,
}

impl TypingLook {
    pub(super) const ALL: [Self; 2] = [Self::NamesAndFaces, Self::FacesOnly];

    /// How the settings file spells it.
    pub(super) fn key(self) -> &'static str {
        match self {
            Self::NamesAndFaces => "names",
            Self::FacesOnly => "faces",
        }
    }
}

/// Someone typing or recording.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Typer {
    pub(crate) id: ChatId,
    /// Their first name, or their number.
    pub(crate) name: SharedString,
    pub(crate) activity: Activity,
}

impl MessageLog {
    /// Who is typing or recording in the open chat, this account left out.
    pub(crate) fn typers(&self, pane: Pane, cx: &App) -> Vec<Typer> {
        if !self.prefs.typing_indicators {
            return Vec::new();
        }
        let protocol = self.protocol.read(cx);
        let Some(open) = self.open_chat(pane) else {
            return Vec::new();
        };
        self.typing
            .in_chat(&open.addresses)
            .into_iter()
            .filter(|(who, _)| !protocol.is_own(who))
            .map(|(who, activity)| Typer {
                name: self.first_name(pane, &who, cx),
                id: who,
                activity,
            })
            .collect()
    }

    /// What `person` is called, briefly: the first word of their saved or
    /// chosen name, else their number.
    fn first_name(&self, pane: Pane, person: &ChatId, cx: &App) -> SharedString {
        let phone = self
            .group(pane)
            .and_then(|group| group.phones.iter().find(|(other, _)| other == person))
            .map(|(_, phone)| phone);
        let known = self
            .names
            .get(person)
            .or_else(|| phone.and_then(|phone| self.names.get(phone)));
        known
            .and_then(|known| known.saved.as_deref().or(known.chosen.as_deref()))
            .and_then(|name| name.split_whitespace().next())
            .map(str::to_owned)
            .or_else(|| phone.unwrap_or(person).phone_number())
            .unwrap_or_else(|| cx.tr("Someone").to_owned())
            .into()
    }

    /// How the conversation shows who is typing.
    #[must_use]
    pub fn typing_look(&self) -> TypingLook {
        self.prefs.typing
    }

    /// Shows who is typing as `look` from now on, and keeps the choice.
    pub fn set_typing_look(&mut self, look: TypingLook, cx: &mut Context<Self>) {
        self.prefs.typing = look;
        self.keep_prefs(cx);
    }

    /// Whether who is typing or recording shows anywhere.
    #[must_use]
    pub fn typing_indicators(&self) -> bool {
        self.prefs.typing_indicators
    }

    /// Shows who is typing or recording from now on, or hides it
    /// in the chat list, the header and above the composer, and
    /// keeps the choice. Tracking itself never stops, so turning
    /// it back on shows whoever is typing at once. This computer
    /// never sends its own typing or recording presence either way.
    pub fn set_typing_indicators(&mut self, on: bool, cx: &mut Context<Self>) {
        self.prefs.typing_indicators = on;
        cx.emit(TypingIndicatorsChanged(on));
        self.keep_prefs(cx);
    }

    /// What draws behind the messages.
    #[must_use]
    pub fn backdrop(&self) -> Backdrop {
        self.prefs.backdrop
    }

    /// Draws `backdrop` behind the messages from now on, and keeps it.
    pub fn set_backdrop(&mut self, backdrop: Backdrop, cx: &mut Context<Self>) {
        self.prefs.backdrop = backdrop;
        self.keep_prefs(cx);
    }

    /// Whether messages wait a moment before going, to be taken back.
    #[must_use]
    pub fn undo_send(&self) -> bool {
        self.prefs.undo_send
    }

    /// Holds messages back a moment from now on, or not, and keeps it.
    pub fn set_undo_send(&mut self, undo: bool, cx: &mut Context<Self>) {
        self.prefs.undo_send = undo;
        self.keep_prefs(cx);
    }

    /// Which media downloads as soon as it shows in a chat.
    #[must_use]
    pub(crate) fn auto_download(&self) -> AutoDownload {
        self.prefs.auto_download
    }

    /// Downloads `taken` as soon as it shows from now on, and keeps it.
    pub(crate) fn set_auto_download(&mut self, taken: AutoDownload, cx: &mut Context<Self>) {
        self.prefs.auto_download = taken;
        self.keep_prefs(cx);
        // Old media the old settings refused is judged again
        // under the new ones, in the background.
        self.backfill_settings_changed(cx);
    }

    /// Whether misspelled words are underlined in the composer.
    #[must_use]
    pub fn spell_check(&self) -> bool {
        self.prefs.spell_check
    }

    /// Underlines misspelled words from now on, or not, and keeps it.
    pub fn set_spell_check(&mut self, on: bool, cx: &mut Context<Self>) {
        self.prefs.spell_check = on;
        self.keep_prefs(cx);
    }

    /// Whether completions are offered over the composer while typing.
    #[must_use]
    pub fn typing_suggestions(&self) -> bool {
        self.prefs.typing_suggestions
    }

    /// Offers completions while typing from now on, or not, and keeps it.
    pub fn set_typing_suggestions(&mut self, on: bool, cx: &mut Context<Self>) {
        self.prefs.typing_suggestions = on;
        self.keep_prefs(cx);
    }

    /// Where this account's learned words are kept, beside its chat
    /// settings, so each account learns its own.
    #[must_use]
    pub(crate) fn learned_words_path(&self) -> std::path::PathBuf {
        self.settings_path.with_file_name("learned-words.txt")
    }

    /// The language voice notes are transcribed in.
    #[must_use]
    pub(crate) fn speech_language(&self) -> SpeechLanguage {
        self.prefs.speech
    }

    /// Transcribes voice notes in `language` from now on, and keeps it.
    pub(crate) fn set_speech_language(&mut self, language: SpeechLanguage, cx: &mut Context<Self>) {
        self.prefs.speech = language;
        self.keep_prefs(cx);
    }

    pub(super) fn keep_prefs(&mut self, cx: &mut Context<Self>) {
        let (path, text) = (self.settings_path.clone(), self.prefs.format());
        cx.background_spawn(async move {
            if let Err(error) = std::fs::write(&path, text) {
                tracing::warn!(%error, "could not keep the chat settings");
            }
        })
        .detach();
        cx.notify();
    }
}
