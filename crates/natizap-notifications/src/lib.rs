//! Notifications: a chime when a message arrives that the user is not
//! looking at, as the phone sounds for messages outside the open chat, a
//! system notification while natizap is in the background, and the
//! settings that choose when and how.
//!
//! [`Notifier`] hears new messages itself; the binary tells it what is on
//! screen ([`Notifier::set_focused`], [`Notifier::set_open`]), which chats
//! stay silent ([`Notifier::set_muted`], [`Notifier::set_snoozed`]) and what chats and people are
//! called ([`Notifier::set_titles`], [`Notifier::set_names`]).
//! [`NotificationSettings`] is the settings page that changes its
//! [`Preferences`] and its [`AlertWords`]. [`Focus`] is Do Not Disturb, shared by every account's
//! notifier, with its settings page [`FocusSettings`] and its title bar
//! [`FocusBadge`].

mod alert_words;
mod focus;
mod heard;
mod i18n;
mod keys;
mod popup;
mod preferences;
mod reply;
mod responses;
mod settings;
mod tone;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{Context, Entity, EventEmitter, SharedString, Task};
use natizap_playback::{Clip, sound_samples};
use natizap_protocol::whatsapp_rust::prelude::EventKind;
use natizap_protocol::{ChatId, PersonName, Protocol};
use natizap_ui::Tr as _;

use crate::heard::{Arrival, Quiet, arrivals};
use crate::popup::Directory;

pub use alert_words::AlertWords;
pub use focus::{Allowed, Clock, Focus, FocusBadge, FocusSettings, Lasting, Schedule};
pub use i18n::PT_BR;
pub use keys::{ToggleDoNotDisturb, hotkeys};
pub use preferences::{Alert, Preferences, Preview};
pub use reply::{QuickReply, QuickReplyDismissed, QuickReplySent, ReplyLine, ReplyRequested};
pub use settings::NotificationSettings;
pub use tone::Tone;

/// The shortest gap between two chimes: a burst of messages, such as those
/// that queued up while offline, chimes once.
const QUIET_AFTER_CHIME: Duration = Duration::from_millis(1500);
/// The shortest gap between two notifications about messages queued while
/// offline, which may arrive over several batches.
const QUIET_AFTER_AWAY: Duration = Duration::from_secs(60);

/// The user pressed Mark as read on a chat's system notification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationMarkedRead {
    /// The chat it was about.
    pub chat: ChatId,
}

/// The user clicked a system notification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationOpened {
    /// The chat it was about; `None` for one about several chats.
    pub chat: Option<ChatId>,
}

/// Sounds a chime for messages that arrive where the user is not looking,
/// and shows them in the system's notifications while natizap is in the
/// background. Notifies observers when its preferences change, and emits
/// [`NotificationOpened`] and [`NotificationMarkedRead`].
pub struct Notifier {
    /// The account, for its own addresses when a message mentions it.
    protocol: Entity<Protocol>,
    preferences: Preferences,
    /// Words that make a message notify even in a muted chat.
    alert_words: AlertWords,
    /// Where the preferences are kept.
    path: PathBuf,
    quiet: Quiet,
    directory: Directory,
    chimed: Option<Instant>,
    /// When the user was last told of messages queued while offline.
    told_away: Option<Instant>,
    tones: Vec<(Tone, Arc<[f32]>)>,
    /// Which notifier this is, among the accounts', for clicks on its
    /// notifications to come back to it.
    number: usize,
    /// Each notified chat's title and latest lines, for its reply window.
    recent: HashMap<ChatId, (String, VecDeque<ReplyLine>)>,
    _tasks: [Task<()>; 2],
}

impl std::fmt::Debug for Notifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Notifier")
            .field("preferences", &self.preferences)
            .field("quiet", &self.quiet)
            .finish_non_exhaustive()
    }
}

impl EventEmitter<NotificationOpened> for Notifier {}
impl EventEmitter<NotificationMarkedRead> for Notifier {}
impl EventEmitter<ReplyRequested> for Notifier {}

impl Notifier {
    /// Listens for messages arriving through `protocol`, with the
    /// preferences kept at `path`.
    pub fn new(protocol: &Entity<Protocol>, path: PathBuf, cx: &mut Context<Self>) -> Self {
        let events = protocol.read(cx).subscribe(&[EventKind::Messages]);
        let hearing = cx.spawn(async move |this, cx| {
            while let Ok(event) = events.recv().await {
                let arrivals = arrivals(&event);
                if arrivals.is_empty() {
                    let messages = event.messages().count();
                    if messages > 0 {
                        tracing::debug!(messages, "messages heard, none to notify about");
                    }
                    continue;
                }
                if this
                    .update(cx, |notifier, cx| notifier.hear(&arrivals, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        let reading = path.clone();
        let loading = cx.spawn(async move |this, cx| {
            let text = cx
                .background_spawn(async move { std::fs::read_to_string(reading) })
                .await;
            let (preferences, alert_words) = match text {
                Ok(text) => (Preferences::parse(&text), AlertWords::parse(&text)),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
                Err(error) => {
                    tracing::warn!(%error, "could not read the notification settings");
                    return;
                }
            };
            let _ = this.update(cx, |notifier, cx| {
                notifier.preferences = preferences;
                notifier.quiet.alerts_through_focus = alert_words.through_focus();
                notifier.alert_words = alert_words;
                cx.notify();
            });
        });
        let number = responses::register(cx.weak_entity(), cx);
        Self {
            protocol: protocol.clone(),
            preferences: Preferences::default(),
            alert_words: AlertWords::default(),
            path,
            quiet: Quiet::default(),
            directory: Directory::default(),
            chimed: None,
            told_away: None,
            tones: Tone::ALL
                .into_iter()
                .map(|tone| (tone, tone.samples().into()))
                .collect(),
            number,
            recent: HashMap::new(),
            _tasks: [hearing, loading],
        }
    }

    /// How natizap notifies.
    #[must_use]
    pub fn preferences(&self) -> Preferences {
        self.preferences.clone()
    }

    /// Changes how natizap notifies, and keeps the change on disk.
    pub fn set_preferences(&mut self, preferences: Preferences, cx: &mut Context<Self>) {
        if self.preferences == preferences {
            return;
        }
        self.preferences = preferences;
        self.keep(cx);
    }

    /// Hides `chat`'s notification preview, text and image alike,
    /// whatever the choices for its kind say, or stops hiding it.
    /// `addresses` is every address the chat is known under, so a
    /// hiding kept under another of them is lifted too.
    pub fn set_preview_hidden(
        &mut self,
        chat: &ChatId,
        addresses: &[ChatId],
        hidden: bool,
        cx: &mut Context<Self>,
    ) {
        let mut preferences = self.preferences.clone();
        preferences
            .preview_hidden
            .retain(|kept| kept != chat && !addresses.contains(kept));
        if hidden {
            preferences.preview_hidden.push(chat.clone());
        }
        self.set_preferences(preferences, cx);
    }

    /// The chats whose notification preview is hidden, by the title
    /// the chat list knows them under where it does, for the settings
    /// list that lifts a hiding.
    #[must_use]
    pub fn preview_hidden_titles(&self) -> Vec<(ChatId, SharedString)> {
        self.preferences
            .preview_hidden
            .iter()
            .map(|chat| {
                let title = self.directory.titles.get(chat).cloned().unwrap_or_else(|| {
                    chat.phone_number()
                        .unwrap_or_else(|| chat.as_str().to_owned())
                        .into()
                });
                (chat.clone(), title)
            })
            .collect()
    }

    /// The words that make a message notify even in a muted or archived
    /// chat.
    #[must_use]
    pub fn alert_words(&self) -> &AlertWords {
        &self.alert_words
    }

    /// Changes the alert words, and keeps the change on disk.
    pub fn set_alert_words(&mut self, words: AlertWords, cx: &mut Context<Self>) {
        if self.alert_words == words {
            return;
        }
        self.quiet.alerts_through_focus = words.through_focus();
        self.alert_words = words;
        self.keep(cx);
    }

    /// Tells observers the settings changed, and writes them to disk.
    fn keep(&self, cx: &mut Context<Self>) {
        cx.notify();
        let path = self.path.clone();
        let text = self.preferences.format() + &self.alert_words.format();
        cx.background_spawn(async move {
            if let Err(error) = std::fs::write(&path, text) {
                tracing::warn!(%error, "could not keep the notification settings");
            }
        })
        .detach();
    }

    /// Plays `tone`, so the user can hear it before choosing it.
    pub fn preview(&self, tone: Tone) {
        self.play(tone);
    }

    /// Plays the custom sound file, so the user can hear the file
    /// they just chose.
    pub fn preview_custom(&self) {
        self.play(Tone::default());
    }

    /// Whether natizap's window is the one the user is using.
    pub fn set_focused(&mut self, focused: bool) {
        self.quiet.focused = focused;
    }

    /// The chat on screen, by every address it is known under; empty when
    /// none is.
    pub fn set_open(&mut self, addresses: HashSet<ChatId>) {
        self.quiet.open = addresses;
    }

    /// Every address of every muted chat: silent, unless a
    /// message holds an alert word.
    pub fn set_muted(&mut self, addresses: HashSet<ChatId>) {
        self.quiet.muted = addresses;
    }

    /// Every address of every snoozed chat: always silent until it
    /// wakes, alert words included.
    pub fn set_snoozed(&mut self, addresses: HashSet<ChatId>) {
        self.quiet.snoozed = addresses;
    }

    /// Every address of every archived chat: silent, unless the user
    /// asked to hear mentions there.
    pub fn set_archived(&mut self, addresses: HashSet<ChatId>) {
        self.quiet.archived = addresses;
    }

    /// While Do Not Disturb holds, every address of every chat that gets
    /// through it; `None` while it does not.
    pub fn set_hushed(&mut self, allowed: Option<HashSet<ChatId>>) {
        self.quiet.hush = allowed;
    }

    /// Each chat's title, by every address it is known under.
    pub fn set_titles(&mut self, titles: HashMap<ChatId, SharedString>) {
        self.directory.titles = titles;
    }

    /// Everyone's names, by every address they are known under.
    pub fn set_names(&mut self, names: Arc<HashMap<ChatId, PersonName>>) {
        self.directory.names = names;
    }

    /// Every address of every locked chat: their notifications say only
    /// that a message arrived, not who sent it nor what it says.
    pub fn set_hidden(&mut self, addresses: HashSet<ChatId>) {
        self.directory.hidden = addresses;
    }

    /// Whether natizap is locked: while it is, no notification says who
    /// wrote or what.
    pub fn set_private(&mut self, private: bool) {
        self.directory.private = private;
    }

    /// The account this notifier speaks for, named in its popups
    /// while more than one account runs; `None` with one account.
    pub fn set_account(&mut self, account: Option<SharedString>) {
        self.directory.account = account;
    }

    /// Tells the user of a message in `chat` they asked to be reminded of,
    /// `summary` saying what it is: always, the window in use or not and
    /// the chat muted or not, since the user asked for it, and chiming
    /// as that kind of chat does.
    pub fn remind(&mut self, chat: &ChatId, summary: &str, cx: &mut Context<Self>) {
        let popup = self
            .directory
            .reminder(chat, summary, &self.preferences, &|text| cx.tr(text));
        cx.show_system_notification(responses::tagged(self.number, popup));
        let alert = if chat.is_group() {
            self.preferences.groups
        } else {
            self.preferences.messages
        };
        if alert.sound {
            self.play(alert.tone);
        }
    }

    /// Rings a task that fell due: through its chat when it came from
    /// one (so a hidden or locked chat stays hidden), else as a plain
    /// YAYAChats reminder.
    pub fn remind_task(&mut self, chat: Option<&ChatId>, summary: &str, cx: &mut Context<Self>) {
        if let Some(chat) = chat {
            self.remind(chat, summary, cx);
            return;
        }
        let popup = gpui::SystemNotification {
            // An empty tag: a click just opens the window, no chat.
            tag: "".into(),
            title: cx.tr("Task due").into(),
            body: if self.directory.private {
                cx.tr("A task you asked to be reminded of").into()
            } else {
                summary.to_owned().into()
            },
            actions: Vec::new(),
        };
        cx.show_system_notification(responses::tagged(self.number, popup));
        let alert = self.preferences.messages;
        if alert.sound {
            self.play(alert.tone);
        }
    }

    /// Announces a football goal: silent while focus mode is on or the
    /// system's notifications are turned off, and a private app shows no
    /// score, as it shows no message.
    pub fn goal(&mut self, summary: &str, sound: bool, cx: &mut Context<Self>) {
        if self.quiet.focused || !self.preferences.popups {
            return;
        }
        let popup = gpui::SystemNotification {
            tag: "football-goal".into(),
            title: "\u{26bd} Goal \u{b7} Football".into(),
            body: if self.directory.private {
                cx.tr("A goal in a match you follow").into()
            } else {
                summary.to_owned().into()
            },
            actions: Vec::new(),
        };
        cx.show_system_notification(responses::tagged(self.number, popup));
        let alert = self.preferences.messages;
        if alert.sound && sound {
            self.play(alert.tone);
        }
    }

    fn hear(&mut self, arrivals: &[Arrival], cx: &mut Context<Self>) {
        // A locked chat's alert words do not make it speak up, and
        // neither do any while YAYAChats itself is locked: the lock
        // outranks an alert word, as a snooze does.
        let me: Vec<ChatId> = self
            .protocol
            .read(cx)
            .me()
            .map(|me| {
                let mut mine = vec![me.phone];
                mine.extend(me.lid);
                mine
            })
            .unwrap_or_default();
        let arrivals: Vec<Arrival> = arrivals
            .iter()
            .cloned()
            .map(|mut arrival| {
                arrival.mentions_me = arrival.group
                    && (arrival.mentioned.iter().any(|id| me.contains(id))
                        || arrival
                            .quoted_sender
                            .as_ref()
                            .is_some_and(|sender| me.contains(sender)));
                if !self.directory.private && !self.directory.is_locked(&arrival.chat) {
                    arrival.alert = self.alert_words.found(&arrival.summary).map(str::to_owned);
                }
                arrival
            })
            .collect();
        let arrivals = arrivals.as_slice();
        // Why a message did or did not chime is otherwise invisible.
        for arrival in arrivals {
            tracing::debug!(
                chat = ?arrival.chat,
                group = arrival.group,
                offline = arrival.offline,
                alert = ?arrival.alert,
                focused = self.quiet.focused,
                silent = self
                    .quiet
                    .is_silent(arrival, self.preferences.archived_mentions),
                mentions_me = arrival.mentions_me,
                open = self.quiet.is_open(arrival),
                tone = ?self.quiet.tone_for(arrival, &self.preferences),
                popup = self.quiet.shows(arrival, &self.preferences),
                "message heard"
            );
        }
        self.notify(arrivals, cx);
        self.chime(arrivals);
    }

    /// Shows `arrivals` in the system's notifications, as far as they
    /// deserve it.
    fn notify(&mut self, arrivals: &[Arrival], cx: &mut Context<Self>) {
        // Queued-while-offline messages get one summary box, except a
        // breakthrough (alert word, or a muted/archived mention): that
        // one shows its own box, as it would live.
        let (offline, live): (Vec<&Arrival>, Vec<&Arrival>) = arrivals
            .iter()
            .filter(|arrival| self.quiet.shows(arrival, &self.preferences))
            .partition(|arrival| {
                arrival.offline
                    && !self
                        .quiet
                        .breaks_through(arrival, self.preferences.archived_mentions)
            });
        self.remember(&live, cx);
        for popup in self
            .directory
            .popups(&live, &self.preferences, &|text| cx.tr(text))
        {
            cx.show_system_notification(responses::tagged(self.number, popup));
        }
        let now = Instant::now();
        let told = self
            .told_away
            .is_some_and(|told| now.duration_since(told) < QUIET_AFTER_AWAY);
        if !offline.is_empty() && !told {
            self.told_away = Some(now);
            cx.show_system_notification(responses::tagged(
                self.number,
                popup::away(&|text| cx.tr(text)),
            ));
        }
    }

    /// Keeps the lines `arrivals` showed, for their chats' reply windows.
    fn remember(&mut self, arrivals: &[&Arrival], cx: &Context<Self>) {
        for arrival in arrivals {
            let (Some(chat), Some((title, line))) = (
                arrival.chat.first(),
                self.directory
                    .quoted(arrival, &self.preferences, &|text| cx.tr(text)),
            ) else {
                continue;
            };
            let (kept_title, lines) = self.recent.entry(chat.clone()).or_default();
            *kept_title = title;
            // A preview kept hidden quotes no line, as the
            // notification showed none.
            let Some(line) = line else {
                continue;
            };
            lines.push_back(line);
            if lines.len() > reply::KEPT_LINES {
                lines.pop_front();
            }
        }
    }

    /// Asks for the reply window of `chat`, with the lines its
    /// notifications showed.
    pub(crate) fn ask_reply(&mut self, chat: ChatId, cx: &mut Context<Self>) {
        let (title, lines) = self.recent.remove(&chat).unwrap_or_default();
        let title = if title.is_empty() {
            chat.phone_number()
                .unwrap_or_else(|| chat.as_str().to_owned())
        } else {
            title
        };
        cx.emit(ReplyRequested {
            chat,
            title: title.into(),
            lines: lines.into(),
        });
    }

    fn chime(&mut self, arrivals: &[Arrival]) {
        let Some(tone) = arrivals
            .iter()
            .find_map(|arrival| self.quiet.tone_for(arrival, &self.preferences))
        else {
            return;
        };
        let now = Instant::now();
        if self
            .chimed
            .is_some_and(|chimed| now.duration_since(chimed) < QUIET_AFTER_CHIME)
        {
            return;
        }
        self.chimed = Some(now);
        self.play(tone);
    }

    fn play(&self, tone: Tone) {
        // The user's own sound file chimes instead of the built-in
        // tone; a file that cannot be read falls back to the tone.
        if let Some(file) = self.preferences.custom_sound.clone() {
            let fallback = self
                .tones
                .iter()
                .find(|(drawn, _)| *drawn == tone)
                .map(|(_, samples)| Arc::clone(samples));
            let playing = std::thread::Builder::new()
                .name("natizap-chime".into())
                .spawn(move || {
                    let custom = sound_samples(&file, tone::RATE)
                        .map(|samples| {
                            samples
                                .into_iter()
                                .take(tone::RATE as usize * 10)
                                .collect::<Vec<f32>>()
                        })
                        .ok()
                        .filter(|samples| !samples.is_empty());
                    let samples: Arc<[f32]> = match custom {
                        Some(samples) => samples.into(),
                        None => {
                            tracing::warn!(
                                file = %file.display(),
                                "could not read the custom notification sound; using the tone"
                            );
                            match fallback {
                                Some(samples) => samples,
                                None => return,
                            }
                        }
                    };
                    match Clip::play(&samples, tone::RATE) {
                        Ok(clip) => {
                            std::thread::sleep(clip.length() + Duration::from_millis(150));
                        }
                        Err(error) => {
                            tracing::warn!(%error, "could not play the notification chime");
                        }
                    }
                });
            if let Err(error) = playing {
                tracing::warn!(%error, "could not start the notification chime");
            }
            return;
        }
        let Some(samples) = self
            .tones
            .iter()
            .find(|(drawn, _)| *drawn == tone)
            .map(|(_, samples)| Arc::clone(samples))
        else {
            return;
        };
        // A thread of its own: opening the sound card can take a moment,
        // and the card's stream must live until the tone has played.
        let playing = std::thread::Builder::new()
            .name("natizap-chime".into())
            .spawn(move || match Clip::play(&samples, tone::RATE) {
                Ok(clip) => std::thread::sleep(clip.length() + Duration::from_millis(150)),
                Err(error) => tracing::warn!(%error, "could not play the notification chime"),
            });
        if let Err(error) = playing {
            tracing::warn!(%error, "could not start the notification chime");
        }
    }
}
