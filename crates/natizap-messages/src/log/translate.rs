//! Messages translated online by Microsoft's free service, or on
//! this computer by the local models when online is turned off (or
//! fails and the models are already downloaded). Online is the
//! default: no 308 MB download and far better Arabic, at the price
//! of the message text leaving the computer, which the user is told
//! before the first one goes. Every result is kept, by provider, so
//! each message is translated once and an old local translation
//! never stands in for the online one. The models, when used, are
//! downloaded once with the user's agreement and stay loaded a
//! while after each translation, then let go: they weigh over half
//! a gigabyte in memory.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use gpui::{AppContext as _, Context, Task};
use natizap_translate::{OnlineTranslator, Tongue, TranslateError, TranslationModels, Translator};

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
    /// It could not be translated, and why: shown under the
    /// message, never a bare "could not translate".
    Failed(TranslateFailure),
}

/// Why a translation did not happen, in terms the user can act
/// on: wait out a rate limit, agree to online translation, or
/// download the local models, rather than retrying blind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TranslateFailure {
    /// The free online service rate-limited (HTTP 429).
    RateLimited,
    /// The free online service refused, even with a fresh token.
    Refused,
    /// The free online service failed otherwise; its detail.
    Online(String),
    /// The local models failed (download, load or run); detail.
    Local(String),
    /// Auto-translation is on but online translation has not
    /// been agreed to yet, so nothing was sent.
    NoConsent,
    /// Auto-translation is on, online is off, and the local
    /// models are not downloaded, so nothing ran.
    ModelsMissing,
}

impl TranslateFailure {
    /// The failure `error` is, by which provider raised it.
    fn of(error: &TranslateError) -> Self {
        match error {
            TranslateError::OnlineRateLimited => Self::RateLimited,
            TranslateError::OnlineRefused => Self::Refused,
            TranslateError::Online(detail) => Self::Online(detail.clone()),
            TranslateError::Download(error) => {
                Self::Local(format!("could not download a model: {error}"))
            }
            other => Self::Local(other.to_string()),
        }
    }

    /// Said in one line, for the log and for naming both
    /// providers when the online attempt and the local fallback
    /// fail together.
    fn describe(&self) -> String {
        match self {
            Self::RateLimited => "online rate-limited".to_owned(),
            Self::Refused => "online refused".to_owned(),
            Self::Online(detail) => format!("online failed: {detail}"),
            Self::Local(detail) => format!("local failed: {detail}"),
            Self::NoConsent => "online translation not agreed to yet".to_owned(),
            Self::ModelsMissing => "local models not downloaded".to_owned(),
        }
    }
}

/// The translation models and the translators, while loaded.
pub(super) struct Translating {
    models: TranslationModels,
    loaded: Arc<Mutex<Option<Translator>>>,
    /// The online translator, kept for its token; its lock also
    /// queues online translations one at a time, so auto-translating
    /// a chat does not burst at the free service.
    online: Arc<Mutex<OnlineTranslator>>,
    shown: Arc<HashMap<String, Translation>>,
    /// Translations kept from before, by message id and the language
    /// translated into: read back, never run through the models again.
    kept: HashMap<(String, Tongue, bool), Translation>,
    /// Messages auto-translation already took on, so a redraw or a
    /// reopened chat never queues one twice; a failure waits for the
    /// user to ask by hand. By provider too, so turning online on
    /// or off retries what the other way failed.
    attempted: HashSet<(String, Tongue, bool)>,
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
            online: Arc::new(Mutex::new(OnlineTranslator::new())),
            shown: Arc::default(),
            kept: HashMap::new(),
            attempted: HashSet::new(),
            letting_go: Task::ready(()),
        }
    }
}

/// The code a translation into `into` is kept under, by provider:
/// online results carry the suffix, so a kept local translation and
/// a kept online one live side by side and neither masks the other.
fn code(into: Tongue, online: bool) -> String {
    if online {
        format!("{}-online", into.code())
    } else {
        into.code().to_owned()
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
                    let online = into.ends_with("-online");
                    let into = match into.trim_end_matches("-online") {
                        "ar" => Tongue::Arabic,
                        "pt" => Tongue::Portuguese,
                        _ => Tongue::English,
                    };
                    log.translating
                        .kept
                        .insert((id, into, online), Translation::Done { from, text });
                }
                cx.notify();
            });
        })
    }

    /// The translations shown, by message id.
    pub(crate) fn translations(&self) -> &Arc<HashMap<String, Translation>> {
        &self.translating.shown
    }

    /// How much translating into `into` downloads first; nothing
    /// online, and nothing once the models are there.
    pub(crate) fn translation_megabytes(&self, into: Tongue) -> u32 {
        if self.prefs.online_translate {
            0
        } else {
            self.translating.models.megabytes(into)
        }
    }

    /// Whether messages translate online, their text leaving the
    /// computer, rather than by the local models.
    pub(crate) fn online_translate(&self) -> bool {
        self.prefs.online_translate
    }

    /// Translates online from now on, or only on this computer, and
    /// keeps the choice. Turning it on here, under the notice that
    /// says where the text goes, is the agreement the first manual
    /// translation would otherwise ask for.
    pub(crate) fn set_online_translate(&mut self, on: bool, cx: &mut Context<Self>) {
        self.prefs.online_translate = on;
        if on {
            self.prefs.online_translate_seen = true;
        }
        self.keep_prefs(cx);
    }

    /// Whether the user has been told online translation sends
    /// message text to Microsoft and agreed.
    pub(crate) fn online_translate_seen(&self) -> bool {
        self.prefs.online_translate_seen
    }

    /// Remembers that agreement, so it is asked once.
    pub(crate) fn mark_online_translate_seen(&mut self, cx: &mut Context<Self>) {
        self.prefs.online_translate_seen = true;
        self.keep_prefs(cx);
    }

    /// Translates message `message_id`, saying `text`, into `into`:
    /// online when that is on, falling back to the local models only
    /// when they are already downloaded (never downloading 308 MB
    /// unasked); otherwise by the models, downloading them first if
    /// need be. The result is kept by provider.
    pub(crate) fn translate(
        &mut self,
        message_id: String,
        text: String,
        into: Tongue,
        cx: &mut Context<Self>,
    ) {
        let online = self.prefs.online_translate;
        self.translating
            .attempted
            .insert((message_id.clone(), into, online));
        if let Some(kept) = self
            .translating
            .kept
            .get(&(message_id.clone(), into, online))
        {
            let kept = kept.clone();
            self.show_translation(&message_id, Some(kept), cx);
            return;
        }
        let models = self.translating.models.clone();
        let state = if online || models.is_ready(into) {
            Translation::Working
        } else {
            Translation::Fetching
        };
        self.show_translation(&message_id, Some(state), cx);
        let loaded = Arc::clone(&self.translating.loaded);
        let online_translator = Arc::clone(&self.translating.online);
        let working = cx.background_spawn(async move {
            // Why online failed, when the local models then take
            // over: if they fail too, both reasons are reported.
            let mut online_failure = None;
            // Which provider answered, so the result is kept under it.
            if online {
                let answered = online_translator
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .translate(&text, into);
                match answered {
                    Ok(done) => return Ok((done, true)),
                    Err(error) if models.is_ready(into) => {
                        tracing::warn!(%error, "online translation failed, using the local models");
                        online_failure = Some(TranslateFailure::of(&error));
                    }
                    Err(error) => return Err(TranslateFailure::of(&error)),
                }
            }
            let local = (|| {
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
                    Some(translator) => translator.translate(&text).map(|done| (done, false)),
                    None => Ok((None, false)),
                }
            })();
            local.map_err(|error: TranslateError| {
                let failure = TranslateFailure::of(&error);
                match online_failure {
                    // Both providers failed: name both, or the
                    // user retries the one that cannot work.
                    Some(online) => TranslateFailure::Local(format!(
                        "{}; {} first",
                        failure.describe(),
                        online.describe()
                    )),
                    None => failure,
                }
            })
        });
        cx.spawn(async move |this, cx| {
            let translated = working.await;
            let _ = this.update(cx, |log, cx| {
                if let Ok((Some(done), used_online)) = &translated {
                    log.translating.kept.insert(
                        (message_id.clone(), into, *used_online),
                        Translation::Done {
                            from: done.from.clone(),
                            text: done.text.clone(),
                        },
                    );
                    let _ = log.inputs.send(Input::Aside(Aside::Translation(
                        message_id.clone(),
                        code(into, *used_online),
                        done.from.clone(),
                        done.text.clone(),
                    )));
                }
                let state = match translated {
                    Ok((Some(translated), _)) => Translation::Done {
                        from: translated.from,
                        text: translated.text,
                    },
                    Ok((None, _)) => Translation::Same,
                    Err(failure) => {
                        tracing::warn!(reason = %failure.describe(), "message not translated");
                        Translation::Failed(failure)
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
    /// are left, and nothing downloads or leaves the computer for it
    /// unasked — the first translation by hand asks before the models
    /// come down or the text goes online, after which this runs. At
    /// most the newest few are taken, so opening a long chat does not
    /// queue its whole history.
    pub(crate) fn auto_translate(
        &mut self,
        messages: Vec<(String, String, Tongue)>,
        cx: &mut Context<Self>,
    ) {
        let shown = Arc::clone(&self.translating.shown);
        let online = self.prefs.online_translate;
        // Nothing runs unasked, but silently doing nothing reads
        // as broken: the reason shows under each message instead,
        // once, until translating by hand asks and settles it.
        let blocked = if online && !self.prefs.online_translate_seen {
            Some(TranslateFailure::NoConsent)
        } else {
            None
        };
        for (id, text, into) in messages.into_iter().rev().take(AUTO_TRANSLATED).rev() {
            let blocked = blocked.clone().or_else(|| {
                (!online && self.translating.models.megabytes(into) > 0)
                    .then_some(TranslateFailure::ModelsMissing)
            });
            // A "not yet agreed / not downloaded" note is not an
            // attempt: once the block lifts (agreed by hand, or
            // the models downloaded for one message), the rest
            // translate on their own instead of keeping the note.
            let stale_note = matches!(
                shown.get(&id),
                Some(Translation::Failed(
                    TranslateFailure::NoConsent | TranslateFailure::ModelsMissing
                ))
            ) && blocked.is_none();
            if (shown.contains_key(&id) && !stale_note)
                || self
                    .translating
                    .attempted
                    .contains(&(id.clone(), into, online))
            {
                continue;
            }
            if let Some(failure) = blocked {
                self.show_translation(&id, Some(Translation::Failed(failure)), cx);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_says_which_provider_and_why() {
        assert_eq!(
            TranslateFailure::of(&TranslateError::OnlineRateLimited),
            TranslateFailure::RateLimited
        );
        assert_eq!(
            TranslateFailure::of(&TranslateError::OnlineRefused),
            TranslateFailure::Refused
        );
        assert_eq!(
            TranslateFailure::of(&TranslateError::Online("timed out".to_owned())),
            TranslateFailure::Online("timed out".to_owned())
        );
        assert!(matches!(
            TranslateFailure::of(&TranslateError::Model("bad weights".to_owned())),
            TranslateFailure::Local(_)
        ));
    }
}
