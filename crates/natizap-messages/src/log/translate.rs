//! Messages translated on this computer: the translation models are
//! downloaded once, when the user agrees, and stay loaded a while after
//! each translation, so the next one is quick, then let go: they weigh
//! over half a gigabyte in memory.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use gpui::{AppContext as _, Context, Task};
use natizap_translate::{Tongue, TranslationModels, Translator};

use natizap_protocol::ChatId;

use super::backlog::read;
use super::prefs::{SmartTemplate, TranslateTarget};
use super::{Aside, Input, MessageLog};
use crate::store::MessageStore;

/// How long the models stay loaded after a translation.
const KEPT_LOADED: Duration = Duration::from_mins(5);

/// How many of a chat's newest incoming messages auto-translate takes
/// on at once; older ones translate by hand, or when they arrive.
const AUTO_TRANSLATED: usize = 30;

/// Where a message's translation stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Translation {
    /// The models are downloading, for this message.
    Fetching,
    Working,
    Done {
        /// The language it was in, named in that language.
        from: Option<String>,
        text: String,
    },
    /// It is in the interface's language already.
    Same,
    Failed,
}

/// The translation models and the translator, while loaded.
pub(super) struct Translating {
    models: TranslationModels,
    loaded: Arc<Mutex<Option<Translator>>>,
    shown: Arc<HashMap<String, Translation>>,
    /// Translations kept from before, by message id and the language
    /// translated into: read back, never run through the models again.
    kept: HashMap<(String, Tongue), Translation>,
    /// Messages auto-translation already took on, so a redraw or a
    /// reopened chat never queues one twice; a failure waits for the
    /// user to ask by hand.
    attempted: HashSet<(String, Tongue)>,
    letting_go: Task<()>,
}

impl std::fmt::Debug for Translating {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Translating").finish_non_exhaustive()
    }
}

impl Translating {
    /// Translation with the models kept in `models_dir`.
    pub(super) fn new(models_dir: &Path) -> Self {
        Self {
            models: TranslationModels::in_dir(&models_dir.join("translation")),
            loaded: Arc::default(),
            shown: Arc::default(),
            kept: HashMap::new(),
            attempted: HashSet::new(),
            letting_go: Task::ready(()),
        }
    }
}

/// The code a translation into `into` is kept under.
fn code(into: Tongue) -> &'static str {
    match into {
        Tongue::English => "en",
        Tongue::Arabic => "ar",
        Tongue::Portuguese => "pt",
    }
}

impl MessageLog {
    /// Reads the translations kept from before.
    pub(super) fn load_translations(path: PathBuf, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            let kept = cx
                .background_spawn(async move { read(&path, MessageStore::translations) })
                .await;
            let _ = this.update(cx, |log, cx| {
                for (id, into, from, text) in kept {
                    let into = match into.as_str() {
                        "ar" => Tongue::Arabic,
                        "pt" => Tongue::Portuguese,
                        _ => Tongue::English,
                    };
                    log.translating
                        .kept
                        .insert((id, into), Translation::Done { from, text });
                }
                cx.notify();
            });
        })
    }

    /// The translations shown, by message id.
    pub(crate) fn translations(&self) -> &Arc<HashMap<String, Translation>> {
        &self.translating.shown
    }

    /// How much translating into `into` downloads first; nothing once the
    /// models are there.
    pub(crate) fn translation_megabytes(&self, into: Tongue) -> u32 {
        self.translating.models.megabytes(into)
    }

    /// Translates message `message_id`, saying `text`, into `into`,
    /// downloading the models first if need be.
    pub(crate) fn translate(
        &mut self,
        message_id: String,
        text: String,
        into: Tongue,
        cx: &mut Context<Self>,
    ) {
        self.translating
            .attempted
            .insert((message_id.clone(), into));
        if let Some(kept) = self.translating.kept.get(&(message_id.clone(), into)) {
            let kept = kept.clone();
            self.show_translation(&message_id, Some(kept), cx);
            return;
        }
        let models = self.translating.models.clone();
        let state = if models.is_ready(into) {
            Translation::Working
        } else {
            Translation::Fetching
        };
        self.show_translation(&message_id, Some(state), cx);
        let loaded = Arc::clone(&self.translating.loaded);
        let working = cx.background_spawn(async move {
            let mut loaded = loaded.lock().unwrap_or_else(PoisonError::into_inner);
            if loaded
                .as_ref()
                .is_none_or(|translator| translator.into() != into)
            {
                *loaded = None;
                models.download(into)?;
                *loaded = Some(models.load(into)?);
            }
            match loaded.as_mut() {
                Some(translator) => translator.translate(&text),
                None => Ok(None),
            }
        });
        cx.spawn(async move |this, cx| {
            let translated = working.await;
            let _ = this.update(cx, |log, cx| {
                if let Ok(Some(done)) = &translated {
                    log.translating.kept.insert(
                        (message_id.clone(), into),
                        Translation::Done {
                            from: done.from.clone(),
                            text: done.text.clone(),
                        },
                    );
                    let _ = log.inputs.send(Input::Aside(Aside::Translation(
                        message_id.clone(),
                        code(into).to_owned(),
                        done.from.clone(),
                        done.text.clone(),
                    )));
                }
                let state = match translated {
                    Ok(Some(translated)) => Translation::Done {
                        from: translated.from,
                        text: translated.text,
                    },
                    Ok(None) => Translation::Same,
                    Err(error) => {
                        tracing::warn!(%error, "message not translated");
                        Translation::Failed
                    }
                };
                log.show_translation(&message_id, Some(state), cx);
                log.let_go_later(cx);
            });
        })
        .detach();
    }

    /// Shows message `message_id` as written again.
    pub(crate) fn show_original(&mut self, message_id: &str, cx: &mut Context<Self>) {
        self.show_translation(message_id, None, cx);
    }

    fn show_translation(
        &mut self,
        message_id: &str,
        state: Option<Translation>,
        cx: &mut Context<Self>,
    ) {
        let shown = Arc::make_mut(&mut self.translating.shown);
        match state {
            Some(state) => shown.insert(message_id.to_owned(), state),
            None => shown.remove(message_id),
        };
        cx.notify();
    }

    /// Translates `messages` (id, text, into) on their own, for a chat
    /// set to auto-translate: ones already shown, kept or attempted
    /// are left, and nothing downloads for it — the first translation
    /// by hand asks before the models come down, after which this
    /// runs. At most the newest few are taken, so opening a long chat
    /// does not queue its whole history.
    pub(crate) fn auto_translate(
        &mut self,
        messages: Vec<(String, String, Tongue)>,
        cx: &mut Context<Self>,
    ) {
        let shown = Arc::clone(&self.translating.shown);
        for (id, text, into) in messages.into_iter().rev().take(AUTO_TRANSLATED).rev() {
            if shown.contains_key(&id)
                || self.translating.attempted.contains(&(id.clone(), into))
                || self.translating.models.megabytes(into) > 0
            {
                continue;
            }
            self.translate(id, text, into, cx);
        }
    }

    /// The language messages are translated into.
    pub(crate) fn translate_target(&self) -> TranslateTarget {
        self.prefs.translate_target
    }

    /// Translates into `target` from now on, and keeps the choice.
    pub(crate) fn set_translate_target(&mut self, target: TranslateTarget, cx: &mut Context<Self>) {
        self.prefs.translate_target = target;
        self.keep_prefs(cx);
    }

    /// Whether `chat`'s incoming messages translate on their own.
    pub(crate) fn auto_translates(&self, chat: &ChatId) -> bool {
        self.prefs.auto_translate.contains(chat.as_str())
    }

    /// Turns `chat`'s auto-translation on or off, and keeps it.
    pub(crate) fn set_auto_translate(&mut self, chat: &ChatId, on: bool, cx: &mut Context<Self>) {
        if on {
            self.prefs.auto_translate.insert(chat.as_str().to_owned());
        } else {
            self.prefs.auto_translate.remove(chat.as_str());
        }
        self.keep_prefs(cx);
    }

    /// Whether smart reply chips are offered at all.
    pub(crate) fn smart_replies(&self) -> bool {
        self.prefs.smart_replies
    }

    /// Offers smart reply chips from now on, or not, and keeps it.
    pub(crate) fn set_smart_replies(&mut self, on: bool, cx: &mut Context<Self>) {
        self.prefs.smart_replies = on;
        self.keep_prefs(cx);
    }

    /// Whether smart reply chips are offered in `chat`.
    pub(crate) fn smart_replies_in(&self, chat: &ChatId) -> bool {
        self.prefs.smart_replies && !self.prefs.smart_replies_off.contains(chat.as_str())
    }

    /// Whether `chat` itself hides the smart reply chips, whatever
    /// the setting for every chat says.
    pub(crate) fn smart_replies_hidden_in(&self, chat: &ChatId) -> bool {
        self.prefs.smart_replies_off.contains(chat.as_str())
    }

    /// Turns `chat`'s smart reply chips on or off, and keeps it.
    pub(crate) fn set_smart_replies_in(&mut self, chat: &ChatId, on: bool, cx: &mut Context<Self>) {
        if on {
            self.prefs.smart_replies_off.remove(chat.as_str());
        } else {
            self.prefs
                .smart_replies_off
                .insert(chat.as_str().to_owned());
        }
        self.keep_prefs(cx);
    }

    /// The smart-reply templates kept.
    pub(crate) fn smart_templates(&self) -> &[SmartTemplate] {
        &self.prefs.smart_templates
    }

    /// Keeps `templates` as the smart-reply templates, the user's own
    /// from now on.
    pub(crate) fn set_smart_templates(
        &mut self,
        templates: Vec<SmartTemplate>,
        cx: &mut Context<Self>,
    ) {
        self.prefs.smart_templates = templates;
        self.prefs.smart_templates_custom = true;
        self.keep_prefs(cx);
    }

    /// Lets the models go a while from now, unless another translation
    /// comes first.
    fn let_go_later(&mut self, cx: &mut Context<Self>) {
        let loaded = Arc::clone(&self.translating.loaded);
        let timer = cx.background_executor().timer(KEPT_LOADED);
        self.translating.letting_go = cx.background_spawn(async move {
            timer.await;
            *loaded.lock().unwrap_or_else(PoisonError::into_inner) = None;
        });
    }
}
