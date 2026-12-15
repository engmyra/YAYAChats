//! Voice-note transcription in a child process: the same executable,
//! started again with [`HELPER_ARG`], hears the note and answers on its
//! standard output. whisper.cpp is native code and can abort outright
//! (no panic to catch, the window simply gone, as it did after a
//! seven-second hang); in a child that abort is only an exit status the
//! parent turns into an error shown under the note, and the parent
//! waits off the UI thread, so the window never hangs on it either.
//!
//! The wire is plain: the model path and language (`auto` for none) as
//! arguments, the samples as little-endian `f32` on standard input, and
//! `OK` then the words, or `ERR` then the reason, on standard output.
//!
//! Live captions hear stretch after stretch, so they keep one helper
//! alive instead of starting one a phrase: started with `captions` and
//! the model path, it loads the model once, answers `READY`, then each
//! `SKETCH <language|auto> <samples>` line and the samples after it
//! with one `OK <words>` or `ERR <reason>` line, until its input ends.
//! Captions once loaded whisper in the app itself, and the same native
//! abort that the voice-note helper exists for took the whole window
//! with it when CC was pressed; in the helper it ends only captions,
//! which say so and turn off.

use std::ffi::OsString;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::{SAMPLE_RATE, SpeechError, SpeechModel};

/// The argument that turns this executable into the transcribe helper.
/// It is answered before anything else starts: no window, no claiming
/// the data folder, no asking the running copy to show itself.
pub const HELPER_ARG: &str = "transcribe-helper";

/// How long the helper may take past a generous allowance for the
/// note's own length before it is stopped and the failure shown. A
/// native abort ends it at once; this is only for a true hang.
fn deadline(samples: usize) -> Duration {
    let seconds = samples / SAMPLE_RATE as usize;
    Duration::from_secs((45 + seconds.saturating_mul(8)).min(600) as u64)
}

/// The samples as they cross to the helper.
fn samples_to_bytes(samples: &[f32]) -> Vec<u8> {
    samples
        .iter()
        .flat_map(|sample| sample.to_le_bytes())
        .collect()
}

/// The samples the helper was sent; a trailing part-sample is dropped.
fn samples_from_bytes(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(4)
        .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect()
}

/// What the helper answered, or how it ended without answering.
fn parse_answer(status: &str, stdout: &[u8]) -> Result<String, SpeechError> {
    let words = String::from_utf8_lossy(stdout);
    if let Some(text) = words.strip_prefix("OK\n") {
        return Ok(text.trim().to_owned());
    }
    if let Some(reason) = words.strip_prefix("ERR\n") {
        return Err(SpeechError::Helper(reason.trim().to_owned()));
    }
    // No answer at all: whisper aborted inside the helper, which is
    // exactly what the helper exists for. The app stayed open; say so.
    Err(crashed(status))
}

/// Transcribes in the helper child; see the module words. Blocks until
/// the helper answers, ends, or outstays [`deadline`]: call it off the
/// UI thread, as everything here.
///
/// # Errors
///
/// Fails when the helper cannot start, answers with a failure, crashes
/// inside whisper, or hangs past its allowance.
pub(crate) fn transcribe_isolated(
    model: &Path,
    samples: &[f32],
    language: Option<&str>,
) -> Result<String, SpeechError> {
    let mut child = spawn_helper(&[model.as_os_str(), language.unwrap_or("auto").as_ref()])?;
    // The samples go in on their own thread and the answer is read on
    // another, so a long note or a long transcript cannot fill a pipe
    // and stall the helper while this side waits for it to end.
    let bytes = samples_to_bytes(samples);
    let mut stdin = child.stdin.take();
    let writer = std::thread::spawn(move || {
        if let Some(stdin) = stdin.as_mut() {
            let _ = stdin.write_all(&bytes);
        }
    });
    let mut stdout = child.stdout.take();
    let (answer_tx, answer_rx) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut heard = Vec::new();
        if let Some(stdout) = stdout.as_mut() {
            let _ = stdout.read_to_end(&mut heard);
        }
        let _ = answer_tx.send(heard);
    });
    let until = Instant::now() + deadline(samples.len());
    let status = wait_or_stop(&mut child, until)?;
    let _ = writer.join();
    let heard = answer_rx.recv().unwrap_or_default();
    let _ = reader.join();
    parse_answer(&status.to_string(), &heard)
}

/// This executable again as the helper, with `args` after
/// [`HELPER_ARG`], its standard input and output piped.
fn spawn_helper(args: &[&std::ffi::OsStr]) -> Result<Child, SpeechError> {
    let exe = std::env::current_exe()
        .map_err(|error| SpeechError::Helper(format!("could not find YAYAChats: {error}")))?;
    let mut command = Command::new(exe);
    command
        .arg(HELPER_ARG)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        // whisper's own logging goes nowhere in the helper; the answer
        // on standard output, or the exit status, is the whole report.
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        // No console window flashing up beside the chat.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
        .spawn()
        .map_err(|error| SpeechError::Helper(format!("could not start it: {error}")))
}

/// Waits for the helper, stopping it once `until` passes.
fn wait_or_stop(
    child: &mut Child,
    until: Instant,
) -> Result<std::process::ExitStatus, SpeechError> {
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) if Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(SpeechError::HelperTimeout);
            }
            Err(error) => {
                return Err(SpeechError::Helper(format!(
                    "could not wait for it: {error}"
                )));
            }
        }
    }
}

/// The helper itself: `args` are the model path and the language, the
/// samples arrive on standard input, the answer leaves on standard
/// output, and the return is the process exit code.
pub fn run_helper(args: &[OsString]) -> i32 {
    if let [mode, model] = args
        && mode.to_str() == Some("captions")
    {
        return run_caption_helper(Path::new(model));
    }
    let answer = hear(args);
    let mut out = std::io::stdout().lock();
    match &answer {
        Ok(text) => {
            let _ = writeln!(out, "OK");
            let _ = writeln!(out, "{text}");
        }
        Err(reason) => {
            let _ = writeln!(out, "ERR");
            let _ = writeln!(out, "{reason}");
        }
    }
    let _ = out.flush();
    i32::from(answer.is_err()) * 2
}

/// What the helper was asked, heard.
fn hear(args: &[OsString]) -> Result<String, String> {
    let (model, language) = match args {
        [model, language] => (PathBuf::from(model), language.to_string_lossy()),
        _ => return Err("the speech helper was asked wrongly".to_owned()),
    };
    let mut bytes = Vec::new();
    std::io::stdin()
        .lock()
        .read_to_end(&mut bytes)
        .map_err(|error| format!("could not read the sound: {error}"))?;
    let samples = samples_from_bytes(&bytes);
    let language = (language != "auto").then_some(language.as_ref());
    SpeechModel { path: model }
        .transcribe(&samples, language)
        .map_err(|error| error.to_string())
}

/// How long the captions helper may take to load the model and say it
/// is ready, and to sketch one stretch: generous for a slow processor
/// on the baseline kernels, bounded so a hung helper turns captions
/// off instead of leaving them silently dead. A native abort ends it
/// at once; these are only for a true hang.
const CAPTIONS_READY_WITHIN: Duration = Duration::from_secs(60);
const CAPTIONS_SKETCH_WITHIN: Duration = Duration::from_secs(30);

/// The speech model loaded in a helper child kept alive for stretch
/// after stretch, as live captions hear: see the module words. A
/// native abort inside whisper ends only the child and comes back
/// from [`sketch`](Self::sketch) as an error; the caller turns
/// captions off and says why, and the app stays open. Dropping it
/// stops the child. Blocks: call it off the UI thread.
pub struct IsolatedListener {
    child: Child,
    ask: Option<std::process::ChildStdin>,
    answers: mpsc::Receiver<String>,
    /// How the helper ended, once it has: every later sketch fails
    /// with it at once instead of asking a dead child.
    ended: Option<String>,
}

impl std::fmt::Debug for IsolatedListener {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IsolatedListener")
            .field("ended", &self.ended)
            .finish_non_exhaustive()
    }
}

impl IsolatedListener {
    /// Starts the helper on `model` and waits until it has the model
    /// loaded.
    ///
    /// # Errors
    ///
    /// Fails when the helper cannot start, cannot load the model,
    /// crashes inside whisper while loading, or takes too long.
    pub(crate) fn start(model: &Path) -> Result<Self, SpeechError> {
        // The breadcrumb before whisper runs anywhere: if the helper
        // dies, the log names the processor and the model it was
        // handed, as for a voice note.
        tracing::info!(
            cpu = %crate::cpu_summary(),
            model = %SpeechModel { path: model.to_owned() }.describe(),
            "live captions starting in the speech helper"
        );
        let mut child = spawn_helper(&["captions".as_ref(), model.as_os_str()])?;
        let ask = child.stdin.take();
        let mut stdout = child.stdout.take();
        let (answer_tx, answers) = mpsc::channel();
        std::thread::spawn(move || {
            let Some(stdout) = stdout.as_mut() else {
                return;
            };
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if answer_tx.send(line).is_err() {
                    break;
                }
            }
        });
        let mut listener = Self {
            child,
            ask,
            answers,
            ended: None,
        };
        match listener.answer(CAPTIONS_READY_WITHIN) {
            Ok(line) if line == "READY" => Ok(listener),
            Ok(line) => Err(listener.fail(&line)),
            Err(error) => Err(error),
        }
    }

    /// What is said in `samples`, sketched as [`crate::Listener::sketch`]
    /// tells, by the helper child.
    ///
    /// # Errors
    ///
    /// Fails with [`SpeechError::Silence`] when there is nothing to
    /// hear, which captions may skip and go on from; any other failure
    /// means the helper is gone or unusable and captions must stop.
    pub fn sketch(
        &mut self,
        samples: &[f32],
        language: Option<&str>,
    ) -> Result<String, SpeechError> {
        if let Some(ended) = &self.ended {
            return Err(SpeechError::HelperCrashed(ended.clone()));
        }
        let asked = (|| {
            let ask = self
                .ask
                .as_mut()
                .ok_or_else(|| SpeechError::Helper("the speech helper is closed".to_owned()))?;
            writeln!(
                ask,
                "SKETCH {} {}",
                language.unwrap_or("auto"),
                samples.len()
            )
            .and_then(|()| ask.write_all(&samples_to_bytes(samples)))
            .and_then(|()| ask.flush())
            .map_err(|error| SpeechError::Helper(format!("could not ask it: {error}")))
        })();
        if let Err(error) = asked {
            return Err(self.stop(error));
        }
        match self.answer(CAPTIONS_SKETCH_WITHIN) {
            Ok(line) => {
                if let Some(words) = line.strip_prefix("OK ") {
                    Ok(words.to_owned())
                } else if line == "OK" {
                    Ok(String::new())
                } else if line == "ERR silence" {
                    Err(SpeechError::Silence)
                } else {
                    Err(self.fail(&line))
                }
            }
            Err(error) => Err(error),
        }
    }

    /// The helper's next answer line, or how it ended without one.
    fn answer(&mut self, within: Duration) -> Result<String, SpeechError> {
        match self.answers.recv_timeout(within) {
            Ok(line) => Ok(line),
            Err(mpsc::RecvTimeoutError::Timeout) => Err(self.stop(SpeechError::HelperTimeout)),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                // No answer at all: whisper aborted inside the helper,
                // which is exactly what the helper exists for.
                let status = self.reap();
                Err(self.stop(crashed(&status)))
            }
        }
    }

    /// An `ERR` answer as the failure it reports; the helper is done.
    fn fail(&mut self, line: &str) -> SpeechError {
        let reason = line.strip_prefix("ERR ").unwrap_or(line).to_owned();
        self.stop(SpeechError::Helper(reason))
    }

    /// Remembers `error` as how the helper ended, stops the child,
    /// and gives the error back.
    fn stop(&mut self, error: SpeechError) -> SpeechError {
        self.ended = Some(error.to_string());
        self.ask = None;
        let _ = self.child.kill();
        let _ = self.child.wait();
        error
    }

    /// How the child ended, waiting briefly for it to be reaped.
    fn reap(&mut self) -> String {
        for _ in 0..40 {
            match self.child.try_wait() {
                Ok(Some(status)) => return status.to_string(),
                Ok(None) => std::thread::sleep(Duration::from_millis(25)),
                Err(error) => return format!("could not wait for it: {error}"),
            }
        }
        let _ = self.child.kill();
        match self.child.wait() {
            Ok(status) => status.to_string(),
            Err(error) => format!("could not wait for it: {error}"),
        }
    }
}

impl Drop for IsolatedListener {
    fn drop(&mut self) {
        // Closing its input lets a healthy helper end itself; one hung
        // inside whisper is stopped, never left behind the call.
        self.ask = None;
        for _ in 0..20 {
            match self.child.try_wait() {
                Ok(Some(_)) | Err(_) => return,
                Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// How a helper that answered nothing ended, naming Windows' illegal
/// instruction (0xc000001d) as what it is: the native code asked the
/// processor for something it does not have.
fn crashed(status: &str) -> SpeechError {
    if status.contains("3221225501") || status.to_ascii_lowercase().contains("c000001d") {
        SpeechError::HelperCrashed(format!(
            "{status}, illegal instruction: the speech code does not fit this processor"
        ))
    } else {
        SpeechError::HelperCrashed(status.to_owned())
    }
}

/// The captions helper itself: loads `model`, answers `READY`, then
/// sketches stretch after stretch until its input ends. The return is
/// the process exit code.
fn run_caption_helper(model: &Path) -> i32 {
    let mut out = std::io::stdout().lock();
    let mut listener = match (SpeechModel {
        path: model.to_owned(),
    })
    .load()
    {
        Ok(listener) => listener,
        Err(error) => {
            let _ = writeln!(out, "ERR {error}");
            let _ = out.flush();
            return 2;
        }
    };
    if writeln!(out, "READY").and_then(|()| out.flush()).is_err() {
        return 2;
    }
    let mut input = BufReader::new(std::io::stdin().lock());
    loop {
        let mut header = String::new();
        match input.read_line(&mut header) {
            Ok(0) | Err(_) => return 0,
            Ok(_) => {}
        }
        let mut parts = header.split_whitespace();
        let (Some("SKETCH"), Some(language), Some(count)) =
            (parts.next(), parts.next(), parts.next())
        else {
            return 2;
        };
        let Ok(count) = count.parse::<usize>() else {
            return 2;
        };
        let mut bytes = vec![0_u8; count.saturating_mul(4)];
        if input.read_exact(&mut bytes).is_err() {
            return 2;
        }
        let samples = samples_from_bytes(&bytes);
        let language = (language != "auto").then_some(language);
        let answer = match listener.sketch(&samples, language) {
            // One line, whatever the model wrote: the parent reads a
            // line an answer.
            Ok(words) => format!("OK {}", words.replace(['\n', '\r'], " ").trim()),
            Err(SpeechError::Silence) => "ERR silence".to_owned(),
            Err(error) => format!("ERR {error}"),
        };
        if writeln!(out, "{answer}")
            .and_then(|()| out.flush())
            .is_err()
        {
            return 2;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{crashed, deadline, parse_answer, samples_from_bytes, samples_to_bytes};
    use crate::SpeechError;
    use std::time::Duration;

    #[test]
    fn samples_cross_whole() {
        let samples = [0.0, 0.5, -0.25, 1.0];
        assert_eq!(samples_from_bytes(&samples_to_bytes(&samples)), samples);
        // A trailing part-sample is dropped, not misread.
        assert_eq!(samples_from_bytes(&[0, 0, 0]), Vec::<f32>::new());
    }

    #[test]
    fn answers_and_crashes_are_told_apart() {
        assert_eq!(
            parse_answer("exit status: 0", b"OK\nhello there\n").unwrap_or_default(),
            "hello there"
        );
        assert!(matches!(
            parse_answer("exit status: 2", b"ERR\nno sound\n"),
            Err(SpeechError::Helper(_))
        ));
        // The abort this exists for: no answer, only an ending.
        assert!(matches!(
            parse_answer("signal: 6 (SIGABRT)", b""),
            Err(SpeechError::HelperCrashed(_))
        ));
        // Windows' illegal instruction is named as what it is.
        assert!(matches!(
            parse_answer("exit code: 3221225501", b""),
            Err(SpeechError::HelperCrashed(words)) if words.contains("illegal instruction")
        ));
    }

    #[test]
    fn a_captions_helper_crash_is_named() {
        // The CC crash: no answer line, only the child's ending.
        assert!(matches!(
            crashed("exit code: 3221225501"),
            SpeechError::HelperCrashed(words) if words.contains("illegal instruction")
        ));
        assert!(matches!(
            crashed("signal: 6 (SIGABRT)"),
            SpeechError::HelperCrashed(words) if words.contains("SIGABRT")
        ));
    }

    #[test]
    fn a_short_note_gets_a_bounded_allowance() {
        assert_eq!(deadline(16_000 * 4), Duration::from_secs(77));
        assert_eq!(deadline(usize::MAX / 2), Duration::from_secs(600));
    }
}
