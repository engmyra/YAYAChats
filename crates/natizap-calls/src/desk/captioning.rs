//! Live captions for the call under way: turned on and off, the models
//! downloaded only once the user agrees, and what the listening thread
//! tells kept for the views to draw.

use std::time::{Duration, Instant};

use gpui::{App, Context, Task};
use natizap_translate::Tongue;
use natizap_ui::Tr as _;
use natizap_ui::i18n::Language;

use super::{CallDesk, Phase};
use crate::captions::{CaptionLine, CaptionStrip, Ears, Heard, Listening};

/// The other end's frames waiting for the captions: about four seconds.
const BACKLOG: usize = 64;
/// How often the strip is drawn again while lines fade.
const FADE_STEP: Duration = Duration::from_millis(250);

/// What must be agreed to before captions go on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CaptionQuestion {
    /// Downloading the speech model.
    Speech,
    /// Downloading the translation models.
    Translation,
}

/// Where the speech model stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hearing {
    Fetching,
    Listening,
    Failed,
}

/// Where translating the captions stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Translating {
    Off,
    Fetching,
    On,
    Failed,
}

/// Captions on in a call.
pub(super) struct Captioning {
    listening: Listening,
    strip: CaptionStrip,
    hearing: Hearing,
    translating: Translating,
    _tasks: [Task<()>; 2],
}

/// The captions as the views draw them.
#[derive(Debug, Clone, Default)]
pub(crate) struct CaptionsShown {
    /// Captions are on.
    pub(crate) on: bool,
    /// They are translated, or about to be.
    pub(crate) translating: bool,
    pub(crate) lines: Vec<CaptionLine>,
    /// What to say while no line shows, in English.
    pub(crate) note: Option<&'static str>,
}

impl CallDesk {
    /// Turns live captions on or off for the call under way, asking first
    /// when the speech model has to be downloaded.
    pub fn toggle_captions(&mut self, cx: &mut Context<Self>) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        if call.captions.take().is_some() {
            if let Some(audio) = call.audio.as_ref() {
                audio.stop_overhearing();
            }
        } else if self.speech.is_ready() {
            self.start_captions(cx);
        } else {
            self.caption_question = Some(CaptionQuestion::Speech);
        }
        cx.notify();
    }

    /// Translates the captions into the interface's language, or stops,
    /// asking first when the models have to be downloaded.
    pub(crate) fn toggle_caption_translation(&mut self, cx: &mut Context<Self>) {
        let into = self.tongue(cx);
        let Some(captions) = self.call.as_mut().and_then(|call| call.captions.as_mut()) else {
            return;
        };
        if captions.translating == Translating::Off {
            if self.translation.is_ready(into) {
                captions.translating = Translating::Fetching;
                captions.listening.translate(Some(into));
            } else {
                self.caption_question = Some(CaptionQuestion::Translation);
            }
        } else {
            captions.translating = Translating::Off;
            captions.listening.translate(None);
        }
        cx.notify();
    }

    /// The download the user is asked to agree to, if any.
    pub(crate) fn caption_question(&self) -> Option<CaptionQuestion> {
        self.caption_question
    }

    /// The user agreed to the download asked about: captions, or their
    /// translation, go on.
    pub(crate) fn agree_to_captions(&mut self, cx: &mut Context<Self>) {
        match self.caption_question.take() {
            Some(CaptionQuestion::Speech) => self.start_captions(cx),
            Some(CaptionQuestion::Translation) => {
                let into = self.tongue(cx);
                if let Some(captions) = self.call.as_mut().and_then(|call| call.captions.as_mut()) {
                    captions.translating = Translating::Fetching;
                    captions.listening.translate(Some(into));
                }
            }
            None => {}
        }
        cx.notify();
    }

    /// The user turned the download down.
    pub(crate) fn dismiss_caption_question(&mut self, cx: &mut Context<Self>) {
        self.caption_question = None;
        cx.notify();
    }

    /// How large the download asked about is, in megabytes.
    pub(crate) fn caption_download_megabytes(&self, cx: &App) -> u32 {
        match self.caption_question {
            Some(CaptionQuestion::Translation) => self.translation.megabytes(self.tongue(cx)),
            Some(CaptionQuestion::Speech) | None => natizap_speech::MODEL_MEGABYTES,
        }
    }

    /// The captions of the call under way, as drawn at `now`.
    pub(crate) fn captions_shown(&self, now: Instant) -> CaptionsShown {
        let Some(captions) = self.call.as_ref().and_then(|call| call.captions.as_ref()) else {
            return CaptionsShown::default();
        };
        let lines = captions.strip.lines(now);
        let note = match (captions.hearing, captions.translating) {
            (Hearing::Failed, _) => Some("Captions are unavailable"),
            (Hearing::Fetching, _) => Some("Downloading the speech model…"),
            (_, Translating::Fetching) => Some("Downloading the translation models…"),
            (_, Translating::Failed) if lines.is_empty() => Some("Captions are not translated"),
            (Hearing::Listening, _) if lines.is_empty() => Some("Listening…"),
            (Hearing::Listening, _) => None,
        };
        CaptionsShown {
            on: true,
            translating: matches!(
                captions.translating,
                Translating::Fetching | Translating::On
            ),
            lines,
            note,
        }
    }

    /// Whether captions can go on: only once the call has sound.
    pub(crate) fn captions_possible(&self) -> bool {
        self.call
            .as_ref()
            .is_some_and(|call| call.audio.is_some() && matches!(call.phase, Phase::Live { .. }))
    }

    fn start_captions(&mut self, cx: &mut Context<Self>) {
        // The exact code chosen for captions (Settings, Calls) wins;
        // Auto expects the interface's language (`en`, `pt` for pt-BR).
        let language = self
            .choices
            .captions_language
            .code()
            .or_else(|| cx.language().code().split('-').next());
        let Some(call) = self.call.as_mut() else {
            return;
        };
        let Some(audio) = call.audio.as_ref() else {
            return;
        };
        let (listening, heard) = Listening::start(Ears {
            frames: audio.overhear(BACKLOG),
            rate: audio.format().rate,
            speech: self.speech.clone(),
            translation: self.translation.clone(),
            language,
            into: None,
        });
        let serial = call.serial;
        let hearing = cx.spawn(async move |this, cx| {
            while let Ok(heard) = heard.recv().await {
                if this
                    .update(cx, |desk, cx| desk.heard(serial, heard, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        // Lines fade away on their own: drawn again while they do.
        let fading = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(FADE_STEP).await;
                let drawn = this.update(cx, |desk, cx| {
                    let showing = desk
                        .call
                        .as_ref()
                        .and_then(|call| call.captions.as_ref())
                        .is_some_and(|captions| captions.strip.is_showing(Instant::now()));
                    if showing {
                        cx.notify();
                    }
                });
                if drawn.is_err() {
                    break;
                }
            }
        });
        call.captions = Some(Captioning {
            listening,
            strip: CaptionStrip::default(),
            hearing: if self.speech.is_ready() {
                Hearing::Listening
            } else {
                Hearing::Fetching
            },
            translating: Translating::Off,
            _tasks: [hearing, fading],
        });
    }

    fn heard(&mut self, serial: u64, heard: Heard, cx: &mut Context<Self>) {
        let Some(captions) = self.current(serial).and_then(|call| call.captions.as_mut()) else {
            return;
        };
        match heard {
            Heard::Fetching => captions.hearing = Hearing::Fetching,
            Heard::Listening => captions.hearing = Hearing::Listening,
            Heard::Failed => captions.hearing = Hearing::Failed,
            Heard::Saying(text) => captions.strip.saying(&text),
            Heard::Said(text) => captions.strip.said(&text, Instant::now()),
            Heard::FetchingTranslation => captions.translating = Translating::Fetching,
            Heard::Translating => {
                // Turned off while the models loaded: they stay unused.
                if captions.translating != Translating::Off {
                    captions.translating = Translating::On;
                }
            }
            Heard::NoTranslation => captions.translating = Translating::Failed,
        }
        cx.notify();
    }
}

impl CallDesk {
    /// The language captions are translated into: the exact code
    /// chosen for captions when it has translation models (`ar`,
    /// `en`, `pt`), else the interface's. So العربية (ar) both
    /// hears Arabic with translation off and shows Arabic
    /// captions, from any spoken language, with it on.
    fn tongue(&self, cx: &App) -> Tongue {
        match self.choices.captions_language.code() {
            Some("ar") => Tongue::Arabic,
            Some("en") => Tongue::English,
            Some("pt") => Tongue::Portuguese,
            _ => match cx.language() {
                Language::Portuguese => Tongue::Portuguese,
                Language::English => Tongue::English,
            },
        }
    }
}
