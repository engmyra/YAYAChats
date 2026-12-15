//! Recording the call under way: started only by hand (or by the
//! auto-record setting the user turned on), never silently — the
//! views draw a red dot and its clock while it goes — with the note
//! about consent shown first until the user asks not to see it, and
//! a message to the other end saying so, unless turned off.

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::{App, AppContext as _, Context, Entity, Task};
use natizap_protocol::ChatId;
use natizap_ui::{TextInput, Tr as _};

use super::sharing::Sharing;
use super::video::CameraState;
use super::{Call, CallDesk, Phase, RecordingShown};
use crate::recording::{BACKLOG, Recording, RecordingHome, VideoTaps};

/// What the announcement says until the user writes their own.
pub(crate) const ANNOUNCEMENT: &str = "This call is being recorded.";

/// A recording started: the binary sends `text` to `chat` through
/// the messages, so it shows in the chat like any message sent here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordingAnnounced {
    /// Who the call is with.
    pub chat: ChatId,
    /// What to tell them.
    pub text: String,
}

/// The consent note being asked, with the answers as ticked so far.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RecordQuestion {
    pub(crate) dont_show_again: bool,
    pub(crate) announce: bool,
}

/// A recording under way, with the task redrawing its clock. A
/// video recording's taps are kept here so a camera or share
/// (re)opening mid-recording can be pointed into it.
pub(super) struct RecordingGoing {
    recording: Recording,
    taps: Option<VideoTaps>,
    _ticking: Task<()>,
}

/// The pictures a recording of `call` takes, when the call has any
/// showing: the other end large with the user's own (or the shared
/// screen) in the corner, or the user's own large while the other
/// end shows none. `None` for a voice call, which records sound
/// alone. The taps start empty; [`CallDesk::retap_recording`]
/// points them at the feeds.
fn taps_for(call: &Call) -> Option<VideoTaps> {
    let video = call.video.as_ref()?;
    let own_showing = matches!(video.camera, CameraState::On | CameraState::Opening)
        || video.sharing == Sharing::On;
    (video.peer_on || own_showing).then(VideoTaps::default)
}

impl CallDesk {
    /// Starts recording the call under way, or stops the recording
    /// going. The first time, the consent note is asked first and
    /// nothing records until it is agreed to.
    pub fn toggle_recording(&mut self, cx: &mut Context<Self>) {
        self.guard_recording("toggle", cx, |desk, cx| desk.toggle_recording_inner(cx));
    }

    /// Runs a recording action panic-isolated: Record must never
    /// close the app, and a panic names itself in the log and the
    /// dialog instead of a bare "internal error".
    fn guard_recording(
        &mut self,
        what: &str,
        cx: &mut Context<Self>,
        action: impl FnOnce(&mut Self, &mut Context<Self>),
    ) {
        if let Err(payload) =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| action(self, cx)))
        {
            let why = payload
                .downcast_ref::<&str>()
                .map(|text| (*text).to_owned())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown panic".to_owned());
            tracing::error!(%why, what, "call recording panicked");
            natizap_ui::log_note(&format!("call recording panic in {what}: {why}"));
            self.record_question = None;
            // A panic after the recording already started (e.g.
            // announcing it) must not claim it stopped.
            if self
                .call
                .as_ref()
                .is_none_or(|call| call.recording.is_none())
            {
                self.fail_recording(
                    format!(
                        "Recording hit an internal error ({why}) and was stopped. The call is still going; please try Record again."
                    ),
                    cx,
                );
            }
        }
    }

    fn toggle_recording_inner(&mut self, cx: &mut Context<Self>) {
        if self
            .call
            .as_ref()
            .is_some_and(|call| call.recording.is_some())
        {
            self.stop_recording(cx);
        } else if self.choices.recording_note_seen {
            self.start_recording(cx);
        } else if self.call.is_some() {
            self.record_question = Some(RecordQuestion {
                dont_show_again: false,
                announce: self.choices.recording_announce,
            });
        }
        cx.notify();
    }

    /// The consent note being asked, if any, and the field its
    /// announcement is written in.
    pub(crate) fn record_question(&self) -> Option<(RecordQuestion, Entity<TextInput>)> {
        self.record_question
            .map(|question| (question, self.announcement.clone()))
    }

    /// Why recording could not start, if it failed.
    pub(crate) fn record_error(&self) -> Option<&str> {
        self.record_error.as_deref()
    }

    /// Dismisses the recording error.
    pub(crate) fn dismiss_record_error(&mut self, cx: &mut Context<Self>) {
        self.record_error = None;
        cx.notify();
    }

    fn fail_recording(&mut self, why: String, cx: &mut Context<Self>) {
        tracing::warn!(%why, "call recording could not start");
        self.record_error = Some(why);
        cx.notify();
    }

    /// Ticks or unticks one of the consent note's answers.
    pub(crate) fn tick_record_question(&mut self, announce: bool, cx: &mut Context<Self>) {
        if let Some(question) = self.record_question.as_mut() {
            if announce {
                question.announce = !question.announce;
            } else {
                question.dont_show_again = !question.dont_show_again;
            }
        }
        cx.notify();
    }

    /// The user agreed to record: their answers are kept and the
    /// recording starts.
    pub(crate) fn agree_to_recording(&mut self, cx: &mut Context<Self>) {
        self.guard_recording("agree", cx, |desk, cx| desk.agree_to_recording_inner(cx));
    }

    fn agree_to_recording_inner(&mut self, cx: &mut Context<Self>) {
        let Some(question) = self.record_question.take() else {
            return;
        };
        self.choices.recording_note_seen = question.dont_show_again;
        self.choices.recording_announce = question.announce;
        let written = self.announcement.read(cx).text().trim().to_owned();
        self.choices.recording_announcement =
            (!written.is_empty() && written != cx.tr(ANNOUNCEMENT)).then_some(written);
        self.choices.write(self.settings.clone(), cx);
        self.start_recording(cx);
        cx.notify();
    }

    /// The user turned recording down: nothing records.
    pub(crate) fn dismiss_record_question(&mut self, cx: &mut Context<Self>) {
        self.record_question = None;
        cx.notify();
    }

    /// Starts recording now, telling the other end if that is on.
    /// Nothing happens without a call whose sound is open.
    pub(super) fn start_recording(&mut self, cx: &mut Context<Self>) {
        let Some(call) = self.call.as_ref() else {
            return;
        };
        if call.recording.is_some() || matches!(call.phase, Phase::Ended(_)) {
            return;
        }
        let Some(audio) = call.audio.as_ref() else {
            self.fail_recording(
                "The call's sound is not open yet. Wait until you can hear each other, then press Record again.".into(),
                cx,
            );
            return;
        };
        let (peer, rate, serial) = (call.peer.clone(), audio.format().rate, call.serial);
        if rate == 0 {
            self.fail_recording(
                "The call's sound reported no sample rate, so recording cannot start.".into(),
                cx,
            );
            return;
        }
        let title = self.log.read(cx).title(&peer).to_string();
        let taps = self.call.as_ref().and_then(taps_for);
        let mut path = self.recording_home().target(&title, taps.is_some());
        // Panic isolation: a fault in the audio taps or file setup
        // must never take the whole app (and the call) down with it.
        let attempt = |path: &PathBuf, taps: Option<VideoTaps>| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let (microphone, speaker) = audio.record(BACKLOG);
                Recording::start(path.clone(), rate, microphone, speaker, taps)
            }))
        };
        let mut started = attempt(&path, taps.clone());
        // A video recording that cannot start (no encoder, a rate
        // AAC refuses) still records the sound alone, as before,
        // rather than not recording at all.
        let mut taps = taps;
        if matches!(started, Ok(Err(_))) && taps.is_some() {
            if let Ok(Err(error)) = &started {
                tracing::warn!(%error, "video recording could not start; recording sound alone");
                natizap_ui::log_note(&format!(
                    "video recording could not start ({error}); recording sound alone"
                ));
            }
            let _ = std::fs::remove_file(&path);
            taps = None;
            path = self.recording_home().target(&title, false);
            started = attempt(&path, None);
        }
        let recording = match started {
            Ok(Ok(recording)) => recording,
            Ok(Err(error)) => {
                audio.stop_recording();
                self.fail_recording(
                    format!(
                        "Could not create the recording file {}: {error}",
                        path.display()
                    ),
                    cx,
                );
                return;
            }
            Err(payload) => {
                audio.stop_recording();
                let why = payload
                    .downcast_ref::<&str>()
                    .map(|text| (*text).to_owned())
                    .or_else(|| payload.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "unknown panic".to_owned());
                tracing::error!(%why, "call recording start panicked");
                natizap_ui::log_note(&format!("call recording panic in start: {why}"));
                self.fail_recording(
                    format!(
                        "Recording hit an internal error ({why}) and was stopped. The call is still going; please try Record again."
                    ),
                    cx,
                );
                return;
            }
        };
        self.record_error = None;
        cx.notify();
    }

    fn fail_recording(&mut self, why: String, cx: &mut Context<Self>) {
        tracing::warn!(%why, "call recording could not start");
        self.record_error = Some(why);
        cx.notify();
    }

    /// Ticks or unticks one of the consent note's answers.
    pub(crate) fn tick_record_question(&mut self, announce: bool, cx: &mut Context<Self>) {
        if let Some(question) = self.record_question.as_mut() {
            if announce {
                question.announce = !question.announce;
            } else {
                question.dont_show_again = !question.dont_show_again;
            }
        }
        cx.notify();
    }

    /// The user agreed to record: their answers are kept and the
    /// recording starts.
    pub(crate) fn agree_to_recording(&mut self, cx: &mut Context<Self>) {
        self.guard_recording("agree", cx, |desk, cx| desk.agree_to_recording_inner(cx));
    }

    fn agree_to_recording_inner(&mut self, cx: &mut Context<Self>) {
        let Some(question) = self.record_question.take() else {
            return;
        };
        self.choices.recording_note_seen = question.dont_show_again;
        self.choices.recording_announce = question.announce;
        let written = self.announcement.read(cx).text().trim().to_owned();
        self.choices.recording_announcement =
            (!written.is_empty() && written != cx.tr(ANNOUNCEMENT)).then_some(written);
        self.choices.write(self.settings.clone(), cx);
        self.start_recording(cx);
        cx.notify();
    }

    /// The user turned recording down: nothing records.
    pub(crate) fn dismiss_record_question(&mut self, cx: &mut Context<Self>) {
        self.record_question = None;
        cx.notify();
    }

    /// Starts recording now, telling the other end if that is on.
    /// Nothing happens without a call whose sound is open.
    pub(super) fn start_recording(&mut self, cx: &mut Context<Self>) {
        let Some(call) = self.call.as_ref() else {
            return;
        };
        if call.recording.is_some() || matches!(call.phase, Phase::Ended(_)) {
            return;
        }
        let Some(audio) = call.audio.as_ref() else {
            self.fail_recording(
                "The call's sound is not open yet. Wait until you can hear each other, then press Record again.".into(),
                cx,
            );
            return;
        };
        let (peer, rate, serial) = (call.peer.clone(), audio.format().rate, call.serial);
        if rate == 0 {
            self.fail_recording(
                "The call's sound reported no sample rate, so recording cannot start.".into(),
                cx,
            );
            return;
        }
        let title = self.log.read(cx).title(&peer).to_string();
        let path = self.recording_home().target(&title);
        // Panic isolation: a fault in the audio taps or file setup
        // must never take the whole app (and the call) down with it.
        let started = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let (microphone, speaker) = audio.record(BACKLOG);
            Recording::start(path.clone(), rate, microphone, speaker)
        }));
        let recording = match started {
            Ok(Ok(recording)) => recording,
            Ok(Err(error)) => {
                audio.stop_recording();
                self.fail_recording(
                    format!(
                        "Could not create the recording file {}: {error}",
                        path.display()
                    ),
                    cx,
                );
                return;
            }
            Err(payload) => {
                audio.stop_recording();
                let why = payload
                    .downcast_ref::<&str>()
                    .map(|text| (*text).to_owned())
                    .or_else(|| payload.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "unknown panic".to_owned());
                tracing::error!(%why, "call recording start panicked");
                natizap_ui::log_note(&format!("call recording panic in start: {why}"));
                self.fail_recording(
                    format!(
                        "Recording hit an internal error ({why}) and was stopped. The call is still going; please try Record again."
                    ),
                    cx,
                );
                return;
            }
        };
        self.record_error = None;
        tracing::info!(path = %path.display(), "call recording started");
        // Redrawn several times a second while recording, so the
        // voice waveform walks with the speech it measures; the
        // clock rides along.
        let ticking = cx.spawn(async move |this, cx| {
            let timer = cx.background_executor().clone();
            loop {
                timer.timer(Duration::from_millis(120)).await;
                let going = this.update(cx, |desk, cx| {
                    let going = desk
                        .current(serial)
                        .is_some_and(|call| call.recording.is_some());
                    if going {
                        cx.notify();
                    }
                    going
                });
                if !matches!(going, Ok(true)) {
                    return;
                }
            }
        });
        if let Some(call) = self.call.as_mut() {
            call.recording = Some(RecordingGoing {
                recording,
                taps,
                _ticking: ticking,
            });
        }
        self.retap_recording();
        if self.choices.recording_announce {
            let text = self
                .choices
                .recording_announcement
                .clone()
                .unwrap_or_else(|| cx.tr(ANNOUNCEMENT).to_owned());
            cx.emit(RecordingAnnounced { chat: peer, text });
        }
        cx.notify();
    }

    /// Points a video recording going at the call's picture feeds
    /// as they are now: called when it starts and whenever a camera
    /// or share (re)opens, so the recording follows the call. A
    /// voice recording, or none, is left alone — pictures joining a
    /// call already recording sound alone stay out of its file.
    pub(super) fn retap_recording(&mut self) {
        let Some(call) = self.call.as_ref() else {
            return;
        };
        let (Some(video), Some(going)) = (&call.video, &call.recording) else {
            return;
        };
        let Some(taps) = &going.taps else {
            return;
        };
        let own = if video.sharing == Sharing::On {
            video.shared_feed.as_ref()
        } else {
            video.preview_feed.as_ref()
        };
        let (main, inset) = if video.peer_on {
            (Some(&video.remote_feed), own)
        } else {
            (own, None)
        };
        for (slot, feed) in [(&taps.main, main), (&taps.inset, inset)] {
            *slot.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) =
                feed.map(|feed| feed.tap());
        }
    }

    /// Stops the recording going, finishing its file off the UI
    /// thread. The call goes on.
    pub(super) fn stop_recording(&mut self, cx: &mut Context<Self>) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        let Some(going) = call.recording.take() else {
            return;
        };
        if let Some(audio) = call.audio.as_ref() {
            audio.stop_recording();
        }
        let path = going.recording.path.clone();
        cx.background_spawn(async move {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                going.recording.finish();
            }));
            tracing::info!(path = %path.display(), "call recording stopped");
        })
        .detach();
        cx.notify();
    }

    /// The call just came under way: auto-record, if the user
    /// turned it on, starts now — with its indicator and, unless
    /// turned off, its announcement, as a hand-started one.
    pub(super) fn maybe_auto_record(&mut self, cx: &mut Context<Self>) {
        if self.choices.auto_record {
            self.guard_recording("auto-record", cx, |desk, cx| desk.start_recording(cx));
        }
    }

    /// The recording going, as the views draw it, while it is.
    pub(crate) fn recording_shown(&self) -> Option<RecordingShown> {
        let recording = &self
            .call
            .as_ref()
            .and_then(|call| call.recording.as_ref())?
            .recording;
        let levels = recording.levels();
        Some(RecordingShown {
            seconds: recording.since.elapsed().as_secs(),
            microphone: levels.microphone,
            speaker: levels.speaker,
            microphone_wave: levels.microphone_wave,
            speaker_wave: levels.speaker_wave,
            silent: levels.silent,
        })
    }

    /// Where recordings go, as the choices and the download folder
    /// the binary told of make it.
    pub(crate) fn recording_home(&self) -> RecordingHome {
        let fallback = self
            .settings
            .parent()
            .map_or_else(|| PathBuf::from("."), Path::to_owned);
        RecordingHome::of(
            self.choices.recording_folder.as_deref(),
            self.download_home
                .as_ref()
                .map(|(folder, number)| (folder.as_path(), number.as_str())),
            &fallback,
        )
    }

    /// The folder recordings live in, for the all-chats media
    /// window's Recordings tab.
    #[must_use]
    pub fn recording_folder_path(&self) -> PathBuf {
        self.recording_home().folder()
    }

    /// The folder chosen for recordings, if any.
    pub(crate) fn recording_folder(&self) -> Option<&Path> {
        self.choices.recording_folder.as_deref()
    }

    /// Sends recordings into `folder` from now on, or back to the
    /// download folder with `None`.
    pub(crate) fn set_recording_folder(&mut self, folder: Option<PathBuf>, cx: &mut Context<Self>) {
        self.choices.recording_folder = folder;
        self.choices.write(self.settings.clone(), cx);
        cx.notify();
    }

    /// Whether every call records once under way.
    pub(crate) fn auto_record(&self) -> bool {
        self.choices.auto_record
    }

    /// Turns auto-record on or off. Turning it on is agreeing to
    /// the consent note its settings spell out, so the note is not
    /// asked again in a call.
    pub(crate) fn set_auto_record(&mut self, on: bool, cx: &mut Context<Self>) {
        self.choices.auto_record = on;
        if on {
            self.choices.recording_note_seen = true;
        }
        self.choices.write(self.settings.clone(), cx);
        cx.notify();
    }

    /// Whether the consent note will be asked again.
    pub(crate) fn recording_note_seen(&self) -> bool {
        self.choices.recording_note_seen
    }

    /// Asks the consent note again next time, or not.
    pub(crate) fn set_recording_note_seen(&mut self, seen: bool, cx: &mut Context<Self>) {
        self.choices.recording_note_seen = seen;
        self.choices.write(self.settings.clone(), cx);
        cx.notify();
    }

    /// Whether starting a recording tells the other end.
    pub(crate) fn recording_announce(&self) -> bool {
        self.choices.recording_announce
    }

    /// Turns telling the other end on or off.
    pub(crate) fn set_recording_announce(&mut self, on: bool, cx: &mut Context<Self>) {
        self.choices.recording_announce = on;
        self.choices.write(self.settings.clone(), cx);
        cx.notify();
    }

    /// Tells the desk where downloads go and the account's number,
    /// so recordings land beside them; `None` while no download
    /// folder is chosen or the number is not known yet. The binary
    /// keeps this current.
    pub fn set_download_home(&mut self, home: Option<(PathBuf, String)>, cx: &mut Context<Self>) {
        if self.download_home != home {
            self.download_home = home;
            cx.notify();
        }
    }

    /// The announcement field, for the settings to show what will
    /// be sent.
    pub(crate) fn announcement_text(&self, cx: &App) -> String {
        self.choices
            .recording_announcement
            .clone()
            .unwrap_or_else(|| cx.tr(ANNOUNCEMENT).to_owned())
    }
}
