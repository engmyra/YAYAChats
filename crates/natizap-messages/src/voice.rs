//! The voice note or audio file playing inside its bubble.

use std::path::Path;
use std::time::Duration;

use gpui::SharedString;
use natizap_playback::{Playback, Speed};

pub(crate) mod blip;

/// What a bubble shows about the note playing in it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct VoiceState {
    pub(crate) message_id: SharedString,
    pub(crate) position: Duration,
    /// Share already played, from 0 to 1.
    pub(crate) progress: f32,
    pub(crate) playing: bool,
    /// The file is still downloading.
    pub(crate) loading: bool,
    /// How long the note is, once known.
    pub(crate) duration: Option<Duration>,
}

/// What every voice bubble needs to draw itself.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct VoiceUi {
    /// The note playing, if any.
    pub(crate) playing: Option<VoiceState>,
    /// The speed every note plays at.
    pub(crate) speed: Speed,
    /// The bubble whose speed menu is open.
    pub(crate) speed_menu: Option<SharedString>,
}

/// The note playing in the open chat. One plays at a time, as on the
/// phone, and the chosen speed carries over to the next one.
#[derive(Debug, Default)]
pub(crate) struct Voices {
    current: Option<Current>,
    speed: Speed,
    speed_menu: Option<SharedString>,
}

#[derive(Debug)]
struct Current {
    message_id: SharedString,
    /// `None` while the file downloads.
    playback: Option<Playback>,
    paused: bool,
    /// The speed this one plays at: the chosen one for a note, always
    /// normal for a sticker's sound.
    speed: Speed,
    /// A sticker's sound, not a note: nothing follows it when it ends.
    sticker: bool,
}

impl Voices {
    /// Plays or pauses the note of `message_id`, stopping any other.
    /// Returns whether its file has to be downloaded first; it starts once
    /// [`Self::downloaded`] reports it.
    pub(crate) fn toggle(&mut self, message_id: &SharedString, file: Option<&Path>) -> bool {
        let speed = self.speed;
        self.toggle_at(message_id, file, speed, false)
    }

    /// Plays or pauses a sticker's sound, at normal speed whatever speed
    /// notes play at. Returns whether its file has to be downloaded
    /// first, as [`Self::toggle`] does.
    pub(crate) fn toggle_sticker(
        &mut self,
        message_id: &SharedString,
        file: Option<&Path>,
    ) -> bool {
        self.toggle_at(message_id, file, Speed::Normal, true)
    }

    fn toggle_at(
        &mut self,
        message_id: &SharedString,
        file: Option<&Path>,
        speed: Speed,
        sticker: bool,
    ) -> bool {
        if let Some(current) = self
            .current
            .as_mut()
            .filter(|current| current.message_id == *message_id)
        {
            if let Some(playback) = &current.playback {
                current.paused = !current.paused;
                playback.set_paused(current.paused);
                return false;
            }
            // Still waiting on its file: asking again retries the
            // download, which the log deduplicates while it runs.
            return true;
        }
        let playback = file
            .filter(|file| file.metadata().is_ok_and(|meta| meta.len() > 0))
            .map(|file| start(file, speed));
        let must_download = playback.is_none();
        self.current = Some(Current {
            message_id: message_id.clone(),
            playback,
            paused: false,
            speed,
            sticker,
        });
        must_download
    }

    /// The file of `message_id` is on disk: plays it if it is still the
    /// note waiting for it.
    pub(crate) fn downloaded(&mut self, message_id: &str, file: &Path) {
        if let Some(current) = self
            .current
            .as_mut()
            .filter(|current| current.message_id == message_id && current.playback.is_none())
        {
            current.playback = Some(start(file, current.speed));
        }
    }

    /// The download `message_id` waited on failed: stop showing
    /// it loading; the next press tries again.
    pub(crate) fn failed(&mut self, message_id: &str) {
        if self
            .current
            .as_ref()
            .is_some_and(|current| current.message_id == message_id && current.playback.is_none())
        {
            self.current = None;
        }
    }

    /// Plays this note and the ones after it at `speed`, closing the menu.
    pub(crate) fn set_speed(&mut self, speed: Speed) {
        self.speed = speed;
        self.speed_menu = None;
        if let Some(playback) = self.playback() {
            playback.set_speed(speed);
        }
    }

    /// The chosen speed's label, for the player bar.
    pub(crate) fn speed_label(&self) -> &'static str {
        self.speed.label()
    }

    /// The next speed up, wrapping to normal: the bar's speed pill.
    pub(crate) fn cycle_speed(&mut self) {
        let at = Speed::ALL
            .iter()
            .position(|speed| *speed == self.speed)
            .unwrap_or(0);
        self.set_speed(Speed::ALL[(at + 1) % Speed::ALL.len()]);
    }

    /// Opens the speed menu of `message_id`'s bubble, or closes it if open.
    pub(crate) fn toggle_speed_menu(&mut self, message_id: &SharedString) {
        self.speed_menu = if self.speed_menu.as_ref() == Some(message_id) {
            None
        } else {
            Some(message_id.clone())
        };
    }

    /// Closes the speed menu; returns whether it was open.
    pub(crate) fn close_speed_menu(&mut self) -> bool {
        self.speed_menu.take().is_some()
    }

    /// Jumps to `fraction` of the note of `message_id`, if it is playing.
    pub(crate) fn seek(&self, message_id: &str, fraction: f32) {
        let Some(playback) = self.playback().filter(|_| {
            self.current
                .as_ref()
                .is_some_and(|c| c.message_id == message_id)
        }) else {
            return;
        };
        if let Some(total) = playback.status().duration {
            playback.seek(total.mul_f32(fraction.clamp(0.0, 1.0)));
        }
    }

    /// The note that just played to its end, if one did, which stops
    /// here; one that failed to play does not count.
    pub(crate) fn finished(&mut self) -> Option<SharedString> {
        let current = self.current.as_ref()?;
        let status = current.playback.as_ref()?.status();
        if !status.ended || status.error.is_some() {
            return None;
        }
        // A sticker's sound ends alone; only a note hands over to the
        // next one.
        self.current
            .take()
            .filter(|current| !current.sticker)
            .map(|current| current.message_id)
    }

    /// Stops playing, e.g. when another chat opens.
    pub(crate) fn stop(&mut self) {
        self.current = None;
        self.speed_menu = None;
    }

    /// What the bubbles show now. See [`Self::state`].
    pub(crate) fn ui(&mut self) -> VoiceUi {
        VoiceUi {
            playing: self.state(),
            speed: self.speed,
            speed_menu: self.speed_menu.clone(),
        }
    }

    /// The playing note as its bubble shows it. A note that played to the
    /// end, or could not be played, stops here and shows as not playing,
    /// as on the phone.
    fn state(&mut self) -> Option<VoiceState> {
        let current = self.current.as_ref()?;
        let Some(playback) = &current.playback else {
            return Some(VoiceState {
                message_id: current.message_id.clone(),
                position: Duration::ZERO,
                progress: 0.0,
                playing: false,
                loading: true,
                duration: None,
            });
        };
        let status = playback.status();
        // The decoder already logged why a file could not be played.
        if status.ended || status.error.is_some() {
            self.current = None;
            return None;
        }
        let position = playback.position();
        let progress = status
            .duration
            .filter(|total| !total.is_zero())
            .map_or(0.0, |total| {
                (position.as_secs_f32() / total.as_secs_f32()).clamp(0.0, 1.0)
            });
        Some(VoiceState {
            message_id: current.message_id.clone(),
            position,
            progress,
            playing: !current.paused,
            loading: false,
            duration: status.duration,
        })
    }

    /// The note playing, read without disturbing it: the player bar
    /// above the tabs shows this, whichever chat is open now.
    pub(crate) fn peek(&self) -> Option<VoiceState> {
        let current = self.current.as_ref().filter(|current| !current.sticker)?;
        let Some(playback) = &current.playback else {
            return Some(VoiceState {
                message_id: current.message_id.clone(),
                position: Duration::ZERO,
                progress: 0.0,
                playing: false,
                loading: true,
                duration: None,
            });
        };
        let status = playback.status();
        if status.ended || status.error.is_some() {
            return None;
        }
        let position = playback.position();
        let progress = status
            .duration
            .filter(|total| !total.is_zero())
            .map_or(0.0, |total| {
                (position.as_secs_f32() / total.as_secs_f32()).clamp(0.0, 1.0)
            });
        Some(VoiceState {
            message_id: current.message_id.clone(),
            position,
            progress,
            playing: !current.paused,
            loading: false,
            duration: status.duration,
        })
    }

    /// Which note is playing or paused, if any.
    pub(crate) fn current_id(&self) -> Option<&SharedString> {
        self.current.as_ref().map(|current| &current.message_id)
    }

    /// Pauses the playing note, or resumes the paused one.
    pub(crate) fn toggle_current(&mut self) {
        if let Some(current) = self.current.as_mut() {
            if let Some(playback) = &current.playback {
                current.paused = !current.paused;
                playback.set_paused(current.paused);
            }
        }
    }

    /// Jumps to `fraction` of the playing note, whichever it is.
    pub(crate) fn seek_current(&self, fraction: f32) {
        if let Some(id) = self.current_id().cloned() {
            self.seek(&id, fraction);
        }
    }

    /// Whether what the bubble shows changes as time passes.
    pub(crate) fn is_running(&self) -> bool {
        self.current
            .as_ref()
            .is_some_and(|current| current.playback.is_none() || !current.paused)
    }

    fn playback(&self) -> Option<&Playback> {
        self.current.as_ref()?.playback.as_ref()
    }
}

fn start(file: &Path, speed: Speed) -> Playback {
    let playback = Playback::start(file);
    if speed != Speed::Normal {
        playback.set_speed(speed);
    }
    playback
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_not_on_disk_waits_for_its_download() {
        let mut voices = Voices::default();
        let id = SharedString::from("a");
        assert!(voices.toggle(&id, None));
        let state = voices
            .ui()
            .playing
            .map(|state| (state.message_id, state.loading));
        assert_eq!(state, Some((id, true)));
        assert!(voices.is_running());
    }

    #[test]
    fn a_download_finishing_late_does_not_take_over_the_newer_note() {
        let mut voices = Voices::default();
        voices.toggle(&"a".into(), None);
        voices.toggle(&"b".into(), None);
        voices.downloaded("a", Path::new("/nonexistent/a.ogg"));
        let state = voices
            .ui()
            .playing
            .map(|state| (state.message_id, state.loading));
        assert_eq!(state, Some(("b".into(), true)));
    }

    #[test]
    fn the_chosen_speed_outlives_the_note_and_closes_the_menu() {
        let mut voices = Voices::default();
        voices.toggle(&"a".into(), None);
        voices.toggle_speed_menu(&"a".into());
        voices.set_speed(Speed::Fast);
        voices.toggle(&"b".into(), None);
        let ui = voices.ui();
        assert_eq!((ui.speed, ui.speed_menu), (Speed::Fast, None));
    }

    #[test]
    fn one_speed_menu_is_open_at_a_time() {
        let mut voices = Voices::default();
        voices.toggle_speed_menu(&"a".into());
        voices.toggle_speed_menu(&"b".into());
        assert_eq!(voices.ui().speed_menu, Some("b".into()));
        voices.toggle_speed_menu(&"b".into());
        assert!(!voices.close_speed_menu());
    }
}
