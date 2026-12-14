//! How loud each side of a recording is right now, measured by
//! its writer from the frames it mixes, so the views can show the
//! voice is really there — and warn when neither side carries any.

use std::time::{Duration, Instant};

/// A frame's peak, as a share of full scale, that counts as voice
/// rather than room noise: about -34 dBFS.
const VOICE_PEAK: f32 = 0.02;
/// How long neither side may carry voice before the views warn the
/// recording is silent, so a dead microphone or a muted other end
/// is noticed while there is still call left to save.
const SILENT_AFTER: Duration = Duration::from_secs(5);
/// How fast a side's shown level falls once its frames stop, as a
/// half-life: quick enough to follow speech, slow enough to read.
const LEVEL_HALF_LIFE: f32 = 0.18;

/// How loud each side of a recording is right now, as the views
/// draw it: peaks as a share of full scale, and whether neither
/// side has carried voice for a while.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RecordingLevels {
    pub(crate) microphone: f32,
    pub(crate) speaker: f32,
    pub(crate) silent: bool,
}

/// What the writer last heard on each side, shared with the views:
/// the microphone first, the speaker second.
pub(crate) struct Heard {
    peaks: [f32; 2],
    at: [Instant; 2],
    voice_at: Instant,
}

impl Heard {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            peaks: [0.0; 2],
            at: [now; 2],
            voice_at: now,
        }
    }

    /// Notes `peak` heard on `side` at `now`, falling from the last
    /// peak so the meter settles between words instead of jumping.
    pub(crate) fn note(&mut self, side: usize, peak: f32, now: Instant) {
        self.peaks[side] = (self.peaks[side] * 0.6).max(peak);
        self.at[side] = now;
        if peak >= VOICE_PEAK {
            self.voice_at = now;
        }
    }

    pub(crate) fn levels_at(&self, now: Instant) -> RecordingLevels {
        let shown = |side: usize| {
            let age = now.saturating_duration_since(self.at[side]).as_secs_f32();
            self.peaks[side] * 0.5_f32.powf(age / LEVEL_HALF_LIFE)
        };
        RecordingLevels {
            microphone: shown(0),
            speaker: shown(1),
            silent: now.saturating_duration_since(self.voice_at) >= SILENT_AFTER,
        }
    }
}

/// A frame's loudest sample, as a share of full scale.
pub(crate) fn frame_peak(frame: &[i16]) -> f32 {
    frame
        .iter()
        .map(|sample| f32::from(*sample).abs())
        .fold(0.0, f32::max)
        / 32_768.0
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{Heard, frame_peak};

    #[test]
    fn a_frames_peak_is_its_loudest_sample() {
        assert!(frame_peak(&[]).abs() < f32::EPSILON);
        assert!((frame_peak(&[0, 16_384, -8_192]) - 0.5).abs() < f32::EPSILON);
        assert!((frame_peak(&[i16::MIN]) - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn levels_show_each_side_and_warn_once_both_go_quiet() {
        let start = Instant::now();
        let mut heard = Heard::new(start);
        // Nothing heard yet is not a warning: the call may just have
        // started recording.
        assert!(!heard.levels_at(start).silent);
        assert!(heard.levels_at(start + Duration::from_secs(6)).silent);
        heard.note(0, 0.5, start + Duration::from_secs(6));
        let levels = heard.levels_at(start + Duration::from_secs(6));
        assert!((levels.microphone - 0.5).abs() < f32::EPSILON);
        assert!(levels.speaker.abs() < f32::EPSILON);
        assert!(!levels.silent);
        // Two half-lives on, a side whose frames stopped has fallen
        // to a quarter, and quiet frames do not revive the voice.
        heard.note(1, 0.001, start + Duration::from_millis(6_360));
        let levels = heard.levels_at(start + Duration::from_millis(6_360));
        assert!((levels.microphone - 0.125).abs() < 0.01, "{levels:?}");
        assert!(levels.speaker < 0.01, "{levels:?}");
    }
}
