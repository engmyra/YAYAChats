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

use super::{CallDesk, Phase};
use crate::recording::{BACKLOG, Recording, RecordingFound, RecordingHome, list};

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

/// A recording under way, with the task redrawing its clock.
pub(super) struct RecordingGoing {
    recording: Recording,
    _ticking: Task<()>,
}

impl CallDesk {
    /// Starts recording the call under way, or stops the recording
    /// going. The first time, the consent note is asked first and
    /// nothing records until it is agreed to.
    pub fn toggle_recording(&mut self, cx: &mut Context<Self>) {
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
            return;
        };
        let (peer, rate, serial) = (call.peer.clone(), audio.format().rate, call.serial);
        let title = self.log.read(cx).title(&peer).to_string();
        let path = self.recording_home().target(&title);
        let (microphone, speaker) = audio.record(BACKLOG);
        let recording = match Recording::start(path.clone(), rate, microphone, speaker) {
            Ok(recording) => recording,
            Err(error) => {
                audio.stop_recording();
                tracing::warn!(%error, path = %path.display(), "could not start recording");
                return;
            }
        };
        tracing::info!(path = %path.display(), "call recording started");
        let ticking = cx.spawn(async move |this, cx| {
            let timer = cx.background_executor().clone();
            loop {
                timer.timer(Duration::from_secs(1)).await;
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
                _ticking: ticking,
            });
        }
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
            going.recording.finish();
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
            self.start_recording(cx);
        }
    }

    /// How long the call has been recording, while it is.
    pub(crate) fn recording_seconds(&self) -> Option<u64> {
        self.call
            .as_ref()
            .and_then(|call| call.recording.as_ref())
            .map(|going| going.recording.since.elapsed().as_secs())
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

    /// The recordings there are, newest first. Reads the folder:
    /// call off the UI thread.
    #[allow(dead_code)]
    pub(crate) fn recordings(&self) -> Vec<RecordingFound> {
        list(&self.recording_home().folder())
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
