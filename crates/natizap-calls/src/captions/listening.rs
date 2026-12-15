//! The thread writing captions down: it hears the other end's frames,
//! cuts them into phrases and writes each down with the speech model,
//! translated when asked. It holds the models only while it runs, and
//! ends once the call's sound stops being overheard or it is dropped.

use natizap_speech::{SpeechError, SpeechModel};
use natizap_translate::{Tongue, TranslationModels, Translator};

use super::phrase::{Phrase, Step, to_speech_rate};

/// Frames waiting past which the thread has fallen behind the call: what
/// waits is dropped, and the phrase with it, so captions keep up.
const BEHIND: usize = 32;

/// What the thread tells about the captions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Heard {
    /// The speech model is downloading.
    Fetching,
    /// Listening to the other end.
    Listening,
    /// What is being said so far.
    Saying(String),
    /// A line finished.
    Said(String),
    /// The translation models are downloading.
    FetchingTranslation,
    /// Translating lines from now on.
    Translating,
    /// The translation models could not be downloaded or loaded: lines
    /// show as said.
    NoTranslation,
    /// The speech model could not be downloaded or loaded.
    Failed,
}

/// The thread writing captions down. Dropping it stops the thread.
#[derive(Debug)]
pub(crate) struct Listening {
    translate: async_channel::Sender<Option<Tongue>>,
}

/// What the thread is given to work with.
pub(crate) struct Ears {
    /// The other end's frames, mono at `rate`.
    pub(crate) frames: async_channel::Receiver<Vec<i16>>,
    pub(crate) rate: u32,
    pub(crate) speech: SpeechModel,
    pub(crate) translation: TranslationModels,
    /// The language to expect when not translating: the interface's.
    pub(crate) language: Option<&'static str>,
    /// The language to translate into from the start, if any.
    pub(crate) into: Option<Tongue>,
}

impl Listening {
    /// Starts writing down what `ears` hear; what it tells comes out of
    /// the receiver returned.
    pub(crate) fn start(ears: Ears) -> (Self, async_channel::Receiver<Heard>) {
        let (translate, orders) = async_channel::unbounded();
        let (tell, told) = async_channel::unbounded();
        if let Some(into) = ears.into {
            let _ = translate.try_send(Some(into));
        }
        let spawned = std::thread::Builder::new()
            .name("natizap-captions".into())
            .spawn(move || listen(&ears, &orders, &tell));
        if let Err(error) = spawned {
            tracing::warn!(%error, "no thread for live captions");
        }
        (Self { translate }, told)
    }

    /// Translates lines into `into` from now on, or shows them as said.
    pub(crate) fn translate(&self, into: Option<Tongue>) {
        let _ = self.translate.try_send(into);
    }
}

fn listen(
    ears: &Ears,
    orders: &async_channel::Receiver<Option<Tongue>>,
    tell: &async_channel::Sender<Heard>,
) {
    let tell = |heard: Heard| {
        let _ = tell.try_send(heard);
    };
    if !ears.speech.is_ready() {
        tell(Heard::Fetching);
    }
    // Whisper hears in a helper child, never in this process: its
    // native abort (an illegal instruction on a processor the build
    // was not pinned for) once took the whole app with it when CC was
    // pressed. In the child it ends only captions, below.
    let loaded = ears
        .speech
        .download()
        .and_then(|()| ears.speech.load_isolated());
    let mut listener = match loaded {
        Ok(listener) => listener,
        Err(error) => {
            tracing::warn!(%error, "no live captions");
            tell(Heard::Failed);
            return;
        }
    };
    tell(Heard::Listening);
    let mut translator: Option<Translator> = None;
    let (mut phrase, mut sound) = (Phrase::default(), Vec::new());
    loop {
        while let Ok(into) = orders.try_recv() {
            translator = into.and_then(|into| load_translator(&ears.translation, into, &tell));
        }
        if orders.is_closed() {
            break;
        }
        let Ok(frame) = ears.frames.recv_blocking() else {
            break;
        };
        if ears.frames.len() > BEHIND {
            while ears.frames.try_recv().is_ok() {}
            phrase.drop_behind();
            continue;
        }
        sound.clear();
        to_speech_rate(&frame, ears.rate, &mut sound);
        // Translating, the other end may speak any language: the model
        // tells which.
        let language = if translator.is_some() {
            None
        } else {
            ears.language
        };
        match phrase.push(&sound) {
            Step::Wait => {}
            Step::Sketch => match listener.sketch(phrase.sound(), language) {
                Ok(text) => tell(Heard::Saying(text)),
                // Nothing to hear in this stretch: captions go on.
                Err(SpeechError::Silence) => {}
                Err(error) => {
                    // The helper crashed, hung or failed: captions
                    // turn off and say so; the call and the app go on.
                    tracing::warn!(%error, "live captions stopped");
                    tell(Heard::Failed);
                    return;
                }
            },
            Step::Finish => {
                let said = phrase.take();
                let text = match listener.sketch(&said, language) {
                    Ok(text) => text,
                    Err(SpeechError::Silence) => continue,
                    Err(error) => {
                        tracing::warn!(%error, "live captions stopped");
                        tell(Heard::Failed);
                        return;
                    }
                };
                let text = match translator
                    .as_mut()
                    .map(|translator| translator.translate(&text))
                {
                    Some(Ok(Some(translated))) => translated.text,
                    Some(Err(error)) => {
                        tracing::debug!(%error, "a caption was not translated");
                        text
                    }
                    Some(Ok(None)) | None => text,
                };
                tell(Heard::Said(text));
            }
        }
    }
}

/// The translator into `into`, downloading its models first if need be.
fn load_translator(
    models: &TranslationModels,
    into: Tongue,
    tell: &impl Fn(Heard),
) -> Option<Translator> {
    if !models.is_ready(into) {
        tell(Heard::FetchingTranslation);
    }
    match models.download(into).and_then(|()| models.load(into)) {
        Ok(translator) => {
            tell(Heard::Translating);
            Some(translator)
        }
        Err(error) => {
            tracing::warn!(%error, "captions are not translated");
            tell(Heard::NoTranslation);
            None
        }
    }
}
