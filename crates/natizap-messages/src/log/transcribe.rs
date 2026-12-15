//! Voice notes turned into text on this computer: the speech model is
//! downloaded once, when the user agrees, and each note is transcribed
//! once and kept.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use gpui::{AppContext as _, Context, Task};
use natizap_speech::{SAMPLE_RATE, SpeechModel};

use super::backlog::read;
use super::{Aside, Input, MessageLog};
use crate::store::MessageStore;

/// Where a voice note's transcript stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Transcript {
    /// The speech model is downloading, for this note.
    Fetching,
    /// The model is listening.
    Working,
    Done(String),
    /// The model could not make it out, or could not run; the
    /// reason, shown under the note instead of the app simply
    /// vanishing or failing silently.
    Failed(String),
}

impl MessageLog {
    /// Reads the transcripts kept from before.
    pub(super) fn load_transcripts(path: PathBuf, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            let kept = cx
                .background_spawn(async move { read(&path, MessageStore::transcripts) })
                .await;
            let _ = this.update(cx, |log, cx| {
                let mut transcripts = (*log.transcripts).clone();
                for (id, text) in kept {
                    transcripts.insert(id, Transcript::Done(text));
                }
                log.transcripts = Arc::new(transcripts);
                cx.notify();
            });
        })
    }

    /// Every voice note's transcript, by message id.
    pub(crate) fn transcripts(&self) -> &Arc<HashMap<String, Transcript>> {
        &self.transcripts
    }

    /// Whether the speech model is downloaded, so transcribing needs no
    /// asking first.
    pub(crate) fn speech_ready(&self) -> bool {
        self.speech.is_ready()
    }

    /// Transcribes voice note `message_id`, its sound in `file`,
    /// downloading the speech model first if need be.
    pub(crate) fn transcribe(&mut self, message_id: String, file: PathBuf, cx: &mut Context<Self>) {
        let ready = self.speech.is_ready();
        self.set_transcript(
            &message_id,
            if ready {
                Transcript::Working
            } else {
                Transcript::Fetching
            },
            cx,
        );
        let speech = self.speech.clone();
        let language = self.speech_language().code();
        let heard = cx.background_spawn(async move {
            // Synced breadcrumbs before each native stage: if
            // whisper or FFmpeg aborts the whole process (no
            // panic, no dialog, the window just goes), the
            // log's last line names the stage it died in.
            // Sizes and counts only, never the note's words.
            let crumb = |stage: &str| {
                natizap_ui::log_note_synced(&format!("transcribe: {stage}"));
            };
            let work = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                crumb("downloading the speech model if needed");
                speech.download().map_err(|error| error.to_string())?;
                crumb("decoding the voice note");
                let samples = natizap_playback::sound_samples(&file, SAMPLE_RATE)
                    .map_err(|error| error.to_string())?;
                crumb(&format!(
                    "listening in a helper process: {} samples, language {}, cpu {}, model {}",
                    samples.len(),
                    language.unwrap_or("auto"),
                    natizap_speech::cpu_summary(),
                    speech.describe()
                ));
                // In a child, so whisper aborting natively (it hung
                // the window seven seconds, then the app was simply
                // gone) ends only the child and is shown as the
                // failure below; this wait is off the UI thread.
                let text = speech
                    .transcribe_isolated(&samples, language)
                    .map_err(|error| error.to_string())?;
                crumb("done");
                Ok(text)
            }));
            match work {
                Ok(heard) => heard,
                Err(payload) => {
                    let words = payload
                        .downcast_ref::<&str>()
                        .map(|words| (*words).to_owned())
                        .or_else(|| payload.downcast_ref::<String>().cloned())
                        .unwrap_or_else(|| "no words".to_owned());
                    crumb(&format!("panic caught: {words}"));
                    Err(format!("it crashed inside: {words}"))
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let heard = heard.await;
            let _ = this.update(cx, |log, cx| match heard {
                Ok(text) => {
                    log.send_input(Input::Aside(Aside::Transcript(
                        message_id.clone(),
                        text.clone(),
                    )));
                    log.set_transcript(&message_id, Transcript::Done(text), cx);
                }
                Err(error) => {
                    tracing::warn!(%error, "voice note not transcribed");
                    natizap_ui::log_note_synced(&format!("transcribe: failed: {error}"));
                    log.set_transcript(&message_id, Transcript::Failed(error), cx);
                }
            });
        })
        .detach();
    }

    /// The speech model and the language it hears, for dictation to
    /// write speech down off the UI thread.
    pub(crate) fn dictation_speech(&self) -> (SpeechModel, Option<&'static str>) {
        (self.speech.clone(), self.speech_language().code())
    }

    fn set_transcript(&mut self, message_id: &str, transcript: Transcript, cx: &mut Context<Self>) {
        Arc::make_mut(&mut self.transcripts).insert(message_id.to_owned(), transcript);
        cx.notify();
    }
}
