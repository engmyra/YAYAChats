//! Recording a video note: the camera cropped to a square and encoded as
//! H.264, the microphone as AAC, both in the MP4 WhatsApp sends video
//! notes as. The user sees themselves as in a mirror while recording; the
//! note keeps the picture the right way round, as the phone does.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use ffmpeg::format::Pixel;
use ffmpeg::software::scaling;
use ffmpeg::util::frame;
use ffmpeg_next as ffmpeg;
use image::RgbaImage;

use crate::Picture;
use crate::camera::{Capture, input};
use crate::feed::{FeedWriter, VideoFeed, feed};
use crate::h264::{FRAME_RATE, H264Encoder, Source};
use crate::mp4::{self, SOUND_RATE};
use crate::pipeline::mirrored;
use crate::record::{Heard, RecordError, Recorder};
use crate::remote_video::VideoError;

/// The longest video note WhatsApp takes, in seconds.
const LONGEST_SECONDS: usize = 60;
/// The longest video note WhatsApp takes.
pub const NOTE_LONGEST: Duration = Duration::from_secs(LONGEST_SECONDS as u64);
/// The side of a video note's square picture, at most.
const SIDE: u32 = 480;
/// Pictures in the longest note.
const MOST_PICTURES: usize = LONGEST_SECONDS * FRAME_RATE as usize;

/// Why a video note could not be recorded or saved.
#[derive(Debug, thiserror::Error)]
pub enum NoteError {
    /// The camera would not open or failed.
    #[error(transparent)]
    Camera(#[from] VideoError),
    /// The microphone would not open.
    #[error(transparent)]
    Microphone(#[from] RecordError),
    /// The pictures could not be encoded.
    #[error("could not encode the video: {0}")]
    Encode(#[from] openh264::Error),
    /// FFmpeg could not convert the pictures or write the file.
    #[error("{0}")]
    Media(#[from] ffmpeg::Error),
    /// The camera gave no picture.
    #[error("nothing was recorded")]
    Empty,
}

/// A video note being recorded. Dropping it throws the recording away.
pub struct NoteRecorder {
    stop: Arc<AtomicBool>,
    capture: Option<JoinHandle<Result<Pictures, NoteError>>>,
    microphone: Option<Recorder>,
    preview: VideoFeed,
}

impl std::fmt::Debug for NoteRecorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NoteRecorder").finish_non_exhaustive()
    }
}

impl Drop for NoteRecorder {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl NoteRecorder {
    /// Starts recording from `camera`, or the default camera, and the
    /// default microphone. Blocks while the camera opens; run it off the
    /// UI thread.
    ///
    /// # Errors
    ///
    /// Fails when the camera or the microphone will not open.
    pub fn start(camera: Option<&str>) -> Result<Self, NoteError> {
        let capture = Capture::open(input(camera)?)?;
        let microphone = Recorder::start()?;
        let (writer, preview) = feed();
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&stop);
        let capture = std::thread::Builder::new()
            .name("natizap-note".into())
            .spawn(move || record(capture, &stopping, &writer))
            .map_err(|error| VideoError::Thread(error.to_string()))?;
        Ok(Self {
            stop,
            capture: Some(capture),
            microphone: Some(microphone),
            preview,
        })
    }

    /// The square the camera sees, as in a mirror, to show the user.
    #[must_use]
    pub fn preview(&self) -> VideoFeed {
        self.preview.clone()
    }

    /// How long it has been recording.
    #[must_use]
    pub fn elapsed(&self) -> Duration {
        self.microphone
            .as_ref()
            .map_or(Duration::ZERO, Recorder::elapsed)
    }

    /// Stops recording and hands back what was recorded, to [`save_note`]
    /// off the UI thread.
    ///
    /// # Errors
    ///
    /// Fails when the camera failed while recording.
    pub fn stop(mut self) -> Result<NoteTake, NoteError> {
        self.stop.store(true, Ordering::Relaxed);
        let pictures = match self.capture.take().map(JoinHandle::join) {
            Some(Ok(pictures)) => pictures?,
            Some(Err(_)) | None => {
                return Err(VideoError::Thread("the camera's thread failed".into()).into());
            }
        };
        let heard = self
            .microphone
            .take()
            .map(Recorder::stop)
            .ok_or(NoteError::Empty)?;
        Ok(NoteTake { pictures, heard })
    }
}

/// What a finished recording holds, before it is saved.
#[derive(Debug)]
pub struct NoteTake {
    pictures: Pictures,
    heard: Heard,
}

/// A recording's pictures, encoded.
#[derive(Debug)]
struct Pictures {
    /// Annex-B access units at [`FRAME_RATE`], a keyframe first.
    units: Vec<Vec<u8>>,
    /// The side of their square.
    side: u32,
    /// The first, for the preview sent along.
    first: Option<RgbaImage>,
}

/// A saved video note, ready to send.
#[derive(Debug, Clone)]
pub struct VideoNote {
    /// The side of its square picture.
    pub side: u32,
    /// How long it plays, rounded up to a whole second.
    pub seconds: u32,
    /// Its first picture, for the preview sent along.
    pub first: RgbaImage,
}

/// Writes `take` as an MP4 at `path`.
///
/// Blocks while it encodes the sound and writes; run it off the UI thread.
///
/// # Errors
///
/// Fails when nothing was recorded or the file cannot be written.
pub fn save_note(take: &NoteTake, path: &Path) -> Result<VideoNote, NoteError> {
    save(&take.pictures, &take.heard.samples_at(SOUND_RATE), path)
}

fn save(pictures: &Pictures, sound: &[f32], path: &Path) -> Result<VideoNote, NoteError> {
    let Some(first) = pictures.first.clone() else {
        return Err(NoteError::Empty);
    };
    let sound = &sound[..sound.len().min(SOUND_RATE as usize * LONGEST_SECONDS)];
    mp4::write(
        &pictures.units,
        (pictures.side, pictures.side),
        Some(sound),
        path,
    )?;
    let seen = (pictures.units.len() as u64).div_ceil(u64::from(FRAME_RATE));
    let heard = (sound.len() as u64).div_ceil(u64::from(SOUND_RATE));
    Ok(VideoNote {
        side: pictures.side,
        seconds: u32::try_from(seen.max(heard)).unwrap_or(u32::MAX).max(1),
        first,
    })
}

/// Records from `capture` until `stop` is set or the note is as long as
/// it may be, showing each square on `preview`.
fn record(
    capture: Capture,
    stop: &AtomicBool,
    preview: &FeedWriter,
) -> Result<Pictures, NoteError> {
    let mut squares = Squares::new()?;
    let started = Instant::now();
    let mut failed = None;
    capture.each(stop, |picture| {
        match squares.take(picture, started.elapsed()) {
            Ok(Some(shown)) => preview.show(shown),
            Ok(None) => {}
            Err(error) => failed = Some(error),
        }
        failed.is_none() && squares.units.len() < MOST_PICTURES
    });
    match failed {
        Some(error) => Err(error),
        None => Ok(squares.pictures()),
    }
}

/// The camera's pictures cropped to a square in the middle, encoded at
/// [`FRAME_RATE`] whatever pace the camera keeps.
struct Squares {
    encoder: H264Encoder,
    to_bgra: Option<(scaling::Context, (Pixel, u32, u32))>,
    to_yuv: Option<(scaling::Context, u32)>,
    bgra: frame::Video,
    yuv: frame::Video,
    units: Vec<Vec<u8>>,
    side: u32,
    first: Option<RgbaImage>,
}

impl std::fmt::Debug for Squares {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Squares")
            .field("pictures", &self.units.len())
            .field("side", &self.side)
            .finish_non_exhaustive()
    }
}

impl Squares {
    fn new() -> Result<Self, NoteError> {
        Ok(Self {
            encoder: H264Encoder::new(Source::Camera)?,
            to_bgra: None,
            to_yuv: None,
            bgra: frame::Video::empty(),
            yuv: frame::Video::empty(),
            units: Vec::new(),
            side: 0,
            first: None,
        })
    }

    /// What was encoded.
    fn pictures(self) -> Pictures {
        Pictures {
            units: self.units,
            side: self.side,
            first: self.first,
        }
    }

    /// Encodes `picture`, which came `at` into the recording, as often as
    /// the pictures due by then need, and gives its square as the user
    /// should see it. A picture that came early for its turn is skipped.
    fn take(&mut self, picture: &frame::Video, at: Duration) -> Result<Option<Picture>, NoteError> {
        let due = usize::try_from(at.as_millis() * u128::from(FRAME_RATE) / 1000)
            .unwrap_or(usize::MAX)
            .saturating_add(1)
            .min(MOST_PICTURES);
        if due <= self.units.len() {
            return Ok(None);
        }
        let (width, height) = (picture.width(), picture.height());
        let wanted = (picture.format(), width, height);
        if self
            .to_bgra
            .as_ref()
            .is_none_or(|(_, made)| *made != wanted)
        {
            let context = scaling::Context::get(
                picture.format(),
                width,
                height,
                Pixel::BGRA,
                width,
                height,
                scaling::Flags::BILINEAR,
            )?;
            self.to_bgra = Some((context, wanted));
        }
        if let Some((context, _)) = self.to_bgra.as_mut() {
            context.run(picture, &mut self.bgra)?;
        }
        let side = width.min(height) & !1;
        let square = crop(&self.bgra, side);
        if self.to_yuv.as_ref().is_none_or(|(_, made)| *made != side) {
            let out = side.min(SIDE);
            let context = scaling::Context::get(
                Pixel::BGRA,
                side,
                side,
                Pixel::YUV420P,
                out,
                out,
                scaling::Flags::BILINEAR,
            )?;
            self.to_yuv = Some((context, side));
            self.side = out;
        }
        if let Some((context, _)) = self.to_yuv.as_mut() {
            context.run(&packed_frame(&square, side), &mut self.yuv)?;
        }
        while self.units.len() < due {
            let keyframe = self.units.is_empty();
            self.units.push(self.encoder.encode(&self.yuv, keyframe)?);
        }
        if self.first.is_none() {
            self.first = Some(rgba(&square, side));
        }
        Ok(Some(Picture {
            width: side,
            height: side,
            bgra: mirrored(square, side),
        }))
    }
}

/// The `side` by `side` square in the middle of `bgra`, rows packed.
fn crop(bgra: &frame::Video, side: u32) -> Vec<u8> {
    let (left, top) = (
        (bgra.width() - side) as usize / 2,
        (bgra.height() - side) as usize / 2,
    );
    let (stride, row) = (bgra.stride(0), side as usize * 4);
    let data = bgra.data(0);
    let mut square = Vec::with_capacity(row * side as usize);
    for y in top..top + side as usize {
        let start = y * stride + left * 4;
        square.extend_from_slice(&data[start..start + row]);
    }
    square
}

/// `square`, packed BGRA rows `side` wide, as a frame FFmpeg can scale.
fn packed_frame(square: &[u8], side: u32) -> frame::Video {
    let mut picture = frame::Video::new(Pixel::BGRA, side, side);
    let (into, row) = (picture.stride(0), side as usize * 4);
    let data = picture.data_mut(0);
    for (y, from) in square.chunks_exact(row).enumerate() {
        data[y * into..y * into + row].copy_from_slice(from);
    }
    picture
}

/// `square`, packed BGRA, as an RGBA image.
fn rgba(square: &[u8], side: u32) -> RgbaImage {
    let swapped: Vec<u8> = square
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|pixel| [pixel[2], pixel[1], pixel[0], pixel[3]])
        .collect();
    RgbaImage::from_raw(side, side, swapped).unwrap_or_else(|| RgbaImage::new(side, side))
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    /// A 640 by 480 camera picture whose shade moves with `index`, the
    /// left half darker so mirroring shows.
    fn picture(index: u8) -> frame::Video {
        let mut picture = frame::Video::new(Pixel::YUV420P, 640, 480);
        for plane in 0..3 {
            let shade = if plane == 0 {
                index.wrapping_mul(8)
            } else {
                128
            };
            picture.data_mut(plane).fill(shade);
        }
        picture
    }

    #[test]
    fn records_a_square_note_with_sound_that_plays_as_long_as_it_was_recorded() -> TestResult {
        ffmpeg::init()?;
        let mut squares = Squares::new()?;
        // Two seconds from a camera running at thirty pictures a second.
        for index in 0..60_u8 {
            let at = Duration::from_millis(u64::from(index) * 1000 / 30);
            squares.take(&picture(index), at)?;
        }
        assert_eq!(squares.units.len(), 30);
        // A soft square wave, two seconds long.
        let sound: Vec<f32> = (0..SOUND_RATE * 2)
            .map(|index| if index / 50 % 2 == 0 { 0.3 } else { -0.3 })
            .collect();
        let path = std::env::temp_dir().join(format!("natizap-note-{}.mp4", std::process::id()));
        let note = save(&squares.pictures(), &sound, &path)?;
        let found = crate::probe(&path);
        let kinds: Vec<ffmpeg::media::Type> = ffmpeg::format::input(&path)?
            .streams()
            .map(|stream| stream.parameters().medium())
            .collect();
        std::fs::remove_file(&path)?;
        let found = found?;
        assert_eq!(
            kinds,
            [ffmpeg::media::Type::Video, ffmpeg::media::Type::Audio]
        );
        assert_eq!((note.side, note.seconds), (480, 2));
        assert_eq!((found.width, found.height), (Some(480), Some(480)));
        assert_eq!(note.first.dimensions(), (480, 480));
        Ok(())
    }

    #[test]
    fn shows_the_square_mirrored_and_skips_pictures_early_for_their_turn() -> TestResult {
        ffmpeg::init()?;
        let mut squares = Squares::new()?;
        let shown = squares.take(&picture(1), Duration::ZERO)?;
        assert_eq!(
            shown.map(|shown| (shown.width, shown.height)),
            Some((480, 480))
        );
        assert!(
            squares
                .take(&picture(2), Duration::from_millis(10))?
                .is_none()
        );
        Ok(())
    }

    #[test]
    fn crops_the_middle_of_a_wide_picture() {
        let mut wide = frame::Video::new(Pixel::BGRA, 6, 2);
        let stride = wide.stride(0);
        for y in 0..2 {
            for x in 0..6 {
                wide.data_mut(0)[y * stride + x * 4] = u8::try_from(x).unwrap_or(0);
            }
        }
        let square = crop(&wide, 2);
        let blues: Vec<u8> = square
            .as_chunks::<4>()
            .0
            .iter()
            .map(|pixel| pixel[0])
            .collect();
        assert_eq!(blues, [2, 3, 2, 3]);
    }
}
