//! Speech to text on this computer: whisper.cpp, with a model downloaded
//! once, on the user's say, so voice notes are transcribed without their
//! sound leaving the machine.
//!
//! Everything here blocks: call it off the UI thread.

use std::fs::File;
use std::io::{BufWriter, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Once;

mod helper;

pub use helper::{HELPER_ARG, IsolatedListener, run_helper};

use sha2::{Digest as _, Sha256};
use whisper_rs::{
    FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState,
};

/// Where the model comes from: whisper.cpp's multilingual base model,
/// small enough to download and quick on a CPU, good with Portuguese.
const MODEL_URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.bin";
/// The model's SHA-256, so a broken or altered download is refused.
const MODEL_SHA256: &str = "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe";
const MODEL_FILE: &str = "ggml-base.bin";
/// How big the download is, in megabytes, to tell the user before.
pub const MODEL_MEGABYTES: u32 = 148;
/// The sample rate whisper listens at.
pub const SAMPLE_RATE: u32 = 16_000;

/// The processor features this machine has, for the log line before
/// the model runs: the helper once died with an illegal instruction
/// (0xc000001d) because ggml was compiled for the build machine's
/// AVX512/AVX2 kernels, and the next report should say what the
/// user's processor actually offers. The Windows build pins ggml
/// to SSE4.2, so this is evidence, not a gate.
#[must_use]
pub fn cpu_summary() -> String {
    #[cfg(target_arch = "x86_64")]
    {
        let feature = |name: &str, has: bool| format!("{name}={}", if has { "yes" } else { "no" });
        [
            feature("sse4.2", std::is_x86_feature_detected!("sse4.2")),
            feature("avx", std::is_x86_feature_detected!("avx")),
            feature("avx2", std::is_x86_feature_detected!("avx2")),
            feature("fma", std::is_x86_feature_detected!("fma")),
            feature("bmi2", std::is_x86_feature_detected!("bmi2")),
            feature("avx512f", std::is_x86_feature_detected!("avx512f")),
        ]
        .join(" ")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        std::env::consts::ARCH.to_owned()
    }
}

/// Whether the processor is quick enough for the careful beam
/// search: without AVX2 and FMA the SSE4.2 baseline kernels hear a
/// note greedily instead, so transcribing still finishes.
fn careful_decoding() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("fma")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        true
    }
}

/// Why speech could not be turned into text.
#[derive(Debug, thiserror::Error)]
pub enum SpeechError {
    #[error("could not download the speech model: {0}")]
    Download(#[from] ureq::Error),
    #[error("the speech model downloaded does not match the one expected")]
    Checksum,
    #[error("could not keep the speech model: {0}")]
    Disk(#[from] std::io::Error),
    #[error("the speech model failed: {0}")]
    Whisper(#[from] whisper_rs::WhisperError),
    #[error("the speech model's path is not valid text")]
    Path,
    #[error("the speech model crashed inside: {0}")]
    Panicked(String),
    #[error("there is no sound to transcribe")]
    Silence,
    #[error("the speech helper failed: {0}")]
    Helper(String),
    #[error("the speech model crashed in its helper process ({0}); YAYAChats stayed open")]
    HelperCrashed(String),
    #[error("transcribing took too long and was stopped")]
    HelperTimeout,
}

/// The panic's words, for an error a person can be shown.
fn panic_words(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|words| (*words).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "no words".to_owned())
}

/// The speech model, kept in a folder of the user's data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpeechModel {
    path: PathBuf,
}

impl SpeechModel {
    /// The model kept in `dir`, downloaded or not.
    #[must_use]
    pub fn in_dir(dir: &Path) -> Self {
        Self {
            path: dir.join(MODEL_FILE),
        }
    }

    /// The model as the log names it: its file and size, so a
    /// failure report shows which model the helper was handed.
    #[must_use]
    pub fn describe(&self) -> String {
        let size = std::fs::metadata(&self.path).map_or(0, |meta| meta.len());
        format!("{} ({size} bytes)", self.path.display())
    }

    /// Whether the model is on disk, ready to use.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        // A file merely present is not the model: a truncated
        // copy left by an interrupted install or a disk error
        // once counted as ready, and whisper then took the
        // whole process down reading it. The real model is
        // about 148 MB; anything far under that is downloaded
        // again instead of trusted.
        std::fs::metadata(&self.path).is_ok_and(|meta| meta.len() > 100 * 1024 * 1024)
    }

    /// Downloads the model, checking it, unless it is there already.
    ///
    /// # Errors
    ///
    /// Fails on the network, on the disk, or when the download does not
    /// match the model expected; nothing is kept then.
    pub fn download(&self) -> Result<(), SpeechError> {
        if self.is_ready() {
            return Ok(());
        }
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let partial = self.path.with_extension("part");
        let mut response = ureq::get(MODEL_URL).call()?;
        let mut reader = response.body_mut().as_reader();
        let mut file = BufWriter::new(File::create(&partial)?);
        let mut hasher = Sha256::new();
        let mut buffer = vec![0; 64 * 1024];
        loop {
            let read = reader.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
            file.write_all(&buffer[..read])?;
        }
        file.flush()?;
        drop(file);
        if format!("{:x}", hasher.finalize()) != MODEL_SHA256 {
            std::fs::remove_file(&partial)?;
            return Err(SpeechError::Checksum);
        }
        // Renamed only once whole, so a half download is never taken for
        // the model.
        std::fs::rename(&partial, &self.path)?;
        Ok(())
    }

    /// What is said in `samples`, mono at [`SAMPLE_RATE`], in `language`
    /// (an ISO 639-1 code such as `pt`), or in whatever language it is
    /// said in when `None`: telling it is unreliable on a short note.
    ///
    /// # Errors
    ///
    /// Fails when the model is missing or broken.
    pub fn transcribe(
        &self,
        samples: &[f32],
        language: Option<&str>,
    ) -> Result<String, SpeechError> {
        self.load()?.transcribe(samples, language)
    }

    /// What is said in `samples`, heard by this executable started
    /// again as a helper child, so a native abort inside whisper ends
    /// only the child and comes back as an error to show, never as
    /// the window vanishing. Voice notes are heard this way; live
    /// captions, which hear stretch after stretch, keep one such
    /// helper alive through [`load_isolated`](Self::load_isolated).
    /// Blocks: call it off the UI thread.
    ///
    /// # Errors
    ///
    /// Fails when the helper cannot start, fails, crashes, or hangs
    /// past its allowance and is stopped.
    pub fn transcribe_isolated(
        &self,
        samples: &[f32],
        language: Option<&str>,
    ) -> Result<String, SpeechError> {
        helper::transcribe_isolated(&self.path, samples, language)
    }

    /// The model loaded in a helper child kept alive for stretch
    /// after stretch, as live captions hear, so a native abort inside
    /// whisper ends only the child and captions turn off with the
    /// reason shown, never the window vanishing. Blocks: call it off
    /// the UI thread.
    ///
    /// # Errors
    ///
    /// Fails when the helper cannot start, cannot load the model,
    /// crashes inside whisper while loading, or takes too long.
    pub fn load_isolated(&self) -> Result<IsolatedListener, SpeechError> {
        helper::IsolatedListener::start(&self.path)
    }

    /// The model read into memory, to write down one stretch of speech
    /// after another without reading it from disk each time, as live
    /// dictation does.
    ///
    /// # Errors
    ///
    /// Fails when the model is missing or broken.
    pub fn load(&self) -> Result<Listener, SpeechError> {
        static QUIET: Once = Once::new();
        // whisper.cpp logs to the terminal; its lines go to tracing instead.
        QUIET.call_once(whisper_rs::install_logging_hooks);
        let path = self.path.to_str().ok_or(SpeechError::Path)?.to_owned();
        // whisper.cpp is native code: a broken model or an
        // unsupported processor can panic through the binding
        // instead of returning an error, and an uncaught panic
        // on a background task ends the whole app with no
        // dialog. Caught here, it is an ordinary failure the
        // caller can show. (A native abort still cannot be
        // caught; the caller's synced log breadcrumb before
        // this call is the evidence then.)
        std::panic::catch_unwind(move || {
            let context =
                WhisperContext::new_with_params(&path, WhisperContextParameters::default())?;
            let state = context.create_state()?;
            Ok(Listener { state })
        })
        .map_err(|payload| SpeechError::Panicked(panic_words(&*payload)))?
    }
}

/// The speech model in memory: see [`SpeechModel::load`].
pub struct Listener {
    state: WhisperState,
}

impl std::fmt::Debug for Listener {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Listener").finish_non_exhaustive()
    }
}

impl Listener {
    /// What is said in `samples`, written down carefully, as
    /// [`SpeechModel::transcribe`] tells.
    ///
    /// # Errors
    ///
    /// Fails when the model fails.
    pub fn transcribe(
        &mut self,
        samples: &[f32],
        language: Option<&str>,
    ) -> Result<String, SpeechError> {
        // A few guesses kept at each word: slower, and right more
        // often. On a processor without AVX2/FMA, where the SSE4.2
        // baseline kernels run, greedy hearing instead: a little
        // less right, and finished well inside the allowance.
        let careful = careful_decoding();
        let mut params = if careful {
            FullParams::new(SamplingStrategy::BeamSearch {
                beam_size: 5,
                patience: -1.0,
            })
        } else {
            FullParams::new(SamplingStrategy::Greedy { best_of: 1 })
        };
        if !careful {
            params.set_temperature_inc(0.0);
        }
        self.run(params, samples, language)
    }

    /// What is said in `samples`, sketched in a fraction of the time
    /// [`transcribe`](Self::transcribe) takes and less reliably: for words
    /// shown while they are said, written down carefully once said.
    ///
    /// # Errors
    ///
    /// Fails when the model fails.
    pub fn sketch(
        &mut self,
        samples: &[f32],
        language: Option<&str>,
    ) -> Result<String, SpeechError> {
        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        // No second tries at random when unsure: they take seconds, and
        // the careful pass corrects the sketch anyway.
        params.set_temperature_inc(0.0);
        // The model hears 30 seconds whatever it is given; told how long
        // the sound is, it does a few seconds' worth of work instead.
        let frames = samples.len() * AUDIO_FRAMES_PER_SECOND / SAMPLE_RATE as usize;
        params.set_audio_ctx(
            i32::try_from(frames + AUDIO_FRAMES_SPARE)
                .unwrap_or(i32::MAX)
                .min(FULL_AUDIO_FRAMES),
        );
        self.run(params, samples, language)
    }

    fn run<'a>(
        &mut self,
        mut params: FullParams<'a, '_>,
        samples: &[f32],
        language: Option<&'a str>,
    ) -> Result<String, SpeechError> {
        params.set_language(Some(language.unwrap_or("auto")));
        params.set_n_threads(threads());
        // Left to itself, the model reads on from what it wrote last time,
        // so one stretch's mistakes, or a sketch's, steer the next.
        params.set_no_context(true);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        params.set_print_special(false);
        if samples.is_empty()
            || samples
                .iter()
                .all(|sample| !sample.is_finite() || *sample == 0.0)
        {
            return Err(SpeechError::Silence);
        }
        let clean: Vec<f32> = samples
            .iter()
            .map(|sample| if sample.is_finite() { *sample } else { 0.0 })
            .collect();
        let state = &mut self.state;
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| state.full(params, &clean)))
            .map_err(|payload| SpeechError::Panicked(panic_words(&*payload)))??;
        let mut text = String::new();
        for segment in self.state.as_iter() {
            text.push_str(&segment.to_str_lossy()?);
        }
        Ok(text.trim().to_owned())
    }
}

/// The model's encoder frames to a second of sound.
const AUDIO_FRAMES_PER_SECOND: usize = 50;
/// The frames in its 30-second window.
const FULL_AUDIO_FRAMES: i32 = 1500;
/// Frames past the sound's end, so its last word is heard whole.
const AUDIO_FRAMES_SPARE: usize = 64;

/// How many threads the model runs on: at most four, and always
/// leaving the machine headroom, because eight busy threads once
/// starved the window for seven seconds while a note was heard.
fn threads() -> i32 {
    let cores = std::thread::available_parallelism().map_or(6, std::num::NonZero::get);
    i32::try_from(cores.saturating_sub(2).clamp(1, 4)).unwrap_or(1)
}
