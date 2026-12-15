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

use std::ffi::OsString;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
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
    // 0xc000001d is Windows' illegal instruction: the native code
    // asked the processor for something it does not have.
    if status.contains("3221225501") || status.to_ascii_lowercase().contains("c000001d") {
        return Err(SpeechError::HelperCrashed(format!(
            "{status}, illegal instruction: the speech code does not fit this processor"
        )));
    }
    Err(SpeechError::HelperCrashed(status.to_owned()))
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
    let exe = std::env::current_exe()
        .map_err(|error| SpeechError::Helper(format!("could not find YAYAChats: {error}")))?;
    let mut command = Command::new(exe);
    command
        .arg(HELPER_ARG)
        .arg(model)
        .arg(language.unwrap_or("auto"))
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
    let mut child = command
        .spawn()
        .map_err(|error| SpeechError::Helper(format!("could not start it: {error}")))?;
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

#[cfg(test)]
mod tests {
    use super::{deadline, parse_answer, samples_from_bytes, samples_to_bytes};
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
    fn a_short_note_gets_a_bounded_allowance() {
        assert_eq!(deadline(16_000 * 4), Duration::from_secs(77));
        assert_eq!(deadline(usize::MAX / 2), Duration::from_secs(600));
    }
}
