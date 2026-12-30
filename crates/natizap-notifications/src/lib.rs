//! Notifications: a chime when a message arrives that the user is not
//! looking at, as the phone sounds for messages outside the open chat, a
//! system notification while natizap is in the background, and the
//! settings that choose when and how. A chat chosen in its profile
//! ([`Notifier::set_bubble`]) bubbles its new messages up as a
//! floating chat-head pill over the desktop while natizap is in
//! the background, instead of the ordinary popup.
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
mod floating;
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
use gpui::{
    Bounds, Context, Entity, EventEmitter, Pixels, Point, SharedString, Size, SystemNotification,
    Task, WindowBounds, WindowHandle, WindowKind, point, px, size,
};
use natizap_playback::{Clip, sound_samples};
use natizap_profiles::ProfilePictures;
use natizap_protocol::whatsapp_rust::prelude::EventKind;
use natizap_protocol::{ChatId, PersonName, Protocol};
use natizap_ui::Tr as _;

use crate::heard::{Arrival, Quiet, arrivals};
use crate::popup::Directory;

pub use alert_words::AlertWords;
pub use floating::BubbleLine;
pub use focus::{Allowed, Clock, Focus, FocusBadge, FocusSettings, Lasting, Schedule};
pub use i18n::PT_BR;
pub use keys::{ToggleDoNotDisturb, hotkeys};
pub use preferences::{Alert, PopupStyle, Preferences, Preview};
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

/// A button pressed on a "user joined" scheduled-call
/// notification (fix435), posted by the call desk, not a
/// notifier: every account hears it and only the desk
/// holding that notice acts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinedNoticeAction {
    pub user: ChatId,
    pub action: Option<String>,
}

/// The user clicked a system notification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationOpened {
    /// The chat it was about; `None` for one about several chats.
    pub chat: Option<ChatId>,
}

/// A bubble circle was pressed: its mini chat card opens beside
/// the circles and wants its transcript.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BubbleCardRequested {
    /// The chat whose card opened.
    pub chat: ChatId,
    /// What it is called.
    pub title: String,
}

/// Words were sent from a bubble's mini card composer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BubbleCardSent {
    /// The chat they are for.
    pub chat: ChatId,
    /// What was typed.
    pub text: String,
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
    /// The floating cards now showing, oldest first, and the window
    /// they stack in; both empty while none shows.
    cards: VecDeque<floating::Card>,
    /// Each chat's unread count by every address, from the chat
    /// list: the bubble badge's truth, focused or not.
    unread: HashMap<ChatId, u32>,
    /// The bubble whose mini chat card stands open beside the
    /// circles, Zeus style; none while every bubble is folded.
    open_card: Option<floating::BubbleCard>,
    /// Account/group pictures for bubble heads, once the binary
    /// hands them over.
    pictures: Option<Entity<ProfilePictures>>,
    card_seq: u64,
    float_window: Option<WindowHandle<floating::FloatView>>,
    bubble_window: Option<WindowHandle<floating::FloatView>>,
    bubble_anchor: Option<(f32, f32)>,
    /// Where the floating stack rests while it shows: its left
    /// edge and its bottom edge. The bottom is the anchor -- cards
    /// arriving grow the stack upward from it and cards going let
    /// it shrink back to it, so it never sinks under the taskbar.
    /// Empty while no card shows.
    /// Height the floating azkar pill now takes at the corner
    /// (fix264: it grows with long text), plus its gap: the
    /// default lane rests above it. Zero while no pill shows.
    azkar_lane: f32,
    _card_tasks: HashMap<u64, Task<()>>,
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

/// `chat` and every address it is known under, each once: a
/// choice kept for a chat alone is kept under all of them, so
/// it matches however WhatsApp names the chat when a message
/// arrives, and however its row is named when its menu opens.
fn every_address(chat: &ChatId, addresses: &[ChatId]) -> Vec<ChatId> {
    let mut every: Vec<ChatId> = Vec::new();
    for address in addresses.iter().chain([chat]) {
        if !every.contains(address) {
            every.push(address.clone());
        }
    }
    every
}

impl EventEmitter<NotificationOpened> for Notifier {}
impl EventEmitter<JoinedNoticeAction> for Notifier {}
impl EventEmitter<NotificationMarkedRead> for Notifier {}
impl EventEmitter<ReplyRequested> for Notifier {}
impl EventEmitter<BubbleCardRequested> for Notifier {}
impl EventEmitter<BubbleCardSent> for Notifier {}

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
                notifier.sync_bubble_heads(cx);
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
            cards: VecDeque::new(),
            unread: HashMap::new(),
            open_card: None,
            pictures: None,
            card_seq: 0,
            float_window: None,
            bubble_window: None,
            bubble_anchor: None,
            azkar_lane: 0.0,
            _card_tasks: HashMap::new(),
            _tasks: [hearing, loading],
        }
    }

    /// The floating azkar pill now takes `lane` pixels at the
    /// corner (its height and gap), or none at zero (fix264):
    /// the default stack lane moves above it, and back down
    /// when it goes. A dragged place is the user's and stays.
    pub fn set_azkar_lane(&mut self, lane: f32, cx: &mut Context<Self>) {
        if (self.azkar_lane - lane).abs() < 0.5 {
            return;
        }
        self.azkar_lane = lane;
        if self.float_window.is_some() {
            self.show_stack(false, cx);
        }
    }

    /// How natizap notifies.
    #[must_use]
    pub fn preferences(&self) -> Preferences {
        self.preferences.clone()
    }

    /// Changes how natizap notifies, and keeps the change on disk.
    pub fn set_preferences(&mut self, preferences: Preferences, cx: &mut Context<Self>) {
        let mut preferences = preferences;
        preferences.popups = preferences.popup_style != PopupStyle::Off;
        if self.preferences == preferences {
            return;
        }
        // Moving switched, or the dragged place reset: the stack
        // rests where the new choice says, not where it was.
        if self.preferences.float_movable != preferences.float_movable
            || self.preferences.float_place != preferences.float_place
        {
            self.bubble_anchor = None;
        }
        self.preferences = preferences;
        if self.preferences.popup_style != PopupStyle::Floating {
            // Ordinary cards go with the style that made them;
            // a chosen chat's bubble is its own choice and stays
            // until it expires or is dismissed.
            self.cards.retain(|card| card.bubble);
            if self.cards.is_empty() {
                self.close_float(cx);
            } else {
                self.show_float(cx);
            }
        } else if self.float_window.is_some() {
            self.show_float(cx);
        }
        self.sync_bubble_heads(cx);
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

    /// Chooses whether new messages in `chat` bubble up as a
    /// floating chat-head pill over the desktop while natizap
    /// is in the background, instead of the ordinary popup.
    /// `addresses` is every address the chat is known under, so
    /// a choice kept under another of them is lifted too. Kept
    /// locally in the notification settings, like a hidden
    /// preview; the phone knows nothing of it.
    pub fn set_bubble(
        &mut self,
        chat: &ChatId,
        addresses: &[ChatId],
        on: bool,
        cx: &mut Context<Self>,
    ) {
        let mut preferences = self.preferences.clone();
        preferences
            .bubble_chats
            .retain(|kept| kept != chat && !addresses.contains(kept));
        if on {
            preferences.bubble_chats.push(chat.clone());
        }
        self.set_preferences(preferences, cx);
    }

    /// Turns `chat`'s notification sound off, or back on: its
    /// notifications still show, it just never chimes.
    /// `addresses` is every address the chat is known under, so a
    /// silencing kept under another of them is lifted too. Local
    /// to this computer; the phone knows nothing of it.
    pub fn set_sound_off(
        &mut self,
        chat: &ChatId,
        addresses: &[ChatId],
        off: bool,
        cx: &mut Context<Self>,
    ) {
        let mut preferences = self.preferences.clone();
        preferences
            .sound_off
            .retain(|kept| kept != chat && !addresses.contains(kept));
        if off {
            // Every address is kept, not `chat` alone: a message
            // may arrive under the chat's other address with
            // nothing beside it, and the silencing must match
            // that arrival too, across a restart and before the
            // chat list has expanded anything.
            for address in std::iter::once(chat).chain(addresses) {
                if !preferences.sound_off.contains(address) {
                    preferences.sound_off.push(address.clone());
                }
            }
        }
        self.set_preferences(preferences, cx);
    }

    /// Chooses the tone `chat` alone chimes with, or puts it back
    /// to its kind's tone with `None`. Either way a sound file
    /// chosen for the chat is lifted, so Default clears it too.
    /// Choosing a tone turns the chat's sound back on. Local to
    /// this computer.
    pub fn set_chat_tone(
        &mut self,
        chat: &ChatId,
        addresses: &[ChatId],
        tone: Option<Tone>,
        cx: &mut Context<Self>,
    ) {
        let mut preferences = self.preferences.clone();
        preferences
            .chat_tones
            .retain(|(kept, _)| kept != chat && !addresses.contains(kept));
        preferences
            .chat_tone_files
            .retain(|(kept, _)| kept != chat && !addresses.contains(kept));
        if let Some(tone) = tone {
            // Kept under the chat and every address it goes by
            // (its LID and its phone number alike), not the row's
            // id alone: an arrival names the chat by whichever
            // address WhatsApp used, and a choice kept under only
            // the other one never matched it, so the chat chimed
            // with its kind's tone and its menu ticked nothing
            // once the row was known by the twin address (fix393).
            for address in every_address(chat, addresses) {
                preferences.chat_tones.push((address, tone));
            }
            preferences
                .sound_off
                .retain(|kept| kept != chat && !addresses.contains(kept));
        }
        self.set_preferences(preferences, cx);
        // Heard at once, as a browsed file is: choosing a tone
        // in silence left no way to tell the choice had landed
        // until the next message arrived (fix393).
        if let Some(tone) = tone {
            self.preview(tone);
        }
    }

    /// Chooses the sound file `chat` alone chimes with, lifting
    /// any built-in tone chosen for it, and plays the file once
    /// so the user hears what they picked. Choosing a file turns
    /// the chat's sound back on, as choosing a tone does. A file
    /// that later cannot be read falls back to the chat kind's
    /// tone when it chimes. Local to this computer.
    pub fn set_chat_tone_file(
        &mut self,
        chat: &ChatId,
        addresses: &[ChatId],
        file: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let mut preferences = self.preferences.clone();
        preferences
            .chat_tones
            .retain(|(kept, _)| kept != chat && !addresses.contains(kept));
        preferences
            .chat_tone_files
            .retain(|(kept, _)| kept != chat && !addresses.contains(kept));
        preferences
            .sound_off
            .retain(|kept| kept != chat && !addresses.contains(kept));
        // Under every address, as a chosen tone is, so an
        // arrival under the twin address chimes with the file
        // and the menu names it whichever address the row
        // carries (fix393).
        for address in every_address(chat, addresses) {
            preferences.chat_tone_files.push((address, file.clone()));
        }
        self.set_preferences(preferences, cx);
        self.preview_file(&file);
    }

    /// Whether new messages in the chat at `addresses` bubble
    /// up over the desktop while natizap is in the background.
    #[must_use]
    pub fn bubbles(&self, addresses: &[ChatId]) -> bool {
        self.preferences.bubbles(addresses)
    }

    /// Hands over the account/group pictures bubble heads draw,
    /// and keeps heads' pictures current as they arrive.
    pub fn set_pictures(&mut self, pictures: Entity<ProfilePictures>, cx: &mut Context<Self>) {
        cx.observe(&pictures, |notifier, _, cx| notifier.sync_bubble_heads(cx))
            .detach();
        self.pictures = Some(pictures);
        self.sync_bubble_heads(cx);
    }

    /// Standing bubble heads follow the enabled chats at once:
    /// enabling shows the round head immediately and it stays
    /// while enabled, message or not; disabling, locking the
    /// chat, or locking the app takes it down.
    fn sync_bubble_heads(&mut self, cx: &mut Context<Self>) {
        let wanted: Vec<ChatId> = if self.directory.private {
            Vec::new()
        } else {
            self.preferences
                .bubble_chats
                .iter()
                .filter(|chat| !self.directory.is_locked(std::slice::from_ref(chat)))
                .cloned()
                .collect()
        };
        let before = self.cards.len();
        self.cards
            .retain(|card| !card.bubble || card.chat.as_ref().is_some_and(|c| wanted.contains(c)));
        let mut changed = self.cards.len() != before;
        for chat in &wanted {
            let title = self
                .directory
                .titles
                .get(chat)
                .map(|title| title.to_string())
                .unwrap_or_else(|| {
                    chat.phone_number()
                        .unwrap_or_else(|| chat.as_str().to_owned())
                });
            let picture = self.pictures.clone().and_then(|pictures| {
                pictures.update(cx, |pictures, cx| pictures.picture(chat, cx))
            });
            let unread = if self
                .open_card
                .as_ref()
                .is_some_and(|open| &open.chat == chat)
            {
                0
            } else {
                self.unread.get(chat).copied().unwrap_or(0)
            };
            if let Some(head) = self
                .cards
                .iter_mut()
                .find(|card| card.bubble && card.chat.as_ref() == Some(chat))
            {
                if head.unread != unread {
                    head.unread = unread;
                    changed = true;
                }
                if head.title != title {
                    head.title = title;
                    changed = true;
                }
                if picture.is_some() && head.picture != picture {
                    head.picture = picture;
                    changed = true;
                }
            } else {
                self.card_seq += 1;
                let seq = self.card_seq;
                let mut head = floating::Card::head(seq, chat.clone(), title, picture);
                head.unread = unread;
                self.cards.push_back(head);
                changed = true;
            }
        }
        if let Some(open) = &self.open_card
            && !wanted.contains(&open.chat)
        {
            self.open_card = None;
            changed = true;
        }
        if changed {
            self.show_float(cx);
        }
    }

    /// The transcript for the open mini card, read by the binary
    /// from the message store; ignored where another card (or
    /// none) stands open by the time it arrives.
    /// Every address the open mini card's chat may arrive
    /// under, from its chat-list row: the live append matches
    /// any, as the history fill reads all. Without this an
    /// arrival under the LID/phone twin was silently dropped
    /// until close/reopen (fix335).
    pub fn set_bubble_addresses(&mut self, chat: &ChatId, addresses: Vec<ChatId>) {
        if let Some(open) = &mut self.open_card
            && &open.chat == chat
            && !addresses.is_empty()
        {
            open.addresses = addresses;
        }
    }

    pub fn set_bubble_card(
        &mut self,
        chat: &ChatId,
        lines: Vec<BubbleLine>,
        cx: &mut Context<Self>,
    ) {
        if let Some(open) = &mut self.open_card
            && &open.chat == chat
        {
            // Merge, never replace blind: a message appended
            // live while the history read was in flight (or the
            // composer's own line) must not vanish under it.
            let fetched: Vec<Option<String>> =
                lines.iter().map(|line| line.id.clone()).collect();
            let mut merged = lines;
            for kept in open.lines.drain(..) {
                let known = kept
                    .id
                    .as_ref()
                    .is_some_and(|id| fetched.contains(&Some(id.clone())));
                if !known {
                    merged.push(kept);
                }
            }
            merged.sort_by_key(|line| line.id.is_none());
            if merged.len() > 50 {
                merged.drain(..merged.len() - 50);
            }
            open.lines = merged;
            self.show_float(cx);
            cx.notify();
        }
    }

    /// Words from the mini card's composer: shown in its
    /// transcript at once, and handed to the binary to send and
    /// file like any sent message.
    pub(crate) fn bubble_send(&mut self, text: String, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open_card else {
            return;
        };
        let chat = open.chat.clone();
        open.lines.push(BubbleLine {
            id: None,
            author: None,
            text: text.clone(),
            from_me: true,
            time: String::new(),
            image: None,
            sound: None,
        });
        if open.lines.len() > 50 {
            open.lines.remove(0);
        }
        cx.emit(BubbleCardSent { chat, text });
        self.show_float(cx);
        cx.notify();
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
        self.play(tone, None);
    }

    /// Plays the custom sound file, so the user can hear the file
    /// they just chose.
    pub fn preview_custom(&self) {
        self.play(Tone::default(), self.preferences.custom_sound.clone());
    }

    /// Plays `file`, so the user can hear the sound they just
    /// chose for one chat; a file that cannot be read sounds the
    /// default tone instead, as it will when the chat chimes.
    pub fn preview_file(&self, file: &std::path::Path) {
        self.play(Tone::default(), Some(file.to_path_buf()));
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

    /// Every address of every chat whose sound is off, expanded
    /// through the chat list: a choice kept under one address
    /// (by an older version, or before the other was known)
    /// still silences a message arriving under the other alone.
    pub fn set_sound_off_addresses(&mut self, addresses: HashSet<ChatId>) {
        self.quiet.sound_off = addresses;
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
    pub fn set_titles(&mut self, titles: HashMap<ChatId, SharedString>, cx: &mut Context<Self>) {
        self.directory.titles = titles;
        self.sync_bubble_heads(cx);
    }

    /// Each chat's unread count by every address it is known
    /// under, so a bubble badge shows the chat list's count --
    /// already-unread on enabling, arrivals while focused, and
    /// reading in the main window clearing it alike.
    pub fn set_unread(&mut self, unread: HashMap<ChatId, u32>, cx: &mut Context<Self>) {
        if self.unread == unread {
            return;
        }
        self.unread = unread;
        self.sync_bubble_heads(cx);
    }

    /// Everyone's names, by every address they are known under.
    pub fn set_names(&mut self, names: Arc<HashMap<ChatId, PersonName>>) {
        self.directory.names = names;
    }

    /// Every address of every locked chat: their notifications say only
    /// that a message arrived, not who sent it nor what it says.
    pub fn set_hidden(&mut self, addresses: HashSet<ChatId>, cx: &mut Context<Self>) {
        self.directory.hidden = addresses;
        self.sync_bubble_heads(cx);
    }

    /// Whether natizap is locked: while it is, no notification says who
    /// wrote or what.
    pub fn set_private(&mut self, private: bool, cx: &mut Context<Self>) {
        self.directory.private = private;
        self.sync_bubble_heads(cx);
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
        self.deliver(popup, None, cx);
        let alert = if chat.is_group() {
            self.preferences.groups
        } else {
            self.preferences.messages
        };
        if alert.sound {
            self.play(alert.tone, self.preferences.custom_sound.clone());
        }
    }

    /// Rings a scheduled call at its start (fix403): the
    /// reminder banner, locked chats and a locked app unnamed
    /// as reminders are, but the chime respects mute, snooze,
    /// sound-off and Do Not Disturb -- the Join prompt in the
    /// window is the part that must not be missed.
    pub fn remind_scheduled(&mut self, chat: &ChatId, summary: &str, cx: &mut Context<Self>) {
        let popup = self
            .directory
            .reminder(chat, summary, &self.preferences, &|text| cx.tr(text));
        self.deliver(popup, None, cx);
        let hushed = self
            .quiet
            .hush
            .as_ref()
            .is_some_and(|allowed| !allowed.contains(chat));
        if hushed
            || self.quiet.muted.contains(chat)
            || self.quiet.snoozed.contains(chat)
            || self.quiet.sound_off.contains(chat)
        {
            return;
        }
        let alert = if chat.is_group() {
            self.preferences.groups
        } else {
            self.preferences.messages
        };
        if alert.sound {
            self.play(alert.tone, self.preferences.custom_sound.clone());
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
        self.deliver(popup, None, cx);
        let alert = self.preferences.messages;
        if alert.sound {
            self.play(alert.tone, self.preferences.custom_sound.clone());
        }
    }

    /// Announces a football goal: silent while focus mode is on or the
    /// system's notifications are turned off, and a private app shows no
    /// score, as it shows no message.
    pub fn goal(&mut self, summary: &str, sound: bool, cx: &mut Context<Self>) {
        if self.quiet.focused || self.preferences.popup_style == PopupStyle::Off {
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
        self.deliver(popup, None, cx);
        let alert = self.preferences.messages;
        if alert.sound && sound {
            self.play(alert.tone, self.preferences.custom_sound.clone());
        }
    }

    /// Shows `popup` where the user chose popups to show: YAYAChats'
    /// floating cards instead of the system's toast, the system's
    /// notifications as before, or nowhere. Never both.
    fn deliver(
        &mut self,
        popup: SystemNotification,
        thumbnail: Option<Option<Arc<[u8]>>>,
        cx: &mut Context<Self>,
    ) {
        match self.preferences.popup_style {
            PopupStyle::Off => {}
            PopupStyle::System => {
                cx.show_system_notification(responses::tagged(self.number, popup));
            }
            PopupStyle::Floating => self.float(popup, thumbnail, false, cx),
        }
    }

    /// Stacks `popup` as a floating card: a chat's newer card takes
    /// its older one's place, the stack holds the newest few, and
    /// each card goes by itself after a few seconds. The window is
    /// opened for the first card and removed with the last; nothing
    /// polls and nothing stays resident between notifications.
    fn float(
        &mut self,
        popup: SystemNotification,
        thumbnail: Option<Option<Arc<[u8]>>>,
        bubble: bool,
        cx: &mut Context<Self>,
    ) {
        if bubble {
            // A message for a standing head: badge and preview
            // update, the head itself stays while enabled.
            self.sync_bubble_heads(cx);
            if let Some(head) = self
                .cards
                .iter_mut()
                .find(|card| card.bubble && card.tag == popup.tag.as_ref())
            {
                head.title = popup.title.to_string();
                head.body = popup.body.to_string();
                // Badge count comes from the chat list via
                // set_unread, not counted here: arrivals while
                // focused, batches and @lid aliases all track.
            }
            self.show_float(cx);
            cx.notify();
            return;
        }
        self.card_seq += 1;
        let card = floating::Card::of(self.card_seq, &popup, thumbnail, bubble);
        let seq = card.seq;
        self.cards
            .retain(|kept| kept.bubble || kept.tag != card.tag);
        self.cards.push_back(card);
        while self.cards.iter().filter(|card| !card.bubble).count() > floating::MOST_CARDS {
            if let Some(at) = self.cards.iter().position(|card| !card.bubble) {
                self.cards.remove(at);
            } else {
                break;
            }
        }
        self.show_float(cx);
        let expiry = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(8)).await;
            let _ = this.update(cx, |notifier, cx| notifier.float_expire(seq, cx));
        });
        self._card_tasks.insert(seq, expiry);
        cx.notify();
    }

    fn float_expire(&mut self, seq: u64, cx: &mut Context<Self>) {
        tracing::info!(
            seq,
            cards = self.cards.len(),
            "floating notification expired"
        );
        self._card_tasks.remove(&seq);
        let before = self.cards.len();
        self.cards.retain(|card| card.seq != seq);
        if self.cards.len() != before {
            self.show_float(cx);
            cx.notify();
        }
    }

    /// The cards now showing, for the floating window to draw.
    pub(crate) fn float_cards(&self) -> Vec<floating::Card> {
        self.cards.iter().cloned().collect()
    }

    /// A press on the card `seq`: its event raised, and the card
    /// taken down, as a system notification goes when answered.
    pub(crate) fn float_act(
        &mut self,
        seq: u64,
        action: floating::CardAction,
        cx: &mut Context<Self>,
    ) {
        if action == floating::CardAction::CloseCard {
            self.open_card = None;
            self.show_float(cx);
            cx.notify();
            return;
        }
        let Some(card) = self.cards.iter().find(|card| card.seq == seq).cloned() else {
            return;
        };
        self._card_tasks.remove(&seq);
        if card.bubble {
            match action {
                floating::CardAction::Open => {
                    // Zeus: pressing the circle opens its mini
                    // chat card beside the column; pressing it
                    // again folds the card back into the circle.
                    let chat = card.chat.clone().unwrap_or_else(|| ChatId::new(&card.tag));
                    if self
                        .open_card
                        .as_ref()
                        .is_some_and(|open| open.chat == chat)
                    {
                        self.open_card = None;
                    } else {
                        self.open_card = Some(floating::BubbleCard {
                            addresses: vec![chat.clone()],
                            chat: chat.clone(),
                            title: card.title.clone(),
                            picture: card.picture.clone(),
                            lines: Vec::new(),
                        });
                        if let Some(head) = self.cards.iter_mut().find(|kept| kept.seq == seq) {
                            head.unread = 0;
                        }
                        cx.emit(BubbleCardRequested {
                            chat,
                            title: card.title.clone(),
                        });
                    }
                    self.show_float(cx);
                }
                // The close outside the circle turns this chat's
                // bubble off; the switch unticks with it.
                floating::CardAction::Dismiss => {
                    if self
                        .open_card
                        .as_ref()
                        .is_some_and(|open| Some(&open.chat) == card.chat.as_ref())
                    {
                        self.open_card = None;
                    }
                    if let Some(chat) = &card.chat {
                        let chat = chat.clone();
                        self.set_bubble(&chat, std::slice::from_ref(&chat), false, cx);
                    }
                }
                _ => {}
            }
            cx.notify();
            return;
        }
        floating::raise(self, &card, action, cx);
        self.cards.retain(|kept| kept.seq != seq);
        self.show_float(cx);
        cx.notify();
    }

    /// Bubble column dragged: store canonical closed-column
    /// place (left,bottom), Zeus Placement.column. Notifications
    /// are fixed and never dragged/follow bubbles.
    pub(crate) fn float_moved(&mut self, place: (f32, f32), bubbles: bool) {
        if !bubbles || !self.preferences.float_movable {
            return;
        }
        let heads: Vec<_> = self.cards.iter().filter(|c| c.bubble).cloned().collect();
        let height = floating::stack_height(&heads, self.open_card.is_some());
        let offset = if self.open_card.is_some() {
            floating::MINI_WIDTH + floating::MINI_GAP
        } else {
            0.0
        };
        let anchor = (place.0 + offset, place.1 + height);
        self.bubble_anchor = Some(anchor);
        self.preferences.bubble_place = Some(anchor);
    }

    pub(crate) fn float_place_kept(&mut self, bubbles: bool, cx: &mut Context<Self>) {
        if bubbles && self.preferences.float_movable {
            self.show_stack(true, cx);
            self.keep(cx);
        }
    }

    fn show_float(&mut self, cx: &mut Context<Self>) {
        self.show_stack(false, cx);
        self.show_stack(true, cx);
    }

    fn show_stack(&mut self, bubbles: bool, cx: &mut Context<Self>) {
        let cards: Vec<_> = self
            .cards
            .iter()
            .filter(|c| c.bubble == bubbles)
            .cloned()
            .collect();
        let open = if bubbles {
            self.open_card.clone()
        } else {
            None
        };
        if cards.is_empty() && open.is_none() {
            self.close_stack(bubbles, cx);
            return;
        }
        let mini_open = open.is_some();
        let stack = size(
            px(floating::stack_width(&cards, mini_open)),
            px(floating::stack_height(&cards, mini_open)),
        );
        let origin = self.stack_origin(bubbles, &cards, stack, cx);
        let movable = bubbles && self.preferences.float_movable;
        let existing = if bubbles {
            self.bubble_window
        } else {
            self.float_window
        };
        if let Some(window) = existing {
            cx.defer(move |cx| {
                natizap_ui::window_update!(window, cx, |view, window, cx| {
                    view.set_cards(cards, open, movable, window, cx);
                    // Mid-drag the hand owns the origin: a stack
                    // refresh must not snap it back (fix335).
                    if !view.armed {
                        window.set_bounds(Bounds::new(origin, stack));
                    }
                    window.refresh();
                });
            });
            return;
        }
        let mut options = gpui::WindowOptions {
            window_bounds: None,
            titlebar: Some(natizap_ui::titlebar_options("YAYAChats notifications")),
            app_id: Some("natizap".into()),
            window_decorations: Some(gpui::WindowDecorations::Client),
            window_background: if cfg!(target_os = "macos") {
                gpui::WindowBackgroundAppearance::Opaque
            } else {
                gpui::WindowBackgroundAppearance::Transparent
            },
            window_min_size: Some(size(
                px(floating::BUBBLE_WIDTH),
                px(floating::BUBBLE_HEIGHT),
            )),
            ..Default::default()
        };
        options.kind = WindowKind::PopUp;
        options.focus = false;
        options.is_resizable = false;
        options.is_minimizable = false;
        options.window_bounds = Some(WindowBounds::Windowed(Bounds::new(origin, stack)));
        let notifier = cx.weak_entity();
        match cx.open_window(options, |window, cx| {
            cx.new(|cx| {
                floating::FloatView::new(notifier, cards, open, movable, bubbles, window, cx)
            })
        }) {
            Ok(window) => {
                if bubbles {
                    self.bubble_window = Some(window);
                } else {
                    self.float_window = Some(window);
                }
            }
            Err(error) => {
                tracing::error!(?error, bubbles, "could not open floating window");
                self.cards.retain(|c| c.bubble != bubbles);
                if bubbles {
                    self.open_card = None;
                }
            }
        }
    }

    fn stack_origin(
        &mut self,
        bubbles: bool,
        cards: &[floating::Card],
        stack: Size<Pixels>,
        cx: &gpui::App,
    ) -> Point<Pixels> {
        let width = f32::from(stack.width);
        let height = f32::from(stack.height);
        let corner = 24.0;
        let (left, bottom) = if bubbles {
            let column_h = floating::stack_height(cards, false);
            let anchor = self
                .bubble_anchor
                .or(self.preferences.bubble_place)
                .unwrap_or_else(|| {
                    cx.primary_display()
                        .map_or((corner, corner + column_h), |d| {
                            let area = d.visible_bounds();
                            (
                                f32::from(area.right()) - floating::BUBBLE_WIDTH - corner,
                                f32::from(area.top()) + 96.0 + column_h,
                            )
                        })
                });
            self.bubble_anchor = Some(anchor);
            let offset = if self.open_card.is_some() {
                floating::MINI_WIDTH + floating::MINI_GAP
            } else {
                0.0
            };
            (anchor.0 - offset, anchor.1)
        } else {
            // Fixed place: bottom-right above azkar lane.
            cx.primary_display().map_or((corner, corner + height), |d| {
                let area = d.visible_bounds();
                (
                    f32::from(area.right()) - width - corner,
                    f32::from(area.bottom()) - corner - self.azkar_lane - self.number as f32 * 12.0,
                )
            })
        };
        let wanted = Bounds::new(point(px(left), px(bottom - height)), stack);
        let area = cx
            .displays()
            .iter()
            .map(|d| d.visible_bounds())
            .find(|a| wanted.intersects(a))
            .or_else(|| cx.primary_display().map(|d| d.visible_bounds()))
            .map(|a| {
                (
                    f32::from(a.left()),
                    f32::from(a.top()),
                    f32::from(a.right()),
                    f32::from(a.bottom()),
                )
            });
        // Clamp this showing only; never write back anchor/place,
        // so closing mini returns circles exact (Zeus).
        let (left, bottom) = floating::resting_place(left, bottom, width, height, area);
        point(px(left), px(bottom - height))
    }

    fn close_float(&mut self, cx: &mut Context<Self>) {
        self.close_stack(false, cx);
        self.close_stack(true, cx);
    }

    fn close_stack(&mut self, bubbles: bool, cx: &mut Context<Self>) {
        let window = if bubbles {
            self.bubble_window.take()
        } else {
            self.float_window.take()
        };
        let Some(window) = window else {
            return;
        };
        cx.defer(move |cx| {
            natizap_ui::window_update!(window, cx, |_, window, _| window.remove_window());
        });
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
        // A chosen chat's live message in the background bubbles
        // up as a chat-head pill instead of the ordinary popup,
        // whatever the popup style says -- but never while the
        // app or that chat is locked: the named bubble stays
        // down and the nameless popup below stands, so a lock
        // leaks neither name nor preview through a bubble.
        // The open mini card is a live transcript, not a
        // notification: every arrival for its chat lands in it
        // at once -- main window focused or not, muted or not,
        // own messages from the phone included, aliases matched
        // -- instead of waiting for a close/reopen snapshot.
        // The notification gates below still decide chime/popup.
        if let Some(open) = &mut self.open_card
            && !self.directory.private
            && !self.directory.is_locked(std::slice::from_ref(&open.chat))
        {
            let addresses = open.addresses.clone();
            let mut appended = 0usize;
            for arrival in arrivals.iter().filter(|arrival| {
                arrival
                    .chat
                    .iter()
                    .any(|id| addresses.iter().any(|known| known.as_str() == id.as_str()))
            }) {
                if open
                    .lines
                    .iter()
                    .any(|line| line.id.as_deref() == Some(arrival.id.as_str()))
                {
                    continue;
                }
                appended += 1;
                open.lines.push(BubbleLine {
                    id: Some(arrival.id.clone()),
                    author: (arrival.group && !arrival.from_me)
                        .then(|| self.directory.author_name(arrival, &|text| cx.tr(text))),
                    text: self.directory.named(&arrival.summary),
                    from_me: arrival.from_me,
                    time: chrono::DateTime::from_timestamp(arrival.sent_at, 0)
                        .map(|at| {
                            at.with_timezone(&chrono::Local)
                                .format("%H:%M")
                                .to_string()
                        })
                        .unwrap_or_default(),
                    image: None,
                    sound: None,
                });
            }
            if open.lines.len() > 50 {
                open.lines.drain(..open.lines.len() - 50);
            }
            if appended > 0 {
                natizap_ui::log_note(&format!(
                "bubble card live append: {appended} line(s)"
            ));
            }
            self.show_float(cx);
            cx.notify();
        }
        let (bubbles, rest): (Vec<&Arrival>, Vec<&Arrival>) =
            arrivals.iter().partition(|arrival| {
                self.quiet.bubbles(arrival, &self.preferences)
                    && !self.directory.private
                    && !self.directory.is_locked(&arrival.chat)
            });
        // Queued-while-offline messages get one summary box, except a
        // breakthrough (alert word, or a muted/archived mention): that
        // one shows its own box, as it would live.
        let (offline, live): (Vec<&Arrival>, Vec<&Arrival>) = rest
            .into_iter()
            .filter(|arrival| self.quiet.shows(arrival, &self.preferences))
            .partition(|arrival| {
                arrival.offline
                    && !self
                        .quiet
                        .breaks_through(arrival, self.preferences.archived_mentions)
            });
        self.remember(&live, cx);
        // Each chat's newest arrival carries its card's photo
        // preview, gated as its words are; a locked chat's popup
        // is the nameless one, whose tag matches no chat here.
        let mut thumbnails: HashMap<String, Option<Option<Arc<[u8]>>>> = HashMap::new();
        for arrival in live.iter().chain(bubbles.iter()) {
            if let Some(chat) = arrival.chat.first() {
                thumbnails.insert(
                    chat.as_str().to_owned(),
                    self.directory.thumbnail(arrival, &self.preferences),
                );
            }
        }
        for popup in self
            .directory
            .popups(&live, &self.preferences, &|text| cx.tr(text))
        {
            let thumbnail = thumbnails.remove(popup.tag.as_ref()).flatten();
            self.deliver(popup, thumbnail, cx);
        }
        // The bubbles themselves: the same words the popup would
        // carry -- preview choices and a hidden preview alike --
        // drawn as pills in the floating stack, taking no
        // focus, gone by themselves in eight seconds, a press
        // opening the chat and the close dismissing the pill.
        for popup in self
            .directory
            .popups(&bubbles, &self.preferences, &|text| cx.tr(text))
        {
            let thumbnail = thumbnails.remove(popup.tag.as_ref()).flatten();
            self.float(popup, thumbnail, true, cx);
        }
        let now = Instant::now();
        let told = self
            .told_away
            .is_some_and(|told| now.duration_since(told) < QUIET_AFTER_AWAY);
        if !offline.is_empty() && !told {
            self.told_away = Some(now);
            self.deliver(popup::away(&|text| cx.tr(text)), None, cx);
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
        let Some((arrival, tone)) = arrivals.iter().find_map(|arrival| {
            self.quiet
                .tone_for(arrival, &self.preferences)
                .map(|tone| (arrival, tone))
        }) else {
            return;
        };
        // A sound chosen for this chat alone is the sound asked
        // for: its own file first, a built-in tone with no file
        // over it, and only a chat with neither hears the custom
        // sound file chosen for every chat.
        let file = match self.preferences.chat_tone_file(&arrival.chat) {
            Some(file) => Some(file.clone()),
            None if self.preferences.chat_tone(&arrival.chat).is_some() => None,
            None => self.preferences.custom_sound.clone(),
        };
        let now = Instant::now();
        if self
            .chimed
            .is_some_and(|chimed| now.duration_since(chimed) < QUIET_AFTER_CHIME)
        {
            return;
        }
        self.chimed = Some(now);
        self.play(tone, file);
    }

    fn play(&self, tone: Tone, file: Option<PathBuf>) {
        // The user's own sound file chimes instead of the built-in
        // tone; a file that cannot be read falls back to the tone.
        if let Some(file) = file {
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
