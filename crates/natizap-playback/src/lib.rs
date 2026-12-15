//! The media engine every player in natizap shares.
//!
//! FFmpeg, built into the binary, demuxes and decodes on a dedicated thread;
//! sound goes to the sound card through `cpal`, and the sound card's progress
//! is the clock video pictures follow. Callers only see [`Playback`]: they
//! steer it and read where it is, and draw it however their feature needs.
//! [`save_poster`] and [`still_jpeg`] take a still from a video,
//! [`probe`] reads how long a file plays and how big its pictures are,
//! [`Recorder`] records voice notes, [`Clip`] plays short sounds held in
//! memory, [`CallAudio`] carries a call's sound to and from the sound
//! card, and [`Camera`] and [`decode_video`] its video, [`CallVideoWriter`] writes a
//! video call recording (pictures and mixed sound in one MP4); [`gif_to_mp4`]
//! makes a GIF into the video WhatsApp sends GIFs as, and [`NoteRecorder`]
//! records video notes.

mod animation;
mod audio;
mod call_audio;
mod call_record;
mod camera;
mod clip;
mod clock;
mod decode;
mod devices;
mod feed;
mod h264;
mod inset;
mod listen;
mod mp4;
mod note;
mod opus;
mod pipeline;
mod poster;
mod probe;
mod record;
mod remote_video;
mod resample;
mod screen_share;
mod speed;
mod turn;
mod voice_processing;

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::Duration;

pub use animation::{GifError, GifVideo, gif_to_mp4};
pub use call_audio::{CallAudio, CallAudioError, CallFormat, CallPorts};
pub use call_record::{CALL_RECORD_HEIGHT, CALL_RECORD_WIDTH, CallRecordError, CallVideoWriter};
pub use camera::Camera;
pub use clip::{Clip, ClipError};
pub use devices::{CallDevices, Device, cameras, microphones, speakers};
pub use feed::VideoFeed;
pub use inset::Inset;
pub use listen::samples as sound_samples;
pub use note::{NOTE_LONGEST, NoteError, NoteRecorder, NoteTake, VideoNote, save_note};
pub use poster::{MediaFileError, save_poster, still_jpeg};
pub use probe::{Probe, probe};
pub use record::{Heard, RecordError, Recorder, Recording, save as save_recording};
pub use remote_video::{AccessUnits, VideoError, decode_video};
pub use screen_share::{
    ScreenShare, ShareSource, SourceId, SourceKind, natizap_asks, share_sources,
};
pub use speed::Speed;

use decode::{Command, Shared};

/// One file playing. Playback stops when this is dropped.
pub struct Playback {
    shared: Arc<Shared>,
    commands: mpsc::Sender<Command>,
}

impl std::fmt::Debug for Playback {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Playback").finish_non_exhaustive()
    }
}

/// What is known about the file being played.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Status {
    /// How long the file is, once the container says so.
    pub duration: Option<Duration>,
    /// Whether the file has pictures, not just sound.
    pub has_video: bool,
    /// Whether everything has been played.
    pub ended: bool,
    /// Why the file cannot be played, if it cannot.
    pub error: Option<String>,
}

/// Where a player is, as whoever shows it needs to know: a status
/// viewer's bar follows the video itself, not a clock of its own
/// that a pause or a wrong length in the message can outrun.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TimingSnapshot {
    /// Where playback is now; frozen while paused.
    pub position: Duration,
    /// How long the file really is, once the container says so.
    pub duration: Option<Duration>,
    /// Paused by the player's own controls or the space bar.
    pub paused: bool,
    /// Everything has been played.
    pub ended: bool,
    /// The file could not be played at all.
    pub failed: bool,
}

/// A player's [`TimingSnapshot`], shared with whoever shows the
/// player: the player publishes, the shower reads.
#[derive(Debug, Clone, Default)]
pub struct Timing {
    inner: Arc<Mutex<TimingSnapshot>>,
}

impl Timing {
    /// A timing saying nothing yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Where the player is now.
    #[must_use]
    pub fn snapshot(&self) -> TimingSnapshot {
        *self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Says where the player is now.
    pub fn publish(&self, snapshot: TimingSnapshot) {
        *self.inner.lock().unwrap_or_else(PoisonError::into_inner) = snapshot;
    }
}

/// A decoded picture, BGRA with rows packed back to back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// `width * height * 4` bytes.
    pub bgra: Vec<u8>,
}

impl Playback {
    /// Starts playing `path` from the beginning.
    #[must_use]
    pub fn start(path: &Path) -> Self {
        Self::launch(path, true)
    }

    /// Starts playing `path`'s pictures alone, as a GIF plays: its sound,
    /// if it has any, is never decoded and the sound card is left alone.
    #[must_use]
    pub fn start_silent(path: &Path) -> Self {
        Self::launch(path, false)
    }

    fn launch(path: &Path, sound: bool) -> Self {
        let shared = Arc::new(Shared::default());
        let (commands, received) = mpsc::channel();
        let (decoding, path) = (Arc::clone(&shared), path.to_owned());
        // A plain thread: decoding blocks on FFmpeg and must never share a
        // pool with UI or protocol work. Dropping `commands` ends it.
        if let Err(error) = std::thread::Builder::new()
            .name("natizap-playback".into())
            .spawn(move || decode::run(&path, sound, &decoding, &received))
        {
            shared.status().error = Some(error.to_string());
        }
        Self { shared, commands }
    }

    /// Pauses or resumes.
    pub fn set_paused(&self, paused: bool) {
        self.send(Command::Pause(paused));
    }

    /// Jumps to `to`, clamped to the file's length.
    pub fn seek(&self, to: Duration) {
        let to = self.status().duration.map_or(to, |total| to.min(total));
        self.send(Command::Seek(to));
    }

    /// Plays at `speed`, keeping voices at their pitch.
    pub fn set_speed(&self, speed: Speed) {
        self.send(Command::Speed(speed));
    }

    /// Where playback is now.
    #[must_use]
    pub fn position(&self) -> Duration {
        self.shared.clock.position()
    }

    /// What is known about the file.
    #[must_use]
    pub fn status(&self) -> Status {
        self.shared.status().clone()
    }

    /// The newest picture whose time has come, dropping older ones that
    /// were never shown. `None` when the shown picture is still current.
    #[must_use]
    pub fn due_picture(&self) -> Option<Picture> {
        let now = self.position();
        let mut pictures = self.shared.pictures();
        let mut due = None;
        while pictures.front().is_some_and(|picture| picture.at <= now) {
            due = pictures.pop_front();
        }
        due.map(|picture| picture.image)
    }

    fn send(&self, command: Command) {
        // Only fails once the decoder stopped, when there is nothing to steer.
        let _ = self.commands.send(command);
    }
}

/// Why a file cannot be played.
#[derive(Debug, thiserror::Error)]
pub(crate) enum PlaybackError {
    /// FFmpeg could not open or decode the file.
    #[error("{0}")]
    Media(#[from] ffmpeg_next::Error),
    /// There is no sound card to play through.
    #[error("there is no sound output device")]
    NoAudioDevice,
    /// The sound card refused the stream.
    #[error("sound output failed: {0}")]
    Audio(String),
}
