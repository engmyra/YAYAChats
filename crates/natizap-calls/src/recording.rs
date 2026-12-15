//! Recording a call: both sides of its sound mixed on a thread of
//! its own, and where recordings live and are listed. A voice call
//! records to WAV; a call with pictures records to MP4, the other
//! end large and the user's own picture (or the shared screen) in
//! the corner, with the same mixed sound beside them.
//!
//! The microphone's frames and the other end's arrive at the call's
//! rate but not in step, so each side queues and the writer mixes
//! what both have, padding the side that is behind with silence once
//! the other is well ahead rather than letting the file drift or the
//! queues grow. WAV because it needs no encoder: mono 16-bit PCM at
//! the call's rate, about two megabytes a minute. The header's sizes
//! are rewritten as it grows, so the file plays even if natizap dies
//! mid-call; the MP4 is fragmented for the same reason.

use std::collections::VecDeque;
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime};

use chrono::Local;
use natizap_playback::{CallVideoWriter, Picture};

mod levels;
mod view;

pub(crate) use levels::WAVE_BARS;
use levels::{Heard, RecordingLevels, frame_peak};

pub(crate) use view::{record_button, recording_badge, recording_badge_compact, recording_dialog};

/// Frames waiting on each side before new ones are lost: at the
/// call's 60 ms frames, about twelve seconds of a writer behind.
pub(crate) const BACKLOG: usize = 200;
/// How far one side may run ahead of the other, in samples, before
/// the behind side is padded with silence: about a quarter second.
const AHEAD: usize = 4_000;
/// Most samples queued on a side; past it the oldest go, so a side
/// that stops (the other end silent for good) cannot grow forever.
/// About five seconds at the call's rate.
const MOST_QUEUED: usize = 80_000;

/// The pictures a video recording takes: the main one and the
/// corner one, each a slot the desk can re-point when a camera or
/// share (re)opens mid-recording, so the recording follows the call
/// instead of freezing on the feed it started with. A slot left
/// empty, or whose feed ended, shows nothing.
#[derive(Clone, Default)]
pub(crate) struct VideoTaps {
    pub(crate) main: Arc<Mutex<Option<async_channel::Receiver<Picture>>>>,
    pub(crate) inset: Arc<Mutex<Option<async_channel::Receiver<Picture>>>>,
}

/// A recording under way: where it goes and since when. The writer
/// thread ends once the call's sound stops feeding it.
pub(crate) struct Recording {
    pub(crate) path: PathBuf,
    pub(crate) since: Instant,
    heard: Arc<Mutex<Heard>>,
    writer: std::thread::JoinHandle<()>,
}

impl Recording {
    /// Starts writing `microphone` and `speaker`, mono at `rate`,
    /// mixed into the file at `path`, making its folder: an MP4
    /// with `video`'s pictures when given, else a WAV of the sound
    /// alone.
    ///
    /// # Errors
    ///
    /// Fails when the folder or file cannot be made, the video
    /// writer cannot start, or the writer thread cannot start;
    /// nothing is recorded then.
    pub(crate) fn start(
        path: PathBuf,
        rate: u32,
        microphone: async_channel::Receiver<Vec<i16>>,
        speaker: async_channel::Receiver<Vec<i16>>,
        video: Option<VideoTaps>,
    ) -> std::io::Result<Self> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        // Made on the writer thread, never sent to it: the video
        // writer holds FFmpeg contexts that cannot cross threads.
        // It reports back before this returns, so a video writer
        // that cannot start still fails the start and the desk can
        // fall back to recording the sound alone.
        let heard = Arc::new(Mutex::new(Heard::new(Instant::now())));
        let writing = Arc::clone(&heard);
        let (report, started) = std::sync::mpsc::sync_channel::<Result<(), String>>(1);
        let file = path.clone();
        let writer = std::thread::Builder::new()
            .name("natizap-call-recording".into())
            .spawn(move || {
                let sink = match video {
                    Some(taps) => match CallVideoWriter::start(&file, rate) {
                        Ok(writer) => Sink::Video {
                            writer,
                            taps,
                            main: None,
                            inset: None,
                            frames: 0,
                            seen: 0,
                            started: Instant::now(),
                        },
                        Err(error) => {
                            let _ = report.send(Err(error.to_string()));
                            return;
                        }
                    },
                    None => match std::fs::File::create(&file)
                        .and_then(|mut file| file.write_all(&header(rate, 0)).map(|()| file))
                    {
                        Ok(file) => Sink::Sound(file),
                        Err(error) => {
                            let _ = report.send(Err(error.to_string()));
                            return;
                        }
                    },
                };
                if report.send(Ok(())).is_err() {
                    return;
                }
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    write(sink, rate, &microphone, &speaker, &writing);
                }))
                .is_err()
                {
                    tracing::warn!("the recording writer panicked and stopped");
                }
            })?;
        match started.recv() {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                let _ = writer.join();
                return Err(std::io::Error::other(error));
            }
            Err(_) => {
                let _ = writer.join();
                return Err(std::io::Error::other(
                    "the recording writer stopped before it started",
                ));
            }
        }
        Ok(Self {
            path,
            since: Instant::now(),
            heard,
            writer,
        })
    }

    /// How loud each side is right now, and its recent peaks, for
    /// the views' waveform.
    pub(crate) fn levels(&self) -> RecordingLevels {
        self.heard
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .levels_at(Instant::now())
    }

    /// Waits for the writer to finish the file. Call only once the
    /// call's sound has stopped feeding it, and off the UI thread.
    pub(crate) fn finish(self) {
        if self.writer.join().is_err() {
            tracing::warn!(path = %self.path.display(), "the recording writer died");
        }
    }
}

/// Where a recording's mixed sound (and pictures) go.
enum Sink {
    /// A WAV file, its header kept true as it grows.
    Sound(std::fs::File),
    /// An MP4 being written, with the pictures it takes and the
    /// newest of each, and how many pictures it holds.
    Video {
        writer: CallVideoWriter,
        taps: VideoTaps,
        main: Option<(Picture, Instant)>,
        inset: Option<(Picture, Instant)>,
        frames: u64,
        /// Pictures the taps actually delivered.
        seen: u64,
        started: Instant,
    },
}

/// Pictures a second a video recording holds, the call's cadence.
const VIDEO_FPS: u64 = 15;
/// How long a picture may stand in for its feed before it counts as
/// gone (a camera turned off, the other end's going off): past it
/// the corner empties, or the corner takes the canvas, rather than
/// freezing on a stale face.
const PICTURE_STALE: std::time::Duration = std::time::Duration::from_secs(2);

impl Sink {
    /// Writes `mixed` samples of sound; `written` is the total so
    /// far, for the WAV header. Whether the file still takes sound.
    fn sound(&mut self, mixed: &[i16], rate: u32, written: u64, since_header: &mut u64) -> bool {
        match self {
            Self::Sound(file) => {
                let bytes: Vec<u8> = mixed
                    .iter()
                    .flat_map(|sample| sample.to_le_bytes())
                    .collect();
                if let Err(error) = file.write_all(&bytes) {
                    tracing::warn!(%error, "could not write the recording");
                    return false;
                }
                // Keep the header true as it grows: a crash or a copy
                // taken mid-call still leaves a file that plays.
                if *since_header >= u64::from(rate) * 5 {
                    *since_header = 0;
                    keep_header(file, rate, written);
                }
                true
            }
            Self::Video { writer, .. } => {
                if let Err(error) = writer.write_sound(mixed) {
                    tracing::warn!(%error, "could not write the recording's sound");
                    return false;
                }
                true
            }
        }
    }

    /// Writes the pictures due by now, for a video recording: the
    /// newest each tap holds, repeated while a feed is quiet, so
    /// the file's clock matches the call's. A writer that fell far
    /// behind skips ahead instead of encoding a burst of repeats.
    fn pictures(&mut self) {
        let Self::Video {
            writer,
            taps,
            main,
            inset,
            frames,
            seen,
            started,
        } = self
        else {
            return;
        };
        for (slot, held) in [(&taps.main, &mut *main), (&taps.inset, &mut *inset)] {
            let receiver = slot
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone();
            if let Some(receiver) = receiver {
                while let Ok(picture) = receiver.try_recv() {
                    *seen += 1;
                    *held = Some((picture, Instant::now()));
                }
                if receiver.is_closed() && receiver.is_empty() {
                    *held = None;
                }
            }
        }
        let due =
            u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX) * VIDEO_FPS / 1000;
        let mut burst = 0;
        while *frames < due && burst < VIDEO_FPS {
            if let Err(error) =
                writer.write_picture(*frames, fresh_picture(main), fresh_picture(inset))
            {
                tracing::warn!(%error, "could not write the recording's picture");
                // Skip this picture's turn; the next may land.
                *frames = due;
                return;
            }
            *frames += 1;
            burst += 1;
        }
        if *frames < due {
            *frames = due;
        }
    }

    /// Finishes the file once the sound ends.
    fn finish(self, rate: u32, written: u64) {
        match self {
            Self::Sound(mut file) => {
                keep_header(&mut file, rate, written);
                if let Err(error) = file.flush() {
                    tracing::warn!(%error, "could not finish the recording");
                }
            }
            Self::Video {
                mut writer,
                main,
                inset,
                frames,
                seen,
                ..
            } => {
                if seen == 0 {
                    tracing::warn!(
                        "the video recording's taps delivered no pictures; the file is black with sound"
                    );
                }
                // A recording stopped before its first picture was
                // due still holds one, so the video track is never
                // empty beside the sound.
                if frames == 0
                    && let Err(error) =
                        writer.write_picture(0, fresh_picture(&main), fresh_picture(&inset))
                {
                    tracing::warn!(%error, "could not write the recording's only picture");
                }
                if let Err(error) = writer.finish() {
                    tracing::warn!(%error, "could not finish the recording");
                }
            }
        }
    }
}

/// The picture `held` still counts as, while it is fresh enough.
fn fresh_picture<'a>(held: &'a Option<(Picture, Instant)>) -> Option<&'a Picture> {
    held.as_ref()
        .filter(|(_, at)| at.elapsed() < PICTURE_STALE)
        .map(|(picture, _)| picture)
}

/// Mixes both sides into `sink` until both ends close, then writes
/// what is left and finishes the file.
fn write(
    mut sink: Sink,
    rate: u32,
    microphone: &async_channel::Receiver<Vec<i16>>,
    speaker: &async_channel::Receiver<Vec<i16>>,
    heard: &Mutex<Heard>,
) {
    let mut sides = [VecDeque::new(), VecDeque::new()];
    let mut written: u64 = 0;
    let mut since_header: u64 = 0;
    loop {
        let mut heard_any = false;
        let mut peaks = [None; 2];
        for (side, (queue, frames)) in sides.iter_mut().zip([microphone, speaker]).enumerate() {
            while let Ok(frame) = frames.try_recv() {
                heard_any = true;
                let peak = frame_peak(&frame);
                peaks[side] = Some(peaks[side].map_or(peak, |loudest: f32| loudest.max(peak)));
                queue.extend(frame);
            }
            if queue.len() > MOST_QUEUED {
                let late = queue.len() - MOST_QUEUED;
                queue.drain(..late);
                tracing::warn!(late, "a recording dropped sound it could not keep up with");
            }
        }
        if peaks.iter().any(Option::is_some) {
            let now = Instant::now();
            let mut heard = heard
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            for (side, peak) in peaks.into_iter().enumerate() {
                if let Some(peak) = peak {
                    heard.note(side, peak, now);
                }
            }
        }
        let closed = microphone.is_closed() && speaker.is_closed();
        // Mix what both sides have; a side well ahead, or the end,
        // pads the other with silence.
        let ready = if closed
            || sides[0].len() > sides[1].len() + AHEAD
            || sides[1].len() > sides[0].len() + AHEAD
        {
            sides[0].len().max(sides[1].len())
        } else {
            sides[0].len().min(sides[1].len())
        };
        if ready > 0 {
            let mut mixed = Vec::with_capacity(ready);
            for _ in 0..ready {
                let own = i32::from(sides[0].pop_front().unwrap_or(0));
                let theirs = i32::from(sides[1].pop_front().unwrap_or(0));
                // Halved, so both talking at once cannot clip.
                mixed.push(i16::try_from((own + theirs) / 2).unwrap_or(0));
            }
            written += u64::try_from(ready).unwrap_or(0);
            since_header += u64::try_from(ready).unwrap_or(0);
            if !sink.sound(&mixed, rate, written, &mut since_header) {
                return;
            }
        }
        sink.pictures();
        if closed && sides.iter().all(VecDeque::is_empty) {
            break;
        }
        if !heard_any && ready == 0 {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    sink.pictures();
    sink.finish(rate, written);
    tracing::info!(samples = written, "call recording written");
}

/// Rewrites the header with `samples` of sound, leaving the file
/// ready to append again.
fn keep_header(file: &mut std::fs::File, rate: u32, samples: u64) {
    let end = file.seek(SeekFrom::End(0)).unwrap_or(0);
    if file.seek(SeekFrom::Start(0)).is_ok()
        && file.write_all(&header(rate, samples)).is_ok()
        && file.seek(SeekFrom::Start(end)).is_err()
    {
        tracing::warn!("could not keep the recording's header true");
    }
}

/// A WAV header for mono 16-bit PCM at `rate` with `samples` in it.
fn header(rate: u32, samples: u64) -> [u8; 44] {
    let data = u32::try_from(samples.saturating_mul(2)).unwrap_or(u32::MAX);
    let mut header = [0_u8; 44];
    header[0..4].copy_from_slice(b"RIFF");
    header[4..8].copy_from_slice(&36_u32.saturating_add(data).to_le_bytes());
    header[8..12].copy_from_slice(b"WAVE");
    header[12..16].copy_from_slice(b"fmt ");
    header[16..20].copy_from_slice(&16_u32.to_le_bytes());
    header[20..22].copy_from_slice(&1_u16.to_le_bytes());
    header[22..24].copy_from_slice(&1_u16.to_le_bytes());
    header[24..28].copy_from_slice(&rate.to_le_bytes());
    header[28..32].copy_from_slice(&rate.saturating_mul(2).to_le_bytes());
    header[32..34].copy_from_slice(&2_u16.to_le_bytes());
    header[34..36].copy_from_slice(&16_u16.to_le_bytes());
    header[36..40].copy_from_slice(b"data");
    header[40..44].copy_from_slice(&data.to_le_bytes());
    header
}

/// Where recordings go: the folder chosen for them, else the
/// download folder under the account's number, else `fallback`
/// (natizap's own data folder). In each, one folder per contact and
/// in it one per date, as downloads are kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecordingHome {
    /// The folder recordings live under.
    pub(crate) root: PathBuf,
    /// The account's number folder inside `root`, when the root is
    /// the download folder shared between accounts.
    account: Option<String>,
}

impl RecordingHome {
    /// The home the choices make: `chosen` for recordings, else
    /// `download` (the folder and the account's number), else
    /// `fallback`.
    pub(crate) fn of(
        chosen: Option<&Path>,
        download: Option<(&Path, &str)>,
        fallback: &Path,
    ) -> Self {
        match (chosen, download) {
            (Some(folder), _) => Self {
                root: folder.to_owned(),
                account: None,
            },
            (None, Some((folder, number))) => Self {
                root: folder.to_owned(),
                account: Some(number.to_owned()),
            },
            (None, None) => Self {
                root: fallback.join("recordings"),
                account: None,
            },
        }
    }

    /// The folder this home's recordings are listed from and opened:
    /// the account's own inside the download folder, else the root.
    pub(crate) fn folder(&self) -> PathBuf {
        match &self.account {
            Some(number) => self.root.join(number),
            None => self.root.clone(),
        }
    }

    /// The file a recording of `contact` starting now goes into:
    /// the contact's folder, today's date inside it, named for the
    /// moment, never replacing a file already there. A `video`
    /// recording is an MP4, a voice one a WAV.
    pub(crate) fn target(&self, contact: &str, video: bool) -> PathBuf {
        let now = Local::now();
        let folder = self
            .folder()
            .join(folder_name(contact))
            .join(now.format("%Y-%m-%d").to_string());
        let name = format!(
            "call-{}-{}.{}",
            now.format("%Y-%m-%d-%H%M%S"),
            folder_name(contact),
            if video { "mp4" } else { "wav" }
        );
        free_name(&folder, &name)
    }
}

/// `folder`/`name`, or the next free name beside it.
fn free_name(folder: &Path, name: &str) -> PathBuf {
    let (stem, kind) = name.rsplit_once('.').unwrap_or((name, ""));
    let mut target = folder.join(name);
    let mut copy = 1;
    while target.exists() {
        copy += 1;
        target = folder.join(format!("{stem} ({copy}).{kind}"));
    }
    target
}

/// A contact's name as a folder or file name can hold it.
fn folder_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|letter| {
            if letter.is_control() || "\\/:*?\"<>|".contains(letter) {
                '_'
            } else {
                letter
            }
        })
        .take(80)
        .collect();
    let cleaned = cleaned.trim().trim_matches('.').trim();
    if cleaned.is_empty() {
        "call".to_owned()
    } else {
        cleaned.to_owned()
    }
}

/// A recording found in the home, for the settings list.
#[derive(Debug, Clone)]
pub(crate) struct RecordingFound {
    pub(crate) path: PathBuf,
    /// When it was last written, for newest first.
    pub(crate) at: SystemTime,
    pub(crate) bytes: u64,
}

/// Puts a recording's WAV header right when its sizes do not match
/// the file (the writer died before finishing it), keeping the
/// sample rate the header already names. A file that is not a
/// plain mono 16-bit WAV of ours is left alone.
fn repair_header(path: &Path, bytes: u64) {
    if bytes < 44 {
        return;
    }
    let Ok(mut file) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
    else {
        return;
    };
    let mut head = [0_u8; 44];
    if file.read_exact(&mut head).is_err()
        || &head[0..4] != b"RIFF"
        || &head[8..12] != b"WAVE"
        || &head[36..40] != b"data"
    {
        return;
    }
    let rate = u32::from_le_bytes(head[24..28].try_into().unwrap_or_default());
    let said = u64::from(u32::from_le_bytes(
        head[40..44].try_into().unwrap_or_default(),
    ));
    if rate == 0 || said == bytes - 44 {
        return;
    }
    let samples = (bytes - 44) / 2;
    if file.seek(SeekFrom::Start(0)).is_ok() && file.write_all(&header(rate, samples)).is_ok() {
        tracing::info!(path = %path.display(), "repaired a recording's WAV header");
    }
}

/// The recordings under `folder`, newest first, at most fifty:
/// contact and date folders deep, and no deeper.
pub(crate) fn list(folder: &Path) -> Vec<RecordingFound> {
    let mut found = Vec::new();
    let mut walk = vec![(folder.to_owned(), 0_u8)];
    while let Some((at, depth)) = walk.pop() {
        let Ok(entries) = std::fs::read_dir(&at) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if depth < 2 {
                    walk.push((path, depth + 1));
                }
            } else if path
                .extension()
                .is_some_and(|kind| kind == "wav" || kind == "mp4")
                && let Ok(meta) = entry.metadata()
            {
                // A WAV recording whose writer died before the final
                // header (app closed mid-call) says the wrong length
                // and some players refuse it; put the header right
                // before it is listed or opened. An MP4 is
                // fragmented, so it needs no such repair.
                if path.extension().is_some_and(|kind| kind == "wav") {
                    repair_header(&path, meta.len());
                }
                found.push(RecordingFound {
                    path,
                    at: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                    bytes: meta.len(),
                });
            }
        }
    }
    found.sort_by_key(|recording| std::cmp::Reverse(recording.at));
    found.truncate(50);
    found
}

#[cfg(test)]
mod tests {
    use super::{Recording, VideoTaps, folder_name, header, repair_header};

    #[test]
    fn the_header_says_what_the_file_holds() {
        let header = header(16_000, 16_000);
        assert_eq!(&header[0..4], b"RIFF");
        // RIFF chunk size: everything after these eight bytes.
        assert_eq!(
            u32::from_le_bytes(header[4..8].try_into().unwrap()),
            36 + 32_000
        );
        assert_eq!(&header[8..12], b"WAVE");
        assert_eq!(&header[12..16], b"fmt ");
        assert_eq!(u32::from_le_bytes(header[16..20].try_into().unwrap()), 16);
        // PCM, mono.
        assert_eq!(u16::from_le_bytes(header[20..22].try_into().unwrap()), 1);
        assert_eq!(u16::from_le_bytes(header[22..24].try_into().unwrap()), 1);
        assert_eq!(
            u32::from_le_bytes(header[24..28].try_into().unwrap()),
            16_000
        );
        // Byte rate and block align for mono 16-bit samples.
        assert_eq!(
            u32::from_le_bytes(header[28..32].try_into().unwrap()),
            32_000
        );
        assert_eq!(u16::from_le_bytes(header[32..34].try_into().unwrap()), 2);
        assert_eq!(u16::from_le_bytes(header[34..36].try_into().unwrap()), 16);
        assert_eq!(&header[36..40], b"data");
        assert_eq!(
            u32::from_le_bytes(header[40..44].try_into().unwrap()),
            32_000
        );
    }

    #[test]
    fn a_stale_header_is_repaired_to_the_file() -> std::io::Result<()> {
        let path =
            std::env::temp_dir().join(format!("natizap-rec-stale-{}.wav", std::process::id()));
        let mut bytes = header(16_000, 0).to_vec();
        bytes.extend_from_slice(&[0_u8; 3_200]);
        std::fs::write(&path, &bytes)?;
        repair_header(&path, u64::try_from(bytes.len()).unwrap_or(0));
        let fixed = std::fs::read(&path)?;
        std::fs::remove_file(&path)?;
        assert_eq!(u32::from_le_bytes(fixed[40..44].try_into().unwrap()), 3_200);
        assert_eq!(
            u32::from_le_bytes(fixed[24..28].try_into().unwrap()),
            16_000
        );
        Ok(())
    }

    #[test]
    fn a_contact_name_becomes_a_folder_name() {
        assert_eq!(folder_name("Ana / work: \"plans\""), "Ana _ work_ _plans_");
        assert_eq!(folder_name("  ..  "), "call");
    }

    #[test]
    fn both_sides_are_mixed_and_the_short_one_padded() -> std::io::Result<()> {
        let path = std::env::temp_dir().join(format!("natizap-rec-{}.wav", std::process::id()));
        let (microphone, own) = async_channel::unbounded();
        let (speaker, theirs) = async_channel::unbounded();
        let recording = Recording::start(path.clone(), 16_000, own, theirs, None)?;
        microphone.try_send(vec![1_000; 960]).ok();
        speaker.try_send(vec![3_000; 480]).ok();
        drop(microphone);
        drop(speaker);
        recording.finish();
        let bytes = std::fs::read(&path)?;
        std::fs::remove_file(&path)?;
        assert_eq!(bytes.len(), 44 + 960 * 2);
        let sample =
            |at: usize| i16::from_le_bytes(bytes[44 + at * 2..46 + at * 2].try_into().unwrap());
        assert_eq!(sample(0), 2_000);
        assert_eq!(sample(959), 500);
        Ok(())
    }

    #[test]
    fn a_video_recording_holds_the_pictures_and_the_mixed_sound() -> std::io::Result<()> {
        let path =
            std::env::temp_dir().join(format!("natizap-rec-video-{}.mp4", std::process::id()));
        let (microphone, own) = async_channel::unbounded();
        let (speaker, theirs) = async_channel::unbounded();
        let taps = VideoTaps::default();
        let (pictures, main) = async_channel::bounded(30);
        *taps
            .main
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(main);
        let recording = Recording::start(path.clone(), 16_000, own, theirs, Some(taps))?;
        let picture = natizap_playback::Picture {
            width: 64,
            height: 48,
            bgra: vec![128; 64 * 48 * 4],
        };
        // About a second of call: pictures at its cadence, sound
        // from both sides, in real time as the writer clocks it.
        for _ in 0..15 {
            pictures.try_send(picture.clone()).ok();
            microphone.try_send(vec![1_000; 1_066]).ok();
            speaker.try_send(vec![3_000; 1_066]).ok();
            std::thread::sleep(std::time::Duration::from_millis(66));
        }
        drop(microphone);
        drop(speaker);
        recording.finish();
        let probe = natizap_playback::probe(&path)
            .map_err(|error| std::io::Error::other(error.to_string()))?;
        std::fs::remove_file(&path)?;
        assert_eq!(probe.width, Some(1280));
        assert_eq!(probe.height, Some(720));
        Ok(())
    }
}
