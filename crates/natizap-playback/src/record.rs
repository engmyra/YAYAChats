//! Recording a voice note: the microphone through `cpal`, encoded as Opus
//! in an Ogg file, which is what WhatsApp sends voice notes as.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use cpal::Stream;
use cpal::traits::StreamTrait as _;
use ffmpeg::util::frame;
use ffmpeg::{ChannelLayout, Dictionary, codec, format};
use ffmpeg_next as ffmpeg;

use crate::audio::open_microphone;

/// How much the microphone hands over at a time.
const PERIOD: Duration = Duration::from_millis(40);
/// Opus's own rate, which WhatsApp's voice notes use.
const RATE: u32 = 48_000;
/// [`RATE`] as FFmpeg takes it.
const RATE_I32: i32 = 48_000;
/// Bars in a voice note's waveform, as the phone sends it.
const BARS: usize = 64;

/// Why recording failed.
#[derive(Debug, thiserror::Error)]
pub enum RecordError {
    /// There is no microphone.
    #[error("no microphone found")]
    NoMicrophone,
    /// The microphone could not be opened or read.
    #[error("the microphone failed: {0}")]
    Microphone(String),
    /// The recording could not be encoded or written.
    #[error("could not save the recording: {0}")]
    Encode(#[from] ffmpeg::Error),
    /// Nothing was recorded.
    #[error("nothing was recorded")]
    Empty,
}

/// A voice note being recorded. Dropping it throws the recording away.
pub struct Recorder {
    _stream: Stream,
    /// What was heard, the channels interleaved.
    samples: Arc<Mutex<Vec<f32>>>,
    channels: usize,
    rate: u32,
    /// While true the microphone callback throws samples away
    /// (fix428): pausing keeps the stream open, so resuming
    /// appends to the same note with no gap of silence in it.
    paused: Arc<AtomicBool>,
    /// Recording time, paused stretches excluded (fix428).
    clock: Mutex<Clock>,
}

/// A recording's clock: time banked before the current stretch,
/// and when that stretch began — `None` while paused, so paused
/// time never counts (fix428).
struct Clock {
    banked: Duration,
    since: Option<Instant>,
}

impl Clock {
    fn new(now: Instant) -> Self {
        Self {
            banked: Duration::ZERO,
            since: Some(now),
        }
    }

    fn elapsed(&self, now: Instant) -> Duration {
        self.banked
            + self
                .since
                .map_or(Duration::ZERO, |since| now.duration_since(since))
    }

    fn paused(&self) -> bool {
        self.since.is_none()
    }

    /// Banks the current stretch; pausing twice changes nothing.
    fn pause(&mut self, now: Instant) {
        if let Some(since) = self.since.take() {
            self.banked += now.duration_since(since);
        }
    }

    /// Starts a new stretch; resuming while running changes
    /// nothing.
    fn resume(&mut self, now: Instant) {
        if self.since.is_none() {
            self.since = Some(now);
        }
    }
}

/// Appends `input` to `samples` unless paused, when the
/// microphone's samples are thrown away (fix428).
fn append_unless_paused(samples: &Mutex<Vec<f32>>, paused: &AtomicBool, input: &[f32]) {
    if paused.load(Ordering::SeqCst) {
        return;
    }
    samples
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .extend_from_slice(input);
}

impl std::fmt::Debug for Recorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Recorder")
            .field("rate", &self.rate)
            .finish_non_exhaustive()
    }
}

/// A finished voice note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recording {
    /// How long it plays.
    pub seconds: u32,
    /// Loudness over its length: 64 values, 0 to 100.
    pub waveform: Vec<u8>,
}

impl Recorder {
    /// Starts recording from the default microphone.
    ///
    /// # Errors
    ///
    /// Fails when there is no microphone or it cannot be opened.
    pub fn start() -> Result<Self, RecordError> {
        let device = crate::devices::microphone(None).ok_or(RecordError::NoMicrophone)?;
        let samples: Arc<Mutex<Vec<f32>>> = Arc::default();
        let heard = Arc::clone(&samples);
        let paused = Arc::new(AtomicBool::new(false));
        let callback_paused = Arc::clone(&paused);
        let (stream, config) = open_microphone(
            &device,
            PERIOD,
            |_| {
                move |input: &[f32]| {
                    append_unless_paused(&heard, &callback_paused, input);
                }
            },
            |error| tracing::warn!(%error, "microphone failed"),
        )
        .map_err(RecordError::Microphone)?;
        stream
            .play()
            .map_err(|error| RecordError::Microphone(error.to_string()))?;
        Ok(Self {
            _stream: stream,
            samples,
            channels: usize::from(config.channels).max(1),
            rate: config.sample_rate,
            paused,
            clock: Mutex::new(Clock::new(Instant::now())),
        })
    }

    /// How long it has been recording, paused stretches
    /// excluded (fix428).
    #[must_use]
    pub fn elapsed(&self) -> Duration {
        self.clock
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .elapsed(Instant::now())
    }

    /// Pauses (fix428): the microphone stays open but its
    /// samples are thrown away and the clock stops, so
    /// [`resume`](Self::resume) appends to the same note.
    /// Pausing while paused changes nothing.
    pub fn pause(&self) {
        self.paused.store(true, Ordering::SeqCst);
        self.clock
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pause(Instant::now());
    }

    /// Resumes a paused recording, appending to the same note
    /// (fix428). Resuming while recording changes nothing.
    pub fn resume(&self) {
        self.clock
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .resume(Instant::now());
        self.paused.store(false, Ordering::SeqCst);
    }

    /// Whether the recording is paused (fix428).
    #[must_use]
    pub fn paused(&self) -> bool {
        self.clock
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .paused()
    }

    /// The microphone's recent peaks, oldest first, one bar per
    /// tenth of a second ending now: the live waveform a recording
    /// bar draws, so the voice shows while it is recorded. Peaks
    /// are shares of full scale; silence is zeroes.
    #[must_use]
    pub fn wave(&self, bars: usize) -> Vec<f32> {
        let samples = self.samples.lock().unwrap_or_else(PoisonError::into_inner);
        wave_peaks(
            &samples,
            self.channels,
            (self.rate / 10).max(1) as usize,
            bars,
        )
    }

    /// What was heard so far, the microphone still listening: e.g. for
    /// dictation to write it down as it is said.
    #[must_use]
    pub fn heard(&self) -> Heard {
        let interleaved = self
            .samples
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        self.handed(interleaved)
    }

    /// Stops recording and hands back what was heard, to [`save`] off the
    /// UI thread.
    #[must_use]
    pub fn stop(self) -> Heard {
        let interleaved =
            std::mem::take(&mut *self.samples.lock().unwrap_or_else(PoisonError::into_inner));
        self.handed(interleaved)
    }

    /// `interleaved` as handed over: mixed down later, off the UI thread.
    fn handed(&self, interleaved: Vec<f32>) -> Heard {
        Heard {
            interleaved,
            channels: self.channels,
            rate: self.rate,
        }
    }
}

/// What the microphone heard, at the microphone's rate.
#[derive(Debug, Clone)]
pub struct Heard {
    /// The channels interleaved, as the microphone gives them.
    interleaved: Vec<f32>,
    channels: usize,
    rate: u32,
}

impl Heard {
    /// What was heard, mono, at `rate` samples a second: e.g. for the
    /// speech model, which listens at its own rate.
    #[must_use]
    pub fn samples_at(&self, rate: u32) -> Vec<f32> {
        resample(&self.mono(), self.rate, rate)
    }

    /// How long it plays.
    #[must_use]
    #[expect(
        clippy::cast_precision_loss,
        reason = "a recording's frames are far inside f64's exact range"
    )]
    pub fn length(&self) -> Duration {
        Duration::from_secs_f64(self.frames() as f64 / f64::from(self.rate.max(1)))
    }

    /// The peaks of `bars` stretches over its length, oldest first, as
    /// shares of full scale: a finished voice note's waveform, drawn the
    /// way the live one is while it is recorded.
    #[must_use]
    pub fn peaks(&self, bars: usize) -> Vec<f32> {
        let bucket = self.frames().div_ceil(bars.max(1)).max(1);
        wave_peaks(&self.interleaved, self.channels, bucket, bars)
    }

    /// How many frames were heard, a frame being every channel's sample.
    fn frames(&self) -> usize {
        self.interleaved.len() / self.channels.max(1)
    }

    /// The channels averaged: voice notes are mono.
    fn mono(&self) -> Vec<f32> {
        #[expect(
            clippy::cast_precision_loss,
            reason = "a sound card has a handful of channels"
        )]
        let channels = self.channels as f32;
        self.interleaved
            .chunks(self.channels)
            .map(|frame| frame.iter().sum::<f32>() / channels)
            .collect()
    }
}

/// The peaks of the last `bars` stretches of `bucket_frames`
/// frames in `interleaved`, oldest first, left-padded with
/// silence before the recording is that long.
fn wave_peaks(interleaved: &[f32], channels: usize, bucket_frames: usize, bars: usize) -> Vec<f32> {
    if bars == 0 {
        return Vec::new();
    }
    let bucket = bucket_frames.max(1) * channels.max(1);
    let mut peaks = vec![0.0; bars];
    let tail = &interleaved[interleaved.len().saturating_sub(bucket * bars)..];
    for (index, stretch) in tail.chunks(bucket).enumerate() {
        // The newest stretch is the last bar, however short the
        // recording still is.
        let at = bars - tail.len().div_ceil(bucket) + index;
        peaks[at] = stretch
            .iter()
            .fold(0.0_f32, |peak, sample| peak.max(sample.abs()))
            .min(1.0);
    }
    peaks
}

/// Encodes `heard` as an Opus voice note at `path`.
///
/// Blocks while encoding; run it off the UI thread.
///
/// # Errors
///
/// Fails when nothing was heard or the file cannot be encoded or written.
pub fn save(heard: &Heard, path: &Path) -> Result<Recording, RecordError> {
    let samples = heard.samples_at(RATE);
    if samples.is_empty() {
        return Err(RecordError::Empty);
    }
    encode(&samples, path)?;
    Ok(Recording {
        seconds: u32::try_from(samples.len() / RATE as usize).unwrap_or(u32::MAX),
        waveform: waveform(&samples),
    })
}

/// `samples` at `to` instead of `from` samples a second, by straight lines
/// between neighbours: plenty for a voice.
#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "positions in a recording are far below f64's exact range"
)]
fn resample(samples: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || samples.is_empty() {
        return samples.to_vec();
    }
    let step = f64::from(from) / f64::from(to);
    let count = (samples.len() as f64 / step) as usize;
    (0..count)
        .map(|index| {
            let at = index as f64 * step;
            let before = at as usize;
            let after = (before + 1).min(samples.len() - 1);
            let weight = (at - before as f64) as f32;
            samples[before] * (1.0 - weight) + samples[after] * weight
        })
        .collect()
}

/// Loudness over `samples`' length: the peak of each of 64 stretches,
/// scaled so the loudest is 100.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "values are clamped to 0..=100 first"
)]
fn waveform(samples: &[f32]) -> Vec<u8> {
    let stretch = samples.len().div_ceil(BARS).max(1);
    let peaks: Vec<f32> = samples
        .chunks(stretch)
        .map(|chunk| {
            chunk
                .iter()
                .fold(0.0_f32, |peak, sample| peak.max(sample.abs()))
        })
        .collect();
    let loudest = peaks
        .iter()
        .copied()
        .fold(0.0_f32, f32::max)
        .max(f32::EPSILON);
    peaks
        .iter()
        .map(|peak| (peak / loudest * 100.0).round().clamp(0.0, 100.0) as u8)
        .collect()
}

fn encode(samples: &[f32], path: &Path) -> Result<(), ffmpeg::Error> {
    ffmpeg::init()?;
    let mut output = format::output_as(path, "ogg")?;
    let codec = ffmpeg::encoder::find(codec::Id::OPUS).ok_or(ffmpeg::Error::EncoderNotFound)?;
    let mut stream = output.add_stream(codec)?;
    let mut encoder = codec::context::Context::new_with_codec(codec)
        .encoder()
        .audio()?;
    encoder.set_rate(RATE_I32);
    encoder.set_channel_layout(ChannelLayout::MONO);
    encoder.set_format(format::Sample::F32(format::sample::Type::Planar));
    encoder.set_bit_rate(32_000);
    encoder.set_time_base((1, RATE_I32));
    // FFmpeg's own Opus encoder is marked experimental.
    let mut options = Dictionary::new();
    options.set("strict", "experimental");
    let mut encoder = encoder.open_as_with(codec, options)?;
    stream.set_parameters(&encoder);
    output.write_header()?;
    let stream_time_base = output
        .stream(0)
        .map_or(encoder.time_base(), |stream| stream.time_base());

    let frame_size = usize::try_from(encoder.frame_size()).unwrap_or(960).max(1);
    let mut pts = 0_i64;
    for chunk in samples.chunks(frame_size) {
        let mut audio = frame::Audio::new(
            format::Sample::F32(format::sample::Type::Planar),
            frame_size,
            ChannelLayout::MONO,
        );
        audio.set_rate(RATE);
        audio.set_pts(Some(pts));
        let plane = audio.plane_mut::<f32>(0);
        plane[..chunk.len()].copy_from_slice(chunk);
        plane[chunk.len()..].fill(0.0);
        pts += i64::try_from(frame_size).unwrap_or(i64::MAX);
        encoder.send_frame(&audio)?;
        write_packets(&mut encoder, &mut output, stream_time_base)?;
    }
    encoder.send_eof()?;
    write_packets(&mut encoder, &mut output, stream_time_base)?;
    output.write_trailer()
}

fn write_packets(
    encoder: &mut ffmpeg::encoder::Audio,
    output: &mut format::context::Output,
    stream_time_base: ffmpeg::Rational,
) -> Result<(), ffmpeg::Error> {
    let mut packet = ffmpeg::Packet::empty();
    while encoder.receive_packet(&mut packet).is_ok() {
        packet.set_stream(0);
        packet.rescale_ts(encoder.time_base(), stream_time_base);
        packet.write_interleaved(output)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_excludes_paused_stretches() {
        let start = Instant::now();
        let at = |seconds: u64| start + Duration::from_secs(seconds);
        let mut clock = Clock::new(start);
        assert_eq!(clock.elapsed(at(5)), Duration::from_secs(5));
        clock.pause(at(5));
        assert!(clock.paused());
        // A minute paused counts for nothing, and pausing
        // again does not bank it either.
        clock.pause(at(65));
        assert_eq!(clock.elapsed(at(65)), Duration::from_secs(5));
        clock.resume(at(65));
        assert!(!clock.paused());
        // Resuming while running does not restart the stretch.
        clock.resume(at(66));
        assert_eq!(clock.elapsed(at(68)), Duration::from_secs(8));
        clock.pause(at(68));
        clock.resume(at(100));
        assert_eq!(clock.elapsed(at(101)), Duration::from_secs(9));
    }

    #[test]
    fn paused_samples_are_thrown_away_and_resume_appends() {
        let samples: Mutex<Vec<f32>> = Mutex::default();
        let paused = AtomicBool::new(false);
        append_unless_paused(&samples, &paused, &[0.1, 0.2]);
        paused.store(true, Ordering::SeqCst);
        append_unless_paused(&samples, &paused, &[0.9, 0.9]);
        paused.store(false, Ordering::SeqCst);
        append_unless_paused(&samples, &paused, &[0.3]);
        assert_eq!(
            *samples.lock().unwrap_or_else(PoisonError::into_inner),
            vec![0.1, 0.2, 0.3]
        );
    }

    #[test]
    fn hands_what_was_heard_at_the_rate_asked() {
        let heard = Heard {
            interleaved: vec![0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0],
            channels: 1,
            rate: 48_000,
        };
        assert_eq!(heard.samples_at(48_000).len(), 8);
        assert_eq!(heard.samples_at(16_000).len(), 2);
        assert_eq!(heard.samples_at(96_000).len(), 16);
    }

    #[test]
    fn the_live_wave_shows_recent_peaks_and_pads_with_silence() {
        // Two buckets of four frames: a loud word, then quiet.
        let samples = [0.0, 0.5, -0.25, 0.0, 0.01, 0.0, 0.0, -0.02];
        assert_eq!(wave_peaks(&samples, 1, 4, 4), vec![0.0, 0.0, 0.5, 0.02]);
        // Only the newest bars are kept once it runs long.
        assert_eq!(wave_peaks(&samples, 1, 4, 1), vec![0.02]);
        assert_eq!(wave_peaks(&[], 1, 4, 3), vec![0.0, 0.0, 0.0]);
    }

    #[test]
    fn saves_a_voice_note_ffmpeg_reads_back() -> Result<(), Box<dyn std::error::Error>> {
        let rate = 44_100;
        #[expect(clippy::cast_precision_loss, reason = "test indices are small")]
        let tone: Vec<f32> = (0..rate * 2)
            .map(|index| (index as f32 * 0.05).sin() * 0.5)
            .collect();
        let path = std::env::temp_dir().join("natizap-record-test.ogg");
        let recording = save(
            &Heard {
                interleaved: tone,
                channels: 1,
                rate: 44_100,
            },
            &path,
        )?;
        assert_eq!(recording.seconds, 2);
        assert_eq!(recording.waveform.len(), BARS);
        let probed = crate::probe(&path)?;
        let seconds = probed
            .duration
            .map_or_default(|duration| duration.as_secs_f32());
        assert!((1.9..2.2).contains(&seconds), "plays {seconds}s");
        Ok(())
    }
}
