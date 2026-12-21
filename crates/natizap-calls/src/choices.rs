//! What the user chose for calls: the ringtone, the microphone, speaker
//! and camera, how loud each person plays, and where the ringing card
//! sits. Kept in a small text file
//! of `key=value` lines, so it reads back across versions.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use gpui::{App, AppContext as _};
use natizap_playback::CallDevices;

use crate::ringtone::Ringtone;
use crate::volume::Loudness;

/// Where a person's loudness is kept: this, then their address.
const LOUDNESS: &str = "loudness.";

/// The language live captions (CC) listen in, by its exact ISO 639-1
/// code. `Auto` keeps the old behaviour: the interface language's code
/// (`en`, or `pt` for `pt-BR`). An explicit code wins, so an Arabic call
/// is heard as Arabic (`ar`) even with an English interface.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CaptionsLanguage {
    #[default]
    Auto,
    Arabic,
    English,
    Portuguese,
    Spanish,
}

impl CaptionsLanguage {
    pub const ALL: [Self; 5] = [
        Self::Auto,
        Self::Arabic,
        Self::English,
        Self::Portuguese,
        Self::Spanish,
    ];

    /// The exact code kept in `calls.conf` and handed to the speech
    /// model; `None` for Auto, which follows the interface.
    #[must_use]
    pub fn code(self) -> Option<&'static str> {
        match self {
            Self::Auto => None,
            Self::Arabic => Some("ar"),
            Self::English => Some("en"),
            Self::Portuguese => Some("pt"),
            Self::Spanish => Some("es"),
        }
    }

    fn key(self) -> &'static str {
        self.code().unwrap_or("auto")
    }

    fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|language| language.key() == key)
    }

    /// How the settings name it, in its own language, code shown.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto (interface language)",
            Self::Arabic => "العربية (ar)",
            Self::English => "English (en)",
            Self::Portuguese => "Português (pt)",
            Self::Spanish => "Español (es)",
        }
    }
}

/// The user's choices for calls.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Choices {
    pub(crate) ringtone: Ringtone,
    /// A sound file the user chose to ring with instead of a
    /// built-in ringtone; choosing a built-in clears it.
    pub(crate) ringtone_file: Option<PathBuf>,
    /// A call ringing shows as a floating box over the clock instead
    /// of a system notification. On until the user turns it off.
    pub(crate) floating_ring: bool,
    /// Every incoming call is turned down at once, without ringing
    /// or showing. Off until the user turns it on.
    pub(crate) block_calls: bool,
    pub(crate) devices: CallDevices,
    /// How loud people play, by address; as sent for everyone else.
    pub(crate) loudness: BTreeMap<String, Loudness>,
    /// Where the user put the ringing card, as fractions of the room it
    /// has across and down; the middle until they move it.
    pub(crate) ring_card: Option<(f32, f32)>,
    /// How tall the user made the docked call, if they resized it.
    pub(crate) docked_height: Option<f32>,
    /// How wide the user made the floating call, if they resized it.
    pub(crate) floating_width: Option<f32>,
    /// Where the user left the call's small floating window, as screen
    /// coordinates, which a screen left of or above the main one makes
    /// negative.
    pub(crate) mini_place: Option<(f32, f32)>,
    /// Where the user left the floating ringing box, as screen
    /// coordinates, which a screen left of or above the main one makes
    /// negative.
    pub(crate) ring_place: Option<(f32, f32)>,
    /// The folder recordings go into, if one was chosen for them;
    /// else the download folder, else natizap's data folder.
    pub(crate) recording_folder: Option<PathBuf>,
    /// Record every call once it is under way, without being asked
    /// each time. Off until the user turns it on.
    pub(crate) auto_record: bool,
    /// The note about recording lawfully was shown and the user
    /// asked not to see it again (or turned auto-record on, whose
    /// settings say the same).
    pub(crate) recording_note_seen: bool,
    /// Send the other end a message saying the call is being
    /// recorded, when a recording starts.
    pub(crate) recording_announce: bool,
    /// What that message says, when the user wrote their own.
    pub(crate) recording_announcement: Option<String>,
    /// Answer an incoming call by itself, play the recorded
    /// message to the caller, then hang up. Off until turned on.
    pub(crate) recorded_message: bool,
    /// The audio file played as that message, chosen or recorded
    /// in the settings.
    pub(crate) recorded_message_file: Option<PathBuf>,
    /// Every message file kept to choose from: custom audio files
    /// the user picked and ones recorded here. The one above is
    /// the one played; it is always in this list when set.
    pub(crate) recorded_message_files: Vec<PathBuf>,
    /// The language live captions listen in, by exact code.
    pub(crate) captions_language: CaptionsLanguage,
}

impl Default for Choices {
    fn default() -> Self {
        Self {
            ringtone: Ringtone::default(),
            ringtone_file: None,
            floating_ring: true,
            block_calls: false,
            devices: CallDevices::default(),
            loudness: BTreeMap::new(),
            ring_card: None,
            docked_height: None,
            floating_width: None,
            mini_place: None,
            ring_place: None,
            recording_folder: None,
            auto_record: false,
            recording_note_seen: false,
            // Saying so is the default; keeping quiet is chosen.
            recording_announce: true,
            recording_announcement: None,
            recorded_message: false,
            recorded_message_file: None,
            recorded_message_files: Vec::new(),
            captions_language: CaptionsLanguage::default(),
        }
    }
}

impl Choices {
    /// What the file at `path` holds, or the defaults when it holds nothing
    /// or cannot be read.
    pub(crate) fn read(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(&text),
            Err(error) => {
                if error.kind() != std::io::ErrorKind::NotFound {
                    tracing::warn!(%error, "could not read the call settings");
                }
                Self::default()
            }
        }
    }

    /// Keeps these choices in the file at `path`, off the UI thread.
    pub(crate) fn write(&self, path: PathBuf, cx: &App) {
        let text = self.format();
        cx.background_spawn(async move {
            if let Err(error) = std::fs::write(&path, text) {
                tracing::warn!(%error, "could not keep the call settings");
            }
        })
        .detach();
    }

    /// The file's `text`. Unknown lines, such as ones a newer version
    /// wrote, are skipped, and missing ones keep their default.
    fn parse(text: &str) -> Self {
        let mut choices = Self::default();
        // Only the first `=` splits: device keys hold some themselves.
        for (key, value) in text
            .lines()
            .filter_map(|line| line.split_once('='))
            .map(|(key, value)| (key.trim(), value.trim()))
            .filter(|(_, value)| !value.is_empty())
        {
            match key {
                "captions_language" => {
                    if let Some(language) = CaptionsLanguage::from_key(value) {
                        choices.captions_language = language;
                    }
                }
                "floating_ring" => choices.floating_ring = value == "yes",
                "block_calls" => choices.block_calls = value == "yes",
                "ringtone" => {
                    if let Some(ringtone) = Ringtone::from_key(value) {
                        choices.ringtone = ringtone;
                    }
                }
                "ringtone_file" => choices.ringtone_file = Some(PathBuf::from(value)),
                "microphone" => choices.devices.microphone = Some(value.to_owned()),
                "speaker" => choices.devices.speaker = Some(value.to_owned()),
                "camera" => choices.devices.camera = Some(value.to_owned()),
                "ring_card" => choices.ring_card = fractions(value),
                "docked_height" => choices.docked_height = length(value),
                "floating_width" => choices.floating_width = length(value),
                "mini_call" => choices.mini_place = place(value),
                "ring_call" => choices.ring_place = place(value),
                "recording_folder" => choices.recording_folder = Some(PathBuf::from(value)),
                "auto_record" => choices.auto_record = value == "yes",
                "recording_note_seen" => choices.recording_note_seen = value == "yes",
                "recording_announce" => choices.recording_announce = value == "yes",
                "recording_announcement" => {
                    choices.recording_announcement = Some(value.to_owned());
                }
                "recorded_message" => choices.recorded_message = value == "yes",
                "recorded_message_file" => {
                    choices.recorded_message_file = Some(PathBuf::from(value));
                }
                "recorded_message_files" => {
                    let file = PathBuf::from(value);
                    if !choices.recorded_message_files.contains(&file) {
                        choices.recorded_message_files.push(file);
                    }
                }
                _ => {
                    if let (Some(person), Ok(percent)) =
                        (key.strip_prefix(LOUDNESS), value.parse::<u16>())
                    {
                        choices
                            .loudness
                            .insert(person.to_owned(), Loudness::new(percent));
                    }
                }
            }
        }
        // A message file kept before the list existed joins it.
        if let Some(file) = &choices.recorded_message_file
            && !choices.recorded_message_files.contains(file)
        {
            choices.recorded_message_files.push(file.clone());
        }
        choices
    }

    fn format(&self) -> String {
        let mut text = format!("ringtone={}\n", self.ringtone.key());
        let _ = writeln!(text, "captions_language={}", self.captions_language.key());
        if let Some(file) = &self.ringtone_file {
            let _ = writeln!(text, "ringtone_file={}", file.display());
        }
        let _ = writeln!(
            text,
            "floating_ring={}",
            if self.floating_ring { "yes" } else { "no" }
        );
        let _ = writeln!(
            text,
            "block_calls={}",
            if self.block_calls { "yes" } else { "no" }
        );
        let devices = &self.devices;
        for (key, device) in [
            ("microphone", &devices.microphone),
            ("speaker", &devices.speaker),
            ("camera", &devices.camera),
        ] {
            if let Some(device) = device {
                // Writing to a String cannot fail.
                let _ = writeln!(text, "{key}={device}");
            }
        }
        if let Some((across, down)) = self.ring_card {
            let _ = writeln!(text, "ring_card={across},{down}");
        }
        for (key, length) in [
            ("docked_height", self.docked_height),
            ("floating_width", self.floating_width),
        ] {
            if let Some(length) = length {
                let _ = writeln!(text, "{key}={length}");
            }
        }
        if let Some((x, y)) = self.mini_place {
            let _ = writeln!(text, "mini_call={x},{y}");
        }
        if let Some((x, y)) = self.ring_place {
            let _ = writeln!(text, "ring_call={x},{y}");
        }
        if let Some(folder) = &self.recording_folder {
            let _ = writeln!(text, "recording_folder={}", folder.display());
        }
        for (key, on) in [
            ("auto_record", self.auto_record),
            ("recording_note_seen", self.recording_note_seen),
            ("recording_announce", self.recording_announce),
        ] {
            let _ = writeln!(text, "{key}={}", if on { "yes" } else { "no" });
        }
        if let Some(announcement) = &self.recording_announcement {
            let _ = writeln!(text, "recording_announcement={announcement}");
        }
        let _ = writeln!(
            text,
            "recorded_message={}",
            if self.recorded_message { "yes" } else { "no" }
        );
        if let Some(file) = &self.recorded_message_file {
            let _ = writeln!(text, "recorded_message_file={}", file.display());
        }
        for file in &self.recorded_message_files {
            let _ = writeln!(text, "recorded_message_files={}", file.display());
        }
        for (person, loudness) in &self.loudness {
            if *loudness != Loudness::SENT {
                let _ = writeln!(text, "{LOUDNESS}{person}={}", loudness.percent());
            }
        }
        text
    }
}

/// A length in pixels, more than nothing.
fn length(value: &str) -> Option<f32> {
    value
        .parse::<f32>()
        .ok()
        .filter(|length| length.is_finite() && *length > 0.0)
}

/// A place on the screen, `x,y`, either of them possibly negative.
fn place(value: &str) -> Option<(f32, f32)> {
    let (x, y) = value.split_once(',')?;
    let coordinate = |text: &str| {
        text.trim()
            .parse::<f32>()
            .ok()
            .filter(|coordinate| coordinate.is_finite())
    };
    Some((coordinate(x)?, coordinate(y)?))
}

/// Two fractions, `across,down`, each from 0 to 1.
fn fractions(value: &str) -> Option<(f32, f32)> {
    let (across, down) = value.split_once(',')?;
    let fraction = |text: &str| {
        text.trim()
            .parse::<f32>()
            .ok()
            .filter(|fraction| (0.0..=1.0).contains(fraction))
    };
    Some((fraction(across)?, fraction(down)?))
}

#[cfg(test)]
mod tests {
    use natizap_playback::CallDevices;

    use super::Choices;
    use crate::ringtone::Ringtone;
    use crate::volume::Loudness;

    #[test]
    fn reads_back_what_it_wrote() {
        let choices = Choices {
            ringtone: Ringtone::Guitar,
            ringtone_file: Some("/home/ana/ring.mp3".into()),
            floating_ring: false,
            block_calls: true,
            devices: CallDevices {
                microphone: Some("pulseaudio:alsa_input.usb-fifine.mono".into()),
                speaker: None,
                camera: Some("/dev/video2".into()),
            },
            loudness: [(
                "5511999990000@s.whatsapp.net".to_owned(),
                Loudness::new(150),
            )]
            .into(),
            ring_card: Some((0.25, 1.0)),
            docked_height: Some(240.0),
            floating_width: Some(416.0),
            mini_place: Some((-120.0, 48.0)),
            ring_place: Some((1400.0, 820.0)),
            recording_folder: Some("/home/ana/Calls".into()),
            auto_record: true,
            recording_note_seen: true,
            recording_announce: false,
            recording_announcement: Some("Recording = on".into()),
            recorded_message: true,
            recorded_message_file: Some("/home/ana/message.ogg".into()),
            captions_language: super::CaptionsLanguage::Arabic,
            recorded_message_files: vec![
                "/home/ana/message.ogg".into(),
                "/home/ana/busy.mp3".into(),
            ],
        };
        assert_eq!(Choices::parse(&choices.format()), choices);
    }

    #[test]
    fn skips_sizes_that_are_no_size() {
        let choices = Choices::parse("docked_height=-4\nfloating_width=NaN\n");
        assert_eq!(choices.docked_height, None);
        assert_eq!(choices.floating_width, None);
    }

    #[test]
    fn keeps_device_keys_that_hold_an_equals_sign() {
        let choices = Choices::parse("speaker=alsa:hw:CARD=PCH,DEV=0\n");
        assert_eq!(
            choices.devices.speaker.as_deref(),
            Some("alsa:hw:CARD=PCH,DEV=0")
        );
    }

    #[test]
    fn keeps_the_defaults_for_what_the_file_lacks_or_garbles() {
        assert_eq!(Choices::parse(""), Choices::default());
        let garbled = Choices::parse("ringtone=trumpet\nvolume=11\n");
        assert_eq!(garbled, Choices::default());
        assert_eq!(
            Choices::parse("volume=11\nringtone = guitar\n").ringtone,
            Ringtone::Guitar
        );
    }
}
