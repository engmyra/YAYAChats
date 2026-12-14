//! Dictating into the composer, live: the waveform button starts
//! listening, the words appear at the caret as they are said, written
//! down by the speech model on this computer, and a second click stops.
//! What was written is read over before sending.

mod stretch;

use std::time::Duration;

use gpui::prelude::*;
use gpui::{App, Context, Div, Focusable as _, Task, Window, div, px, rgb};
use natizap_playback::{Heard, Recorder};
use natizap_speech::{MODEL_MEGABYTES, SAMPLE_RATE};
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{AlertDialog, Button, ButtonSize, ButtonVariant, Icon, Tr as _, fill};

use super::ConversationView;

/// How often what is being said is written down again.
const STEP: Duration = Duration::from_millis(300);
/// How much more must be heard before it is written down again.
const GROWTH: usize = SAMPLE_RATE as usize / 4;

/// Dictation into the composer, while under way.
#[derive(Debug, Default)]
pub(super) struct Dictation {
    now: Option<Dictating>,
    /// Asking before the speech model's first download.
    pub(super) asking: bool,
}

#[derive(Debug)]
struct Dictating {
    mic: Mic,
    /// The speech model is downloading first; the microphone listens
    /// meanwhile.
    fetching: bool,
    /// What the stretch being said put in the composer, written again as
    /// the stretch grows.
    placed: Option<Placed>,
    _writing: Task<()>,
}

#[derive(Debug)]
enum Mic {
    Listening(Recorder),
    /// Stopped: what it heard, for the last words to be written down.
    Stopped(Heard),
}

/// Words dictation put in the composer.
#[derive(Debug)]
struct Placed {
    /// Where, as a byte offset into the composer's text.
    start: usize,
    text: String,
}

impl Dictation {
    /// What the microphone heard so far, and whether it has stopped.
    fn heard(&self) -> Option<(Heard, bool)> {
        Some(match &self.now.as_ref()?.mic {
            Mic::Listening(recorder) => (recorder.heard(), false),
            Mic::Stopped(heard) => (heard.clone(), true),
        })
    }
}

impl ConversationView {
    /// The button that starts dictating, and stops when clicked again.
    pub(super) fn dictate_button(&self, cx: &mut Context<Self>) -> Button {
        let (listening, tip) = match self.dictation.now.as_ref().map(|now| &now.mic) {
            None => (false, "Dictate"),
            Some(Mic::Listening(_)) => (true, "Stop dictating"),
            Some(Mic::Stopped(_)) => (false, "Writing down the last words…"),
        };
        Button::new("dictate")
            .icon(Icon::Waveform)
            .variant(ButtonVariant::Ghost)
            .size(ButtonSize::Large)
            .round()
            .selected(listening)
            .tooltip(cx.tr(tip))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_dictation(window, cx)))
    }

    fn toggle_dictation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.dictation.now.take() {
            None if self.log.read(cx).speech_ready() => self.listen(window, cx),
            None => self.dictation.asking = true,
            Some(mut now) => {
                now.mic = match now.mic {
                    Mic::Listening(recorder) => Mic::Stopped(recorder.stop()),
                    stopped @ Mic::Stopped(_) => stopped,
                };
                self.dictation.now = Some(now);
            }
        }
        cx.notify();
    }

    fn listen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let recorder = match Recorder::start() {
            Ok(recorder) => recorder,
            Err(error) => {
                self.mic_failed(&error, cx);
                return;
            }
        };
        let (speech, language) = self.log.read(cx).dictation_speech();
        // Telling the language from a second or two of speech goes wrong,
        // and costs as much again: dictation takes the interface's.
        let language = language.or_else(|| cx.language().code().split('-').next());
        let fetching = !speech.is_ready();
        let writing = cx.spawn_in(window, async move |this, cx| {
            let loading = cx.background_spawn(async move {
                speech.download()?;
                speech.load()
            });
            let mut listener = match loading.await {
                Ok(listener) => listener,
                Err(error) => {
                    tracing::warn!(%error, "no speech model to dictate with");
                    let _ = this.update(cx, |this, cx| this.end_dictation(None, cx));
                    return;
                }
            };
            let ready = this.update(cx, |this, cx| {
                if let Some(now) = &mut this.dictation.now {
                    now.fetching = false;
                }
                cx.notify();
            });
            if ready.is_err() {
                return;
            }
            // Where the stretch being said starts, and how much had been
            // heard when it was last written down.
            let (mut start, mut written) = (0, 0);
            loop {
                cx.background_executor().timer(STEP).await;
                let Ok(Some((heard, stopped))) = this.update(cx, |this, _| this.dictation.heard())
                else {
                    return;
                };
                let hearing = cx.background_spawn(async move {
                    let samples = heard.samples_at(SAMPLE_RATE);
                    (samples, listener)
                });
                let samples;
                (samples, listener) = hearing.await;
                if !stopped && samples.len() < written + GROWTH {
                    continue;
                }
                written = samples.len();
                let stretch = samples.get(start..).unwrap_or_default().to_vec();
                let end = if stopped {
                    None
                } else {
                    stretch::end(&stretch)
                };
                // Sketched while it is said, written down carefully once it
                // ends or the microphone stops.
                let careful = stopped || end.is_some();
                let writing = cx.background_spawn(async move {
                    let said = &stretch[..end.unwrap_or(stretch.len())];
                    let text = if !stretch::has_speech(said) {
                        Ok(String::new())
                    } else if careful {
                        listener.transcribe(said, language)
                    } else {
                        listener.sketch(said, language)
                    };
                    let text = text.unwrap_or_else(|error| {
                        tracing::warn!(%error, "dictation not written down");
                        String::new()
                    });
                    (text, listener)
                });
                let text;
                (text, listener) = writing.await;
                let placed = this.update_in(cx, |this, window, cx| {
                    this.place_dictated(stretch::words(&text), window, cx);
                    if stopped {
                        this.end_dictation(Some(window), cx);
                    } else if end.is_some()
                        && let Some(now) = &mut this.dictation.now
                    {
                        now.placed = None;
                    }
                });
                if stopped || placed.is_err() {
                    return;
                }
                start += end.unwrap_or_default();
            }
        });
        self.dictation.now = Some(Dictating {
            mic: Mic::Listening(recorder),
            fetching,
            placed: None,
            _writing: writing,
        });
        cx.notify();
    }

    /// Puts `text` in the composer in place of what the stretch put there
    /// before, or at the caret when that was changed meanwhile, a space
    /// apart from a word before it.
    fn place_dictated(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(placed) = self.dictation.now.as_mut().map(|now| now.placed.take()) else {
            return;
        };
        let placed = self.composer.update(cx, |composer, cx| {
            let kept = placed.filter(|placed| {
                composer
                    .text()
                    .get(placed.start..placed.start + placed.text.len())
                    == Some(placed.text.as_str())
            });
            let (start, end) = kept.map_or_else(
                || (composer.cursor(), composer.cursor()),
                |placed| (placed.start, placed.start + placed.text.len()),
            );
            let before = composer.text()[..start].chars().next_back();
            let text = if !text.is_empty() && before.is_some_and(|c| !c.is_whitespace()) {
                format!(" {text}")
            } else {
                text.to_owned()
            };
            if start != end || !text.is_empty() {
                composer.replace(start..end, &text, window, cx);
            }
            Placed { start, text }
        });
        if let Some(now) = &mut self.dictation.now {
            now.placed = Some(placed);
        }
    }

    /// Dictation is over: the composer takes the keyboard back, to read
    /// over and send what was said.
    fn end_dictation(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.dictation.now = None;
        if let Some(window) = window {
            window.focus(&self.composer.focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// What dictation is doing, above the composer, while it does it.
    pub(super) fn dictation_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        let theme = *cx.theme();
        let now = self.dictation.now.as_ref()?;
        let (dot, text) = match (&now.mic, now.fetching) {
            (Mic::Listening(_), true) => (
                Some(theme.alert),
                cx.tr("Downloading the speech model… keep talking, nothing is lost"),
            ),
            (Mic::Listening(_), false) => (
                Some(theme.alert),
                cx.tr("Listening… click the waveform again to stop"),
            ),
            (Mic::Stopped(_), true) => (None, cx.tr("Downloading the speech model…")),
            (Mic::Stopped(_), false) => (None, cx.tr("Writing down the last words…")),
        };
        Some(
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_size(px(13.0))
                .text_color(rgb(theme.muted))
                .children(dot.map(|dot| div().size(px(8.0)).rounded_full().bg(rgb(dot))))
                .child(text),
        )
    }

    /// The question asked before the speech model's first download.
    pub(super) fn dictate_dialog(&self, cx: &mut Context<Self>) -> Option<AlertDialog> {
        if !self.dictation.asking {
            return None;
        }
        let view = cx.weak_entity();
        let close = {
            let view = view.clone();
            move |_: &mut Window, cx: &mut App| {
                let _ = view.update(cx, |view, cx| {
                    view.dictation.asking = false;
                    cx.notify();
                });
            }
        };
        Some(
            AlertDialog::new(cx.tr("Dictate on this computer?"), close.clone())
                .description(fill(
                    cx.tr(
                        "YAYAChats downloads a {size} MB speech model once. What you say is then \
                         written down here: your voice never leaves your computer.",
                    ),
                    &[("size", &MODEL_MEGABYTES.to_string())],
                ))
                .action(cx.tr("Cancel"), ButtonVariant::Ghost, close)
                .action(
                    cx.tr("Dictate"),
                    ButtonVariant::Primary,
                    move |window, cx| {
                        let _ = view.update(cx, |view, cx| {
                            view.dictation.asking = false;
                            view.listen(window, cx);
                        });
                    },
                ),
        )
    }
}
