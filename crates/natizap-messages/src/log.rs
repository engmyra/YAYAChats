use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::Mutex;

use gpui::{App, AppContext as _, Context, Entity, EventEmitter, SharedString, Task};
use natizap_ocr::TextModels;
use natizap_protocol::whatsapp_rust::prelude::Event;
use natizap_protocol::whatsapp_rust::types::events::EventKind;
use natizap_protocol::{
    Anchor, ChatId, ContentKind, Forward, PersonName, Protocol, Received, Typing, Unread,
};
use natizap_speech::SpeechModel;

use crate::items::{Item, Members, Summary};
use crate::library::Library;
use crate::media::{Fetch, PosterJob};
use crate::message::{Message, MessageChange};
use crate::overview::{self, ChatOverview};
use crate::store::{MessageStore, QuickReply, Reminder, Scheduled};
use crate::sync::Sync;
use crate::text_search::{Case, Kind};

mod actions;
mod backlog;
pub(crate) use backlog::Seen;
pub(crate) mod calls;
mod downloads;
mod folder;
mod gifs;
mod held;
mod jobs;
mod members;
mod older;
use held::Held;
use older::Older;
pub(crate) use older::{Blank, Earlier};
mod pane;
mod photos;
pub(crate) use photos::PhotoReading;
use photos::Photos;
mod prefs;
mod quick;
pub use pane::Pane;
use pane::Thread;
mod records;
mod reminders;
pub use reminders::ReminderDue;
use reminders::Reminders;
mod transcribe;
mod translate;
pub(crate) use transcribe::Transcript;
use translate::Translating;
pub(crate) use translate::Translation;
mod scheduled;
use scheduled::Schedule;
mod sending;
mod storage;
mod summing;
mod typing;
mod uploads;
mod view_once;
mod worker;

pub use backlog::StoredStatus;
pub(crate) use downloads::Download;
use downloads::{Background, Failed, Running, Then};
use jobs::Jobs;
pub(crate) use jobs::{DownloadJob, DownloadState};
pub(crate) use members::Mentionable;
use prefs::ChatPrefs;
pub(crate) use prefs::{
    AUTO_SIZE_LIMIT, AutoAge, AutoDownload, Backdrop, SmartTemplate, SpeechLanguage,
    TranslateTarget,
};
pub use records::MessageRecord;
pub(crate) use typing::Typer;
pub use typing::TypingLook;

/// How many of a chat's newest messages a conversation shows.
const SHOWN_MESSAGES: usize = 400;

/// The chat to show, as the chat list knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenChat {
    /// The address to send to.
    pub id: ChatId,
    /// A business WhatsApp vouches for, shown with a seal.
    pub verified: bool,
    /// Every address the chat's messages may be filed under, `id` included.
    pub addresses: Vec<ChatId>,
    /// Name to show in the header.
    pub title: SharedString,
    /// Unread messages to acknowledge when it opens.
    pub unread: u32,
    /// Notifications silenced.
    pub muted: bool,
    /// Locked on this computer: it cannot be exported.
    pub locked: bool,
    /// When its latest known message was sent, Unix seconds: the
    /// anchor an empty chat's history request counts back from.
    pub last_at: Option<i64>,
    /// The latest known message's id, when the chat list knows it:
    /// the on-demand anchor. An empty id is a message the phone
    /// does not know, and it answers nothing.
    pub last_id: Option<String>,
    /// Whether this account sent that message.
    pub last_from_me: bool,
}

/// This computer sent a message, so other views can reflect it right away.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageSent {
    /// The chat it went to.
    pub chat: ChatId,
    /// What it was: text, a photo, a sticker…
    pub kind: ContentKind,
    /// Its text or caption; empty when it has none.
    pub text: String,
    /// When, in Unix seconds.
    pub sent_at: i64,
}

pub(super) enum Input {
    Event(Arc<Event>),
    Open(Pane, OpenChat),
    Close(Pane),
    /// Read the open chat again, to fetch what it shows anew.
    Refresh,
    /// Show a pane's chat back to messages sent at this Unix second.
    Reach(Pane, i64),
    /// Show a pane's chat further back than it does.
    Older(Pane),
    Apply(Box<MessageChange>),
    /// What the open group says about its members.
    Members(ChatId, Members),
    /// What people are called.
    Names(Arc<HashMap<ChatId, PersonName>>),
    /// Something kept beside the messages, touching none.
    Aside(Aside),
}

/// What the store keeps beside the messages.
pub(super) enum Aside {
    /// What was written in a chat and not sent, by the chat's address;
    /// `None` forgets it.
    Draft(String, Option<String>),
    /// A message to send later, kept until it goes.
    Schedule(Scheduled),
    /// A message sent or given up, by id.
    Unschedule(String),
    /// A quick reply saved under a word; `None` forgets the word.
    QuickReply(String, Option<String>),
    /// What a voice note says, by its message id.
    Transcript(String, String),
    /// A message translated: its id, the language translated into, the
    /// language it was in when told, and the translation.
    Translation(String, String, Option<String>, String),
    /// A message to be reminded of, kept until it rings.
    Remind(Reminder),
    /// A reminder rung or given up, by its message's id.
    Unremind(String),
}

/// Inputs waiting for the worker, in two lanes. Control inputs (a
/// chat opened, closed, refreshed) must never wait behind the bulk
/// lane: after a relink, history sync floods it with thousands of
/// events, and an opened chat queued behind them stood on "Loading
/// messages…" until the flood drained. The worker always empties
/// the control lane first and checks it between slices of bulk work.
#[derive(Default)]
pub(super) struct Queues {
    pub(super) control: VecDeque<Input>,
    /// History-sync chunks: the phone's answer to an opened empty
    /// chat waits in this lane, ahead of routine bulk events
    /// (receipts above all), which once buried it behind hundreds
    /// of inputs while the chat stood empty.
    pub(super) history: VecDeque<Input>,
    pub(super) bulk: VecDeque<Input>,
    /// Inputs the worker has handled this run, and changes it has
    /// expanded but not yet stored: the diagnostics' progress, so
    /// a backlog can be told from a stall.
    pub(super) handled: u64,
    pub(super) pending_changes: usize,
    /// Which worker generation owns the lanes; a watchdog restart
    /// bumps it and the old worker, if it ever wakes, stands down.
    pub(super) epoch: u64,
    /// When the worker last proved it is moving.
    pub(super) heartbeat: Option<std::time::Instant>,
}

impl std::fmt::Debug for Queues {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Queues")
            .field("control", &self.control.len())
            .field("history", &self.history.len())
            .field("bulk", &self.bulk.len())
            .finish()
    }
}

pub(super) type SharedQueues = Arc<Mutex<Queues>>;

/// A handle for filing inputs from background work.
pub(super) type InputSender = (SharedQueues, async_channel::Sender<()>);

pub(super) fn enqueue_to(sender: &InputSender, input: Input) {
    enqueue(&sender.0, &sender.1, input);
}

impl Input {
    fn control(&self) -> bool {
        matches!(
            self,
            Input::Open(..)
                | Input::Close(_)
                | Input::Refresh
                | Input::Reach(..)
                | Input::Older(_)
                | Input::Members(..)
                | Input::Names(_)
        )
    }

    fn history(&self) -> bool {
        matches!(
            self,
            Input::Event(event)
                if matches!(
                    **event,
                    Event::HistorySync(_)
                )
        )
    }
}

/// Files `input` in its lane and wakes the worker.
pub(super) fn enqueue(queues: &SharedQueues, wake: &async_channel::Sender<()>, input: Input) {
    {
        let mut queues = queues
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if input.control() {
            queues.control.push_back(input);
        } else if input.history() {
            queues.history.push_back(input);
        } else {
            queues.bulk.push_back(input);
        }
    }
    let _ = wake.try_send(());
}

impl From<MessageChange> for Input {
    fn from(change: MessageChange) -> Self {
        Self::Apply(Box::new(change))
    }
}

enum Output {
    Thread {
        chat: ChatId,
        items: Arc<[Item]>,
        fetch: Vec<Fetch>,
        posters: Vec<PosterJob>,
        pinned: Option<Pinned>,
        /// Where the messages before these are.
        older: Older,
    },
    Unread {
        chat: ChatId,
        messages: Vec<Unread>,
    },
    /// The phone is asked for messages of a chat again: those on screen
    /// filed without their media, or those before the oldest shown.
    Resend {
        chat: ChatId,
        before: Anchor,
        count: u8,
    },
}

/// Every message natizap has, and the one conversation on screen.
///
/// Stores history and live messages off the UI thread, keeps the open chat's
/// rows current, and sends messages. Notifies observers when the open chat
/// changes or its rows do.
#[derive(Debug)]
pub struct MessageLog {
    protocol: Entity<Protocol>,
    queues: SharedQueues,
    wake: async_channel::Sender<()>,
    /// The chat each pane shows, and what is known of it.
    threads: HashMap<Pane, Thread>,
    sent_count: u64,
    media_dir: PathBuf,
    /// The account's folder in the chosen download folder, named by
    /// its phone number; nothing until the number is known.
    account_folder: Option<String>,
    /// Where the maps of shared places are kept.
    maps_dir: Arc<Path>,
    store_path: PathBuf,
    /// Attachments being downloaded, by message id, with what to do with
    /// each once it lands.
    fetching: HashMap<String, Vec<Then>>,
    /// Videos whose still is being taken, by message id.
    posters: HashSet<String>,
    /// Downloads and stills that failed, by message id: kept out of the
    /// above until the connection comes back, then tried again.
    failed: Failed,
    /// Attachments downloaded without being asked for, a few at a time.
    background: Background,
    /// How much of each attachment downloading arrived, and its size, by
    /// message id.
    receiving: HashMap<String, (Received, u64)>,
    /// The downloads under way, by message id: dropping one stops it.
    running: HashMap<String, Running>,
    /// Attachments whose download the user stopped: they wait to be asked
    /// for again instead of downloading in the background.
    stopped: HashSet<String>,
    /// Every download job the Downloads page shows.
    jobs: Jobs,
    /// What people are called, by address.
    names: Arc<HashMap<ChatId, PersonName>>,
    /// Every chat's automatic download rule, by address.
    chat_rules: Arc<HashMap<ChatId, ChatDownloadRule>>,
    /// The app-wide hold on automatic downloads in archived chats.
    archived_hold: Entity<crate::hold::ArchivedHold>,
    /// When this log opened, in Unix seconds: the "new messages only"
    /// age window counts from here.
    opened_at: i64,
    /// How the conversation shows who is typing.
    prefs: ChatPrefs,
    /// The chat settings file.
    settings_path: PathBuf,
    /// Who is typing or recording, in every chat.
    typing: Typing,
    /// Messages waiting to go out later.
    schedule: Schedule,
    /// Messages the user asked to be reminded of.
    reminders: Reminders,
    /// Texts saved under a short word.
    quick_replies: Vec<QuickReply>,
    /// A message waiting a moment before it goes, to be taken back.
    held: Option<Held>,
    /// The speech model voice notes are transcribed with.
    speech: SpeechModel,
    /// What voice notes say, by message id.
    transcripts: Arc<HashMap<String, Transcript>>,
    /// Photos read, so a search finds them by their words.
    photos: Photos,
    /// Messages translated, and the models translating them.
    translating: Translating,
    _tasks: [Task<()>; 8],
}

impl EventEmitter<MessageSent> for MessageLog {}
impl EventEmitter<SoundReady> for MessageLog {}
impl EventEmitter<ForwardRequested> for MessageLog {}
impl EventEmitter<ReminderDue> for MessageLog {}

/// The open chat's pinned message, as the bar over the messages shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pinned {
    pub(crate) id: SharedString,
    pub(crate) text: Summary,
}

/// The user wants to forward messages: the app asks which chats to send
/// them to, then hands them to [`MessageLog::forward`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForwardRequested {
    /// The messages, in the order they go out.
    messages: Vec<Forwarded>,
}

impl ForwardRequested {
    /// The caption the user may edit before sending: a single media
    /// message's, empty when it has none. Text messages and several at
    /// once keep theirs as they are.
    #[must_use]
    pub fn caption(&self) -> Option<String> {
        let [only] = self.messages.as_slice() else {
            return None;
        };
        only.forward
            .media
            .as_ref()
            .map(|_| only.forward.text.clone().unwrap_or_default())
    }

    /// This request with its caption replaced by `caption`; an empty one
    /// removes it. `None` leaves the request as it was.
    #[must_use]
    pub fn with_caption(mut self, caption: Option<String>) -> Self {
        if let Some(caption) = caption {
            if let [only] = self.messages.as_mut_slice() {
                let caption = caption.trim().to_owned();
                only.forward.text = (!caption.is_empty()).then_some(caption);
            }
        }
        self
    }
}

/// One chat's automatic download rule, as the chat list knows it: the
/// chat's own switch (`None` follows the account setting) and whether
/// it is archived.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ChatDownloadRule {
    /// The chat's own switch.
    pub auto: Option<bool>,
    /// Whether the chat is archived.
    pub archived: bool,
}

/// One message to forward.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Forwarded {
    /// What to send again.
    pub(crate) forward: Forward,
    /// The file on disk, so forwarded copies show it at once.
    pub(crate) file: Option<PathBuf>,
}

/// A voice note or audio file asked to play finished downloading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SoundReady {
    pub(crate) message_id: String,
    pub(crate) file: PathBuf,
}

impl MessageLog {
    /// Follows `protocol`'s message events, storing messages at `store_path`
    /// and downloaded attachments in `media_dir`; the speech model voice
    /// notes are transcribed with, and the models photos are read with, go
    /// in `models_dir`.
    pub fn new(
        protocol: Entity<Protocol>,
        store_path: PathBuf,
        media_dir: PathBuf,
        settings_path: PathBuf,
        models_dir: &Path,
        archived_hold: Entity<crate::hold::ArchivedHold>,
        own_phone: Option<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        let queues: SharedQueues = Arc::default();
        let (wake_tx, wake) = async_channel::unbounded();
        let (outputs_tx, outputs) = async_channel::unbounded();

        let events = protocol.read(cx).subscribe(&Sync::events());
        let forward_queues = Arc::clone(&queues);
        let forward_wake = wake_tx.clone();
        let forward = cx.background_spawn(async move {
            while let Ok(event) = events.recv().await {
                enqueue(&forward_queues, &forward_wake, Input::Event(event));
            }
        });
        let account = protocol.read(cx).account();
        let ringing = protocol.read(cx).ringing();
        // The store worker runs on a thread of its own, never the
        // shared background pool: it does blocking database work,
        // and a pool full of other blocking work starved it while
        // the queues grew and every chat stood empty.
        worker::spawn(
            store_path.clone(),
            Arc::clone(&queues),
            wake,
            outputs_tx,
            account,
            ringing,
        );
        let presence = protocol.read(cx).subscribe(&[
            EventKind::Presence,
            EventKind::ChatPresence,
            EventKind::Messages,
        ]);
        let seen = cx.spawn(async move |this, cx| {
            while let Ok(event) = presence.recv().await {
                let followed = this.update(cx, |log, cx| {
                    // Every chat's typing is kept, for a chat opened while
                    // someone types in it.
                    let typed = log.typing.hear(&event);
                    let mut seen = false;
                    for thread in log.threads.values_mut() {
                        seen |= thread.seen.follow(&event, &thread.open.addresses);
                    }
                    if typed || seen {
                        cx.notify();
                    }
                });
                if followed.is_err() {
                    break;
                }
            }
        });
        let retry = Self::retry_when_connected(&protocol, cx);
        let apply = cx.spawn(async move |this, cx| {
            while let Ok(output) = outputs.recv().await {
                if this.update(cx, |log, cx| log.receive(output, cx)).is_err() {
                    break;
                }
            }
        });

        let scheduler = Self::run_schedule(store_path.clone(), cx);
        let quick = Self::load_quick_replies(store_path.clone(), cx);
        let transcribed = Self::load_transcripts(store_path.clone(), cx);
        let translated = Self::load_translations(store_path.clone(), cx);
        let mut log = Self {
            protocol,
            queues,
            wake: wake_tx,
            threads: HashMap::new(),
            sent_count: 0,
            maps_dir: media_dir.join("maps").into(),
            media_dir,
            account_folder: own_phone.as_deref().and_then(folder::account_folder_name),
            store_path,
            fetching: HashMap::new(),
            posters: HashSet::new(),
            failed: Failed::default(),
            background: Background::default(),
            receiving: HashMap::new(),
            running: HashMap::new(),
            stopped: HashSet::new(),
            jobs: Jobs::default(),
            names: Arc::default(),
            chat_rules: Arc::default(),
            archived_hold,
            opened_at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| i64::try_from(since.as_secs()).unwrap_or(0)),
            prefs: ChatPrefs::read(&settings_path),
            settings_path,
            typing: Typing::default(),
            schedule: Schedule::default(),
            reminders: Reminders::default(),
            quick_replies: Vec::new(),
            held: None,
            speech: SpeechModel::in_dir(models_dir),
            transcripts: Arc::default(),
            photos: Photos::new(TextModels::in_dir(models_dir)),
            translating: Translating::new(models_dir),
            _tasks: [
                forward,
                apply,
                seen,
                retry,
                scheduler,
                quick,
                transcribed,
                translated,
            ],
        };
        log.resume_reading_photos(cx);
        log
    }

    /// Attachments fail while the connection is down, and natizap shows
    /// chats before it is up: they are tried again once it is.
    fn retry_when_connected(protocol: &Entity<Protocol>, cx: &mut Context<Self>) -> Task<()> {
        let connects = protocol.read(cx).subscribe(&[EventKind::Connected]);
        cx.spawn(async move |this, cx| {
            while connects.recv().await.is_ok() {
                let reconnected = this.update(cx, |log, cx| {
                    log.refresh_own_phone(cx);
                    log.retry_blank(cx);
                    log.retry_failed(cx);
                    log.schedule_online(cx);
                });
                if reconnected.is_err() {
                    break;
                }
            }
        })
    }

    /// Forgets the messages filed under `addresses`, as the user cleared
    /// their chat (starred ones stay) or deleted it.
    pub fn forget(&self, addresses: &[ChatId], deleted: bool) {
        for chat in addresses {
            self.send_input(Input::from(MessageChange::Forgotten {
                chat: chat.clone(),
                keep_starred: !deleted,
            }));
        }
    }

    /// The media and starred messages of a chat filed under `addresses`,
    /// read off the UI thread.
    pub fn overview(&self, addresses: Vec<ChatId>, cx: &App) -> Task<ChatOverview> {
        let path = self.store_path.clone();
        cx.background_spawn(async move { overview::read(&path, &addresses) })
    }

    /// When each sender in the chat filed under `addresses` last
    /// wrote, from the history on this computer only, read off the UI
    /// thread: a group's inactive members are read from this.
    pub fn last_active(&self, addresses: Vec<ChatId>, cx: &App) -> Task<HashMap<ChatId, i64>> {
        let path = self.store_path.clone();
        cx.background_spawn(async move { overview::read_last_active(&path, &addresses) })
    }

    /// Everything `addresses`' chat shared: media, docs and links. Read off
    /// the UI thread.
    pub(crate) fn library(&self, addresses: Vec<ChatId>, cx: &App) -> Task<Library> {
        let (path, media_dir) = (self.store_path.clone(), self.media_dir.clone());
        cx.background_spawn(async move { Library::read(&path, &media_dir, &addresses) })
    }

    /// Everything every chat shared, newest first, at most `limit`
    /// messages, the chats filed under `excluded` left out: the
    /// all-chats media browser's read. Off the UI thread.
    pub fn all_library(&self, excluded: Vec<ChatId>, limit: usize, cx: &App) -> Task<Library> {
        let (path, media_dir) = (self.store_path.clone(), self.media_dir.clone());
        cx.background_spawn(async move { Library::read_all(&path, &media_dir, &excluded, limit) })
    }

    /// The messages holding `query`, newest first, at most `limit`: in
    /// `chats` when given, else in every chat. Read off the UI thread.
    pub(crate) fn search(
        &self,
        chats: Option<Vec<ChatId>>,
        query: String,
        case: Case,
        kind: Kind,
        limit: usize,
        cx: &App,
    ) -> Task<Vec<Message>> {
        let path = self.store_path.clone();
        cx.background_spawn(async move {
            let found = MessageStore::open_reading(&path)
                .and_then(|store| store.search(chats.as_deref(), &query, case, kind, limit));
            found.unwrap_or_else(|error| {
                tracing::warn!(%error, "could not search the messages");
                Vec::new()
            })
        })
    }

    /// Names people by `names`, by address, where their messages do not:
    /// the address book's names, and those people chose that older
    /// messages lack.
    pub fn set_names(&mut self, names: Arc<HashMap<ChatId, PersonName>>, cx: &mut Context<Self>) {
        self.names = Arc::clone(&names);
        self.send_input(Input::Names(names));
        cx.notify();
    }

    /// Every chat's automatic download rule, by address, from the chat
    /// list.
    pub fn set_chat_rules(
        &mut self,
        rules: Arc<HashMap<ChatId, ChatDownloadRule>>,
        cx: &mut Context<Self>,
    ) {
        self.chat_rules = rules;
        cx.notify();
    }

    /// Whether `fetch`, shown in `chat`, starts downloading on its own:
    /// never over the size limit or older than the age window; a chat
    /// set to Always starts, Never waits, and one following the account
    /// setting starts only while that setting (and its kind) allows it
    /// and the archived hold does not veto it. A press is not asked
    /// here: it always downloads.
    fn starts_on_its_own(&self, chat: &ChatId, fetch: &Fetch, cx: &App) -> bool {
        if fetch.media.size.is_some_and(|size| size > AUTO_SIZE_LIMIT) {
            return false;
        }
        let taken = self.prefs.auto_download;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| i64::try_from(since.as_secs()).unwrap_or(0));
        if !taken.age.takes(fetch.sent_at, now, self.opened_at) {
            return false;
        }
        let rule = self
            .chat_rules
            .get(chat)
            .or_else(|| self.chat_rules.get(&fetch.origin.chat))
            .copied()
            .unwrap_or_default();
        match rule.auto {
            Some(true) => true,
            Some(false) => false,
            None => taken.takes(fetch.kind) && !(rule.archived && self.archived_hold.read(cx).on()),
        }
    }

    pub(super) fn input_sender(&self) -> InputSender {
        (Arc::clone(&self.queues), self.wake.clone())
    }

    fn send_input(&self, input: Input) {
        enqueue(&self.queues, &self.wake, input);
    }

    /// How many inputs wait in each lane: the loading card's
    /// diagnostic when a chat does not load.
    pub(super) fn queue_lengths(&self) -> (usize, usize, usize, u64, usize) {
        let queues = self
            .queues
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        (
            queues.control.len(),
            queues.history.len(),
            queues.bulk.len(),
            queues.handled,
            queues.pending_changes,
        )
    }

    /// The folder the message store lives in, for the loading
    /// card's "open the data folder" button.
    pub(crate) fn store_dir(&self) -> PathBuf {
        self.store_path
            .parent()
            .map_or_else(|| self.store_path.clone(), Path::to_path_buf)
    }

    fn receive(&mut self, output: Output, cx: &mut Context<Self>) {
        match output {
            Output::Thread {
                chat,
                items,
                fetch,
                posters,
                pinned,
                older,
            } => {
                let mut shown = false;
                for thread in self.threads_of(&chat) {
                    thread.items = Arc::clone(&items);
                    thread.pinned.clone_from(&pinned);
                    thread.older = older;
                    thread.loaded = true;
                    thread.settle_going_back();
                    shown = true;
                }
                // Nothing kept here at all (a group whose history
                // never synced, say): ask the phone on our own once,
                // rather than leave the chat standing blank.
                if items.is_empty() && older == Older::OnPhone {
                    let panes: Vec<Pane> = self
                        .threads
                        .iter_mut()
                        .filter(|(_, thread)| {
                            thread.open.id == chat
                                && thread.auto_asked == 0
                                && thread.going_back.is_none()
                        })
                        .map(|(pane, thread)| {
                            thread.auto_asked = 1;
                            *pane
                        })
                        .collect();
                    for pane in panes {
                        self.go_back(pane, cx);
                    }
                }
                if shown {
                    let starting: Vec<Fetch> = fetch
                        .into_iter()
                        .filter(|fetch| self.starts_on_its_own(&chat, fetch, cx))
                        .collect();
                    for fetch in starting {
                        self.fetch(fetch, Then::Keep, cx);
                    }
                    for job in posters {
                        // A still taken from a file already here is
                        // local work; the sharper preview is a download,
                        // and follows the same rules as the file itself.
                        let network =
                            matches!(job.source, crate::media::PosterSource::HdThumbnail(_));
                        if !network || self.starts_on_its_own(&chat, &job.fetch, cx) {
                            self.make_poster(job, cx);
                        }
                    }
                    cx.notify();
                }
            }
            Output::Resend {
                chat,
                before,
                count,
            } => {
                tracing::info!(
                    chat = chat.as_str(),
                    count,
                    "asking the phone for a chat's messages"
                );
                let asking = self
                    .protocol
                    .read(cx)
                    .resend_history(&chat, &before, count, cx);
                cx.spawn(async move |log, cx| {
                    if let Err(error) = asking.await {
                        tracing::warn!(%error, "could not ask for the chat's history again");
                        let _ = log.update(cx, |log, cx| log.phone_refused(&chat, cx));
                    }
                })
                .detach();
            }
            Output::Unread { chat, messages } => {
                let marking = self.protocol.read(cx).mark_read(&chat, messages, cx);
                cx.background_spawn(async move {
                    if let Err(error) = marking.await {
                        tracing::warn!(%error, "could not mark messages as read");
                    }
                })
                .detach();
            }
        }
    }
}

impl MessageLog {
    /// The folder the maps of shared places are kept in.
    pub(crate) fn maps_dir(&self) -> &Arc<Path> {
        &self.maps_dir
    }
}
