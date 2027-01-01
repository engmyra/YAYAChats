use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{App, AppContext as _, Context, Entity, EventEmitter, SharedString, Task};
use natizap_ocr::TextModels;
use natizap_protocol::whatsapp_rust::prelude::Event;
use natizap_protocol::whatsapp_rust::types::events::EventKind;
use natizap_protocol::{
    Anchor, ChatId, ContentKind, Forward, HistoryText, PersonName, Protocol, Received, Typing,
    Unread,
};
use natizap_speech::SpeechModel;

use crate::items::{Item, Members, Summary, keeping_sending};
use crate::library::{GlobalPage, Library, LibraryQuery};
use crate::media::{Fetch, PosterJob};
use crate::message::{Message, MessageChange};
use crate::overview::{self, ChatOverview};
use crate::store::{MessageStore, QuickReply, Reminder, Scheduled};
use crate::sync::Sync;
use crate::text_search::{Case, Kind};

mod actions;
mod backfill;
mod backlog;
pub(crate) use backlog::{Reactor, Seen};
pub(crate) mod calls;
pub(crate) mod date_filter;
pub(crate) mod downloads;
mod folder;
mod gifs;
mod held;
mod jobs;
mod media_index;
mod members;
mod older;
use held::Held;
pub(crate) use older::Earlier;
use older::Older;
mod pane;
mod photo_drafts;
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
pub(crate) use translate::{TranslateFailure, Translation};
mod scheduled;
use scheduled::Schedule;
mod sending;
pub(crate) use sending::chat_kind;
mod storage;
mod summing;
mod typing;
mod uploads;
mod view_once;
mod worker;

use backfill::Backfill;
pub use backlog::StoredStatus;
pub(crate) use date_filter::DateFilter;
pub(crate) use downloads::Download;
use downloads::{Background, Failed, Running, Then};
pub(crate) use folder::{MoveProgress, MoveReport, MoveState};
use jobs::Jobs;
pub(crate) use jobs::{DownloadJob, DownloadState};
pub(crate) use members::Mentionable;
use prefs::ChatPrefs;
pub(crate) use prefs::{
    AUTO_SIZE_LIMIT, AutoAge, AutoDownload, Backdrop, MediaStorage, SmartTemplate, SpeechLanguage,
    TranslateTarget,
};
pub use records::MessageRecord;
pub(crate) use typing::Typer;
pub use typing::TypingLook;

use worker::sync;

/// How many of a chat's newest messages a conversation shows first:
/// kept small so opening a chat paints at once; scrolling up pages
/// in the same count again from the store.
const SHOWN_MESSAGES: usize = 120;

/// How many of a chat's newest messages the first paint of an
/// opening chat reads: a screenful and a little above it, so the
/// rows are on screen before the full window is read behind them.
const FIRST_PAINT_MESSAGES: usize = 24;

/// How many chats' rows are kept ready to paint the moment the
/// chat is opened again, most recently shown first.
const CACHED_CHATS: usize = 4;

/// Rows a recent-kept chat holds: two shown windows. Paging
/// back or going to an old message can grow the open chat to
/// thousands of rows; keeping all of them (previews included)
/// for four chats held that RAM after leaving. Reopening
/// paints these at once and the worker re-reads the rest.
const CACHED_ROWS: usize = SHOWN_MESSAGES * 2;

/// How many more chats keep only their newest rows ready, previews
/// stripped, so opening beyond the full cache still paints at once
/// without holding twelve full windows in RAM (fix169's lesson).
const LIGHT_CACHED_CHATS: usize = 24;

/// Rows a light-kept chat holds: a screenful and a little above it.
const LIGHT_ROWS: usize = 16;

/// A chat's rows as last read, kept so reopening it paints at
/// once instead of over a blank pane while
/// the worker reads the store again. The worker still re-reads
/// on every open and replaces these rows when it answers.
#[derive(Debug)]
pub(super) struct CachedThread {
    pub(super) items: Arc<[Item]>,
    pub(super) pinned: Vec<Pinned>,
    pub(super) older: Older,
}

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
    /// When the chat's latest message was sent, in Unix seconds, as the
    /// chat list knows it: the anchor a chat with nothing kept here is
    /// filled back from, just after that message, not from now.
    pub last_at: Option<i64>,
    /// The latest message's id and direction, for the exact anchor.
    pub last_id: Option<String>,
    pub last_from_me: bool,
    /// The latest message's raw kind/text/author (fix560),
    /// carried so a preview whose bubble is missing from
    /// the store can be rebuilt and recovered on opening.
    pub last_kind: Option<ContentKind>,
    pub last_text: Option<String>,
    pub last_author: Option<String>,
    pub last_author_id: Option<ChatId>,
    pub last_deleted: bool,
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
    /// Its local id until WhatsApp accepts it: the chat-list
    /// preview carries it so acceptance can move that exact
    /// preview from the clock to Sent (fix347).
    pub local_id: String,
}

/// WhatsApp accepted a message this computer sent: the
/// chat-list preview named by `local_id` moves from the
/// clock to Sent even when no receipt or echo ever comes
/// (a group with only this account in it, fix347).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageAccepted {
    pub chat: ChatId,
    pub local_id: String,
    pub id: String,
}

/// A message was deleted for everyone from this computer
/// (fix535): when it heads its chat, the chat-list preview
/// becomes the deleted line instead of the removed text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageDeleted {
    pub chat: ChatId,
    pub id: String,
}

/// The download root or the account folder inside it changed, so
/// what keeps files there too (the favorite stickers) can follow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadFolderChanged {
    /// The root downloads go into now, chosen or default.
    pub root: Option<PathBuf>,
    /// This account's folder inside it, once its number is known.
    pub account: Option<String>,
}

/// Whether who is typing or recording shows, changed in settings:
/// the chat list, in its own crate, follows it from here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TypingIndicatorsChanged(pub bool);

/// A file, voice note or video note could not be prepared to send, with
/// the real reason, so the view can show it instead of dropping it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendFailed {
    /// Why preparing it failed.
    pub reason: String,
}

enum Input {
    Event(Arc<Event>),
    Open(Pane, OpenChat, Option<DateFilter>),
    /// Read a hovered chat's newest rows into the light cache, so
    /// clicking it paints at once. Bulk lane: never delays an open.
    Prefetch(OpenChat),
    /// A pane's chat shows only this date filter's days from now
    /// on (`None` resets it to the whole chat).
    DateFilter(Pane, Option<DateFilter>),
    Close(Pane),
    /// Read the open chat again, to fetch what it shows anew.
    Refresh,
    /// Show a pane's chat back to messages sent at this Unix second.
    Reach(Pane, i64),
    /// Show a pane's chat further back than it does.
    Older(Pane),
    /// Recover a pane's chat's missing messages: ask the phone
    /// for the recent page and keep paging back `pages` pages,
    /// whatever was already asked this launch. A nonzero third
    /// value is a Unix-second floor (fix563 today sync): paging
    /// stops at the first page reaching before it, and older
    /// messages in that page are not filed. A floor of -1 is
    /// the entire chat (fix565): page back to its first
    /// message, this chat only, adding only what is new.
    Recover(Pane, u32, i64),
    Apply(Box<MessageChange>),
    /// Many changes filed in the bulk lane, in slices with the
    /// control lane drained between them: index relinks and
    /// rebuilt bubbles after a restore, which nobody waits on
    /// and which must never queue ahead of a chat opening,
    /// one transaction each or as one blocking whole.
    ApplyBatch(Vec<MessageChange>),
    /// What the open group says about its members.
    Members(ChatId, Members),
    /// What people are called.
    Names(Arc<HashMap<ChatId, PersonName>>),
    /// Acknowledge a chat's newest messages as read, for a chat marked
    /// read from the list and never opened.
    Acknowledge(ChatId, Arc<[ChatId]>, Option<String>),
    /// Something kept beside the messages, touching none.
    Aside(Aside),
}

/// What the store keeps beside the messages.
enum Aside {
    /// What was written in a chat and not sent, by the chat's address;
    /// `None` forgets it.
    Draft(String, Option<(String, i64)>),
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

/// Which lane an [`Input`] travels in. The worker always empties
/// `Control` before `History`, and `History` before `Bulk`, so a live
/// message or a click never queues behind a sync backlog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Lane {
    /// The user's own actions and live messages.
    Control,
    /// History sync chunks from the phone.
    History,
    /// Receipts, stars and the rest: nobody is waiting on them.
    Bulk,
}

impl Input {
    fn lane(&self) -> Lane {
        match self {
            Input::Prefetch(_) => Lane::Bulk,
            Input::Event(event) => match &**event {
                Event::HistorySync(_) => Lane::History,
                Event::Messages(_)
                | Event::LoggedOut(_)
                | Event::PairSuccess(_)
                | Event::ServerAck(_)
                | Event::Connected(_) => Lane::Control,
                _ => Lane::Bulk,
            },
            // A landed/relinked file is bookkeeping nobody waits
            // on: thousands of index relinks after a restore must
            // never queue ahead of opening a chat.
            Input::Apply(change) if matches!(&**change, MessageChange::MediaSaved { .. }) => {
                Lane::Bulk
            }
            Input::ApplyBatch(_) => Lane::Bulk,
            _ => Lane::Control,
        }
    }
}

/// The three lanes into the message worker. `History` and `Bulk` are
/// bounded: when they fill, the forwarder that receives protocol
/// events waits instead of queueing a startup flood without limit, so
/// the dump is capped where it is received, not after it has already
/// piled up in memory. `Control` is unbounded: it carries the user's
/// actions and live messages, which must never be refused.
#[derive(Debug, Clone)]
pub(super) struct Inputs {
    control: async_channel::Sender<Input>,
    history: async_channel::Sender<Input>,
    bulk: async_channel::Sender<Input>,
}

/// How many history chunks may wait for the worker. Each chunk can
/// hold thousands of messages, so this stays small.
pub(super) const HISTORY_QUEUE: usize = 16;
/// How many bulk events may wait for the worker.
pub(super) const BULK_QUEUE: usize = 128;

impl Inputs {
    fn sender(&self, lane: Lane) -> &async_channel::Sender<Input> {
        match lane {
            Lane::Control => &self.control,
            Lane::History => &self.history,
            Lane::Bulk => &self.bulk,
        }
    }

    /// Queues `input` in its lane without waiting. A full bounded lane
    /// drops it with an error in the log rather than blocking the UI.
    fn try_send(&self, input: Input) -> bool {
        if self.sender(input.lane()).try_send(input).is_err() {
            tracing::error!("message worker lane full or stopped");
            return false;
        }
        true
    }

    /// Queues `input` in its lane, waiting while a bounded lane is
    /// full: the backpressure that caps a sync flood at the receiver.
    async fn send(&self, input: Input) -> Result<(), async_channel::SendError<Input>> {
        self.sender(input.lane()).send(input).await
    }
}

/// The receiving ends of the three lanes, as the worker holds them.
pub(super) struct Lanes {
    pub(super) control: async_channel::Receiver<Input>,
    pub(super) history: async_channel::Receiver<Input>,
    pub(super) bulk: async_channel::Receiver<Input>,
}

impl From<MessageChange> for Input {
    fn from(change: MessageChange) -> Self {
        Self::Apply(Box::new(change))
    }
}

enum Output {
    /// A hovered chat's newest rows, for the light cache only:
    /// nothing is shown, downloaded or acknowledged from these.
    Prefetched {
        chat: ChatId,
        items: Arc<[Item]>,
        pinned: Vec<Pinned>,
        older: Older,
    },
    /// Attachments in messages that just arrived live, in any chat,
    /// open or not: the automatic-download rules decide whether
    /// each starts now in the background or waits for a press.
    ArrivedMedia(Vec<Fetch>),
    /// A history chunk was filed: old media it brought starts
    /// downloading in the background once the sync settles,
    /// under the automatic-download rules.
    HistoryFiled,
    Thread {
        chat: ChatId,
        items: Arc<[Item]>,
        fetch: Vec<Fetch>,
        posters: Vec<PosterJob>,
        pinned: Vec<Pinned>,
        /// Where the messages before these are.
        older: Older,
        /// The opening chat's first screenful only; the full
        /// window reading follows behind it and must never
        /// replace it before it has painted.
        quick: bool,
    },
    Unread {
        chat: ChatId,
        messages: Vec<Unread>,
        /// The user marked the chat read from the list: the receipt
        /// goes out at once, never held for a window not reading.
        explicit: bool,
    },
    /// The phone is asked for messages of a chat again: those on screen
    /// filed without their media, or those before the oldest shown.
    Resend {
        chat: ChatId,
        before: Anchor,
        count: u8,
    },
    /// The phone is asked for a full history sync starting
    /// at `from` (Unix seconds) covering `days` days
    /// (fix567b: today sync, from local midnight, 1 day).
    FullHistory {
        from: i64,
        days: u32,
    },
}

/// The newest [`LIGHT_ROWS`] rows with every inline preview
/// dropped: text and file paths only, so the light cache stays
/// small however many photos the chats hold. The worker's real
/// rows replace these moments after opening.
fn light_items(items: &[Item]) -> Arc<[Item]> {
    let start = items.len().saturating_sub(LIGHT_ROWS);
    items[start..]
        .iter()
        .map(|item| match item {
            Item::Bubble(bubble) => {
                let mut bubble = (**bubble).clone();
                if let Some(media) = &mut bubble.media {
                    media.preview = None;
                }
                for media in &mut bubble.album {
                    media.preview = None;
                }
                if let Some(sealed) = &mut bubble.sealed {
                    sealed.preview = None;
                }
                Item::Bubble(Box::new(bubble))
            }
            other => other.clone(),
        })
        .collect()
}

/// Every message natizap has, and the one conversation on screen.
///
/// Stores history and live messages off the UI thread, keeps the open chat's
/// rows current, and sends messages. Notifies observers when the open chat
/// changes or its rows do.
#[derive(Debug)]
pub struct MessageLog {
    protocol: Entity<Protocol>,
    inputs: Inputs,
    /// The chat each pane shows, and what is known of it.
    threads: HashMap<Pane, Thread>,
    /// Rows of the chats shown most recently, by chat, ready to
    /// paint instantly on reopen; `recent_order` is their order,
    /// newest first, capped at [`CACHED_CHATS`].
    recent: HashMap<ChatId, CachedThread>,
    recent_order: VecDeque<ChatId>,
    /// Newest rows only, previews stripped, for chats beyond the
    /// full cache and chats prefetched on hover.
    light: HashMap<ChatId, CachedThread>,
    light_order: VecDeque<ChatId>,
    /// Hover prefetches asked for and not answered yet.
    prefetching: HashSet<ChatId>,
    sent_count: u64,
    /// When the connection last dropped, Unix seconds (fix549):
    /// a `sending` row older than this hung on the dead
    /// connection and is resent when it returns; a younger
    /// one may still be uploading and is left alone.
    last_disconnected: Option<i64>,
    media_dir: PathBuf,
    /// The account's folders in a download root, the one downloads
    /// go into first (its phone number, the canonical folder) and
    /// the ones they may already be in after it (its account name,
    /// looked in only); empty until the number is known.
    account_folders: Vec<String>,
    /// Where the maps of shared places are kept.
    maps_dir: Arc<Path>,
    store_path: PathBuf,
    /// Attachments being downloaded, by message id, with what to do with
    /// each once it lands.
    fetching: HashMap<String, Vec<Then>>,
    /// Where each attachment downloaded this run, by message id: a
    /// stale fetch built before the download landed (its recorded
    /// path still empty) finds the file here instead of fetching a
    /// second copy beside it.
    saved_files: HashMap<String, PathBuf>,
    /// Files the media folder's index relinked to their messages,
    /// by message id: found even before history sync files the
    /// row, and after it, whatever the recorded path says.
    indexed_files: HashMap<String, PathBuf>,
    /// The verified index entries behind `indexed_files`, kept so
    /// a chat whose message row was lost (a rolled-back store
    /// batch) can have its bubble rebuilt from the file already
    /// on disk, without asking the phone.
    indexed_entries: Vec<(media_index::Entry, PathBuf)>,
    /// Chats whose indexed bubbles were already rebuilt this
    /// launch: rebuilding on every open flooded the worker ahead
    /// of the open itself and blanked the pane after a restore.
    /// A manual Recover rebuilds again regardless.
    rebuilt_chats: HashSet<ChatId>,
    /// Attachments looked for on disk and not found, by message id
    /// and when: the look walks every candidate folder (in a group,
    /// every sender subfolder too) on the UI thread, and every
    /// reading of the chat offered the same missing files again, so
    /// a busy group stalled sending and painting on each refresh.
    /// A miss stands for a minute; a file landing meanwhile is
    /// settled by its download, its index line, or the next look.
    reconcile_miss: HashMap<String, std::time::Instant>,
    /// Videos whose still is being taken, by message id.
    posters: HashSet<String>,
    /// Downloads and stills that failed, by message id: kept out of the
    /// above until the connection comes back, then tried again.
    failed: Failed,
    /// Attachments downloaded without being asked for, a few at a time.
    background: Background,
    /// The scan that queues old, not-yet-downloaded media after
    /// linking, a restore or a history sync.
    backfill: Backfill,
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
    /// What every chat is called, by every address it goes by: a
    /// group's name lives here, not among people's names, and its
    /// download folder is named by it even while it is not open.
    titles: Arc<HashMap<ChatId, SharedString>>,
    /// Every chat's automatic download rule, by address.
    chat_rules: Arc<HashMap<ChatId, ChatDownloadRule>>,
    /// The app-wide hold on automatic downloads in archived chats.
    archived_hold: Entity<crate::hold::ArchivedHold>,
    /// When this log opened, in Unix seconds: the "new messages only"
    /// age window counts from here.
    opened_at: i64,
    /// How the download-folder move is going or went, while it
    /// shows in the settings.
    download_move: Option<MoveProgress>,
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
    /// Whether the user is looking at the chats now: arrivals in an
    /// open chat are acknowledged only then, never while another
    /// place shows or the window is inactive.
    reading: bool,
    /// Acknowledgements held while not reading, sent on return.
    held_reads: Vec<(ChatId, Vec<Unread>)>,
    /// The last group rename written per chat, and when: WhatsApp
    /// echoes a rename made here back as a notification, and the line
    /// is written once.
    renamed_recently: HashMap<ChatId, (String, i64)>,
    /// LID bubble senders whose pairing was already asked this
    /// run, and when a refused ask may be tried again: a sender
    /// the roster does not carry (left the group, or metadata
    /// never resolved them) is asked from their bubble once, not
    /// on every reading of the chat. Across runs the persisted
    /// cap in the chat cache (`lid_asks`) stops the asking.
    sender_asked: HashMap<ChatId, Option<std::time::Instant>>,
    _tasks: Vec<Task<()>>,
}

impl EventEmitter<MessageSent> for MessageLog {}
impl EventEmitter<MessageAccepted> for MessageLog {}
impl EventEmitter<MessageDeleted> for MessageLog {}
impl EventEmitter<DownloadFolderChanged> for MessageLog {}
impl EventEmitter<TypingIndicatorsChanged> for MessageLog {}
impl EventEmitter<SendFailed> for MessageLog {}
impl EventEmitter<SoundReady> for MessageLog {}
impl EventEmitter<SoundFailed> for MessageLog {}
impl EventEmitter<DocumentReady> for MessageLog {}
impl EventEmitter<RedownloadDone> for MessageLog {}
impl EventEmitter<ForwardRequested> for MessageLog {}
impl EventEmitter<FileSendRequested> for MessageLog {}
impl EventEmitter<ReminderDue> for MessageLog {}
impl EventEmitter<TaskRequested> for MessageLog {}

/// One of the open chat's pinned messages, as the bar over the
/// messages and its list show it; the chat's pins stand newest
/// pin first, the order the bar cycles them in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pinned {
    pub(crate) id: SharedString,
    pub(crate) text: Summary,
    /// When the message was sent, so going to it can show the
    /// chat back far enough first.
    pub(crate) sent_at: i64,
    /// This account wrote it.
    pub(crate) from_me: bool,
    /// Who wrote it, in groups, for unpinning it from the list.
    pub(crate) participant: Option<ChatId>,
}

/// The user wants to forward messages: the app asks which chats to send
/// them to, then hands them to [`MessageLog::forward`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForwardRequested {
    /// The messages, in the order they go out.
    messages: Vec<Forwarded>,
    /// Text the user added in the picker to send with them, as a
    /// message of their own after the forwards.
    note: Option<String>,
}

impl ForwardRequested {
    /// The caption the user may edit before sending: a single photo,
    /// video or document's, empty when it has none — the kinds whose
    /// forwarded copy carries a caption. Other kinds and several at
    /// once keep theirs; added text goes in the note instead.
    #[must_use]
    pub fn caption(&self) -> Option<String> {
        let [only] = self.messages.as_slice() else {
            return None;
        };
        matches!(
            only.forward.kind,
            ContentKind::Photo | ContentKind::Video | ContentKind::Document
        )
        .then(|| only.forward.text.clone().unwrap_or_default())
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

    /// This request with `note`, text added before sending, to go
    /// after the forwards; blank sends none.
    #[must_use]
    pub fn with_note(mut self, note: Option<String>) -> Self {
        self.note = note
            .map(|note| note.trim().to_owned())
            .filter(|note| !note.is_empty());
        self
    }
}

/// The user wants a file on this computer (an edited photo) sent to
/// chats they pick: the app asks which, then hands them to
/// [`MessageLog::send_file_to_chats`]. The file is uploaded as a new
/// photo, not forwarded from a copy on WhatsApp's servers, because an
/// edited copy exists only here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSendRequested {
    /// The file to send.
    pub file: PathBuf,
    /// The caption it starts with, editable in the picker.
    pub caption: Option<String>,
    /// Forwarding it, rather than sending it: only the picker's
    /// heading differs.
    pub forward: bool,
}

/// The user wants a message kept as a task: the app hands it to the
/// account's tasks, linked back to its chat and message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRequested {
    pub chat: ChatId,
    pub message_id: String,
    pub title: String,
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
    /// It opens only once: never kept in a `Sent` folder.
    pub(crate) view_once: bool,
}

/// A voice note or audio file asked to play finished downloading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SoundReady {
    pub(crate) message_id: String,
    pub(crate) file: PathBuf,
}

/// A sticker's sound could not be downloaded: its bubble stops
/// showing loading instead of spinning for good (fix325).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SoundFailed {
    pub(crate) message_id: String,
}

/// A redownload (fix479) ended: `ok` true when the verified
/// original replaced the copy on disk, false when it failed and
/// the old (possibly modified) copy was kept untouched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RedownloadDone {
    pub(crate) message_id: String,
    pub(crate) ok: bool,
}

/// A document that is on disk and opens in the app: a PDF, which the viewer
/// shows rather than the system's own app.
#[derive(Debug, Clone)]
pub(crate) struct DocumentReady {
    /// The message it came with.
    pub(crate) message_id: String,
    /// Where it is on disk.
    pub(crate) file: PathBuf,
}

impl MessageLog {
    /// Follows `protocol`'s message events, storing messages at `store_path`
    /// and downloaded attachments in the download folder
    /// (`media_dir` only for what opens once and is not kept, and
    /// while no download folder can be named yet); the speech model
    /// voice notes are transcribed with, and the models photos are read
    /// with, go in `models_dir`. `own_phone` is what the account was
    /// last known as, naming its canonical download folder before the
    /// connection does; `own_name` only names the legacy folder
    /// downloads once landed under, to keep looking there.
    pub fn new(
        protocol: Entity<Protocol>,
        store_path: PathBuf,
        media_dir: PathBuf,
        settings_path: PathBuf,
        models_dir: &Path,
        archived_hold: Entity<crate::hold::ArchivedHold>,
        own_name: Option<String>,
        own_phone: Option<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        let (control_tx, control) = async_channel::unbounded();
        let (history_tx, history) = async_channel::bounded(HISTORY_QUEUE);
        let (bulk_tx, bulk) = async_channel::bounded(BULK_QUEUE);
        let inputs_tx = Inputs {
            control: control_tx,
            history: history_tx,
            bulk: bulk_tx,
        };
        let inputs = Lanes {
            control,
            history,
            bulk,
        };
        let (outputs_tx, outputs) = async_channel::unbounded();

        // Three forwarders, one per lane: a forwarder that waits
        // on a bounded lane holds everything behind it in its
        // loop. One queue let receipts hold live messages
        // (pre-fix214); two queues still let a history chunk
        // waiting on the full history lane (16) — or a call event
        // on the bulk lane — hold live messages and own echoes
        // behind it, while the chat list (its own subscription)
        // already showed them: preview updated, no bubble,
        // received missing in chats and groups, sent stuck on
        // its clock. Only the history and bulk forwarders may
        // wait, each alone; the control forwarder's lane is
        // unbounded and never waits.
        let forward = {
            let spawn = |kinds: Vec<EventKind>| {
                let events = protocol.read(cx).subscribe(&kinds);
                let tx = inputs_tx.clone();
                cx.background_spawn(async move {
                    while let Ok(event) = events.recv().await {
                        if tx.send(Input::Event(event)).await.is_err() {
                            break;
                        }
                    }
                })
            };
            (
                spawn(Sync::control_events()),
                spawn(Sync::history_events()),
                spawn(Sync::bulk_events()),
            )
        };
        let account = protocol.read(cx).account();
        let ringing = protocol.read(cx).ringing();
        let sync = cx.background_spawn(sync(
            store_path.clone(),
            inputs,
            outputs_tx,
            account,
            own_phone.clone(),
            ringing,
        ));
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
            while let Ok(first) = outputs.recv().await {
                // Everything already queued goes in one turn, and a
                // chat's rows queued more than once are applied
                // once, newest only: applying every stale reading
                // in turn kept the UI busy scanning downloads for
                // rows already superseded, and a reading queued
                // before a message was sent could land after its
                // bubble and take it away again.
                let mut queued = vec![first];
                while let Ok(output) = outputs.try_recv() {
                    queued.push(output);
                }
                let mut latest: HashMap<ChatId, usize> = HashMap::new();
                for (at, output) in queued.iter().enumerate() {
                    if let Output::Thread { chat, .. } = output {
                        latest.insert(chat.clone(), at);
                    }
                }
                // A first-paint (quick) reading paints, and the
                // newest reading behind it applies in the same
                // turn; only readings between them drop. Dropping
                // every full reading for the quick one (fix216)
                // threw away the reading that already held the
                // accepted rename and the just-received message,
                // and recovery hung on a follow-up Refresh
                // surviving a later batch — sent stuck on its
                // clock, received missing, until some later
                // reading happened to land alone.
                let mut quick_at: HashMap<ChatId, usize> = HashMap::new();
                for (at, output) in queued.iter().enumerate() {
                    if let Output::Thread {
                        chat, quick: true, ..
                    } = output
                    {
                        // The newest quick, not the first: an
                        // older quick applied over newer readings
                        // paints stale rows.
                        quick_at.insert(chat.clone(), at);
                    }
                }
                // A batch ending on a quick reading dropped a
                // full one behind it: the full window (rows past
                // the first screenful, reactions, pins) is still
                // owed, so ask again once these paint.
                let refresh_after = quick_at
                    .iter()
                    .any(|(chat, at)| latest.get(chat) == Some(at));
                let mut gone = false;
                for (at, output) in queued.into_iter().enumerate() {
                    if let Output::Thread { chat, .. } = &output
                        && latest.get(chat) != Some(&at)
                        && quick_at.get(chat) != Some(&at)
                    {
                        continue;
                    }
                    if this.update(cx, |log, cx| log.receive(output, cx)).is_err() {
                        gone = true;
                        break;
                    }
                }
                if !gone && refresh_after {
                    let _ = this.update(cx, |log, _cx| {
                        log.send_input(Input::Refresh);
                    });
                }
                if gone {
                    break;
                }
            }
        });

        let scheduler = Self::run_schedule(store_path.clone(), cx);
        let quick = Self::load_quick_replies(store_path.clone(), cx);
        let transcribed = Self::load_transcripts(store_path.clone(), cx);
        let translated = Self::load_translations(store_path.clone(), cx);
        let failed = Failed::seeded(&store_path);
        let mut log = Self {
            protocol,
            inputs: inputs_tx,
            threads: HashMap::new(),
            recent: HashMap::new(),
            recent_order: VecDeque::new(),
            light: HashMap::new(),
            light_order: VecDeque::new(),
            prefetching: HashSet::new(),
            sent_count: 0,
            last_disconnected: None,
            maps_dir: media_dir.join("maps").into(),
            media_dir,
            account_folders: folder::account_folders(own_name.as_deref(), own_phone.as_deref()),
            store_path,
            fetching: HashMap::new(),
            saved_files: HashMap::new(),
            indexed_files: HashMap::new(),
            indexed_entries: Vec::new(),
            rebuilt_chats: HashSet::new(),
            reconcile_miss: HashMap::new(),
            posters: HashSet::new(),
            failed,
            background: Background::default(),
            backfill: Backfill::default(),
            receiving: HashMap::new(),
            running: HashMap::new(),
            stopped: HashSet::new(),
            jobs: Jobs::default(),
            names: Arc::default(),
            titles: Arc::default(),
            chat_rules: Arc::default(),
            archived_hold,
            opened_at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| i64::try_from(since.as_secs()).unwrap_or(0)),
            download_move: None,
            prefs: ChatPrefs::read(&settings_path),
            settings_path,
            typing: Typing::default(),
            schedule: Schedule::default(),
            reminders: Reminders::default(),
            quick_replies: Vec::new(),
            held: None,
            speech: SpeechModel::in_dir(models_dir),
            transcripts: Arc::default(),
            reading: true,
            held_reads: Vec::new(),
            photos: Photos::new(TextModels::in_dir(models_dir)),
            translating: Translating::new(models_dir),
            renamed_recently: HashMap::new(),
            sender_asked: HashMap::new(),
            _tasks: vec![
                forward.0,
                forward.1,
                forward.2,
                sync,
                apply,
                seen,
                retry,
                scheduler,
                quick,
                transcribed,
                translated,
            ],
        };
        log.schedule_rest_wake(cx);
        log.check_download_folder(cx);
        // A download-folder move kept from an earlier run resumes
        // by itself, before anything new downloads to the old root
        // for long.
        log.resume_download_move(cx);
        log.resume_reading_photos(cx);
        log
    }

    /// Attachments fail while the connection is down, and natizap shows
    /// chats before it is up: they are tried again once it is.
    fn retry_when_connected(protocol: &Entity<Protocol>, cx: &mut Context<Self>) -> Task<()> {
        let connects = protocol
            .read(cx)
            .subscribe(&[EventKind::Connected, EventKind::Disconnected]);
        cx.spawn(async move |this, cx| {
            while let Ok(event) = connects.recv().await {
                if matches!(*event, Event::Disconnected(_)) {
                    let _ = this.update(cx, |log, _| {
                        log.last_disconnected =
                            Some(chrono::Local::now().timestamp());
                    });
                    continue;
                }
                let reconnected = this.update(cx, |log, cx| {
                    log.refresh_own_account(cx);
                    log.retry_failed(cx);
                    // Unsent messages go again by themselves
                    // (fix549), and once more two minutes on:
                    // a send that hung on the dead connection
                    // may only turn `failed` after the restart
                    // settles it.
                    log.resend_unsent(cx);
                    log.sweep_unsent_later(cx);
                    // Linked or reconnected: old media still
                    // missing downloads in the background, newest
                    // first, under the download settings.
                    log.backfill_wanted(cx);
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
    pub fn forget(&mut self, addresses: &[ChatId], deleted: bool) {
        // Cleared or deleted rows never paint again from the
        // reopen cache.
        for chat in addresses {
            self.recent.remove(chat);
            self.light.remove(chat);
            self.prefetching.remove(chat);
        }
        self.recent_order.retain(|kept| !addresses.contains(kept));
        self.light_order.retain(|kept| !addresses.contains(kept));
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

    /// The newest `limit` shareable text messages of the chat filed
    /// under `addresses`, oldest first, read off the UI thread: what
    /// sharing recent messages with a member who joined lately
    /// sends.
    pub fn recent_text_history(
        &self,
        addresses: Vec<ChatId>,
        limit: usize,
        cx: &App,
    ) -> Task<Vec<HistoryText>> {
        let path = self.store_path.clone();
        cx.background_spawn(
            async move { overview::read_recent_text_history(&path, &addresses, limit) },
        )
    }

    /// Everything `addresses`' chat shared: media, docs and links. Read off
    /// the UI thread.
    pub(crate) fn library(&self, addresses: Vec<ChatId>, cx: &App) -> Task<Library> {
        let (path, media_dir, titles) = (
            self.store_path.clone(),
            self.media_dir.clone(),
            self.titles.clone(),
        );
        cx.background_spawn(async move { Library::read(&path, &media_dir, &addresses, &titles) })
    }

    /// One page of every chat's downloaded media, docs and
    /// links under `query`'s filters, the locked chats filed
    /// under `excluded` left out, read off the UI thread: the
    /// all-chats browser, one page at a time. The recordings
    /// folder is read only when `recordings` asks, so paging
    /// never rescans it.
    pub(crate) fn library_page(
        &self,
        excluded: Vec<ChatId>,
        recordings_folder: Option<std::path::PathBuf>,
        recordings: bool,
        query: LibraryQuery,
        cx: &App,
    ) -> Task<GlobalPage> {
        let (path, media_dir, titles) = (
            self.store_path.clone(),
            self.media_dir.clone(),
            self.titles.clone(),
        );
        let recordings_folder = recordings_folder.filter(|_| recordings);
        cx.background_spawn(async move {
            Library::read_page(
                &path,
                &media_dir,
                &excluded,
                &query,
                &titles,
                recordings_folder.as_deref(),
            )
        })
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

    /// Stored messages in `chats` sent in `[from, until)`, oldest
    /// first: the search calendar's marked days. Read off the UI
    /// thread; nothing beyond the store is fetched.
    pub(crate) fn messages_between(
        &self,
        chats: Vec<ChatId>,
        from: i64,
        until: i64,
        cx: &App,
    ) -> Task<Vec<(String, i64)>> {
        let path = self.store_path.clone();
        cx.background_spawn(async move {
            MessageStore::open_reading(&path)
                .and_then(|store| store.messages_between(&chats, from, until))
                .unwrap_or_else(|error| {
                    tracing::warn!(%error, "could not read the calendar days");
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

    /// Names every chat by `titles`, by every address it goes by, as
    /// the chat list calls it: download folders and the scheduled
    /// manager name a group by this, open or not.
    pub fn set_titles(
        &mut self,
        titles: Arc<HashMap<ChatId, SharedString>>,
        cx: &mut Context<Self>,
    ) {
        self.titles = titles;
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
        // The old-media scan judges by these rules, so it waits
        // for the first set before queueing anything.
        self.backfill_rules_ready(cx);
        cx.notify();
    }

    /// Whether `fetch`, shown in `chat`, starts downloading on its own:
    /// never over the size limit or older than the age window; a chat
    /// set to Always starts, Never waits, and one following the account
    /// setting starts only while that setting (and its kind) allows it
    /// and the archived hold does not veto it. A press is not asked
    /// here: it always downloads.
    fn starts_on_its_own(&self, chat: &ChatId, fetch: &Fetch, cx: &App) -> bool {
        // Status and channel media never download on their own
        // here: status waits until opened (or its saver setting),
        // channels until opened/pressed (or their own setting).
        // The old-media scan and live arrivals both come through
        // this gate, so neither fills the media folder with them.
        if chat.as_str() == "status@broadcast"
            || fetch.origin.chat.as_str() == "status@broadcast"
            || chat.as_str().ends_with("@newsletter")
            || fetch.origin.chat.as_str().ends_with("@newsletter")
        {
            return false;
        }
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

    /// Asks the worker to read `chat`'s newest rows into the light
    /// cache (the pointer is resting on its row). Skipped when the
    /// chat is open, already kept, already asked for, locked, or
    /// date-filtered (kept rows would paint excluded days).
    pub fn prefetch(&mut self, chat: OpenChat) {
        if chat.locked
            || self.recent.contains_key(&chat.id)
            || self.light.contains_key(&chat.id)
            || self.prefetching.contains(&chat.id)
            || self
                .threads
                .values()
                .any(|thread| thread.open.id == chat.id)
            || self.prefs.date_filters.contains_key(chat.id.as_str())
        {
            return;
        }
        self.prefetching.insert(chat.id.clone());
        // A full bulk lane drops the hover prefetch; forget it was
        // asked, or this chat never prefetches again this run and
        // every opening starts blank.
        if !self.inputs.try_send(Input::Prefetch(chat.clone())) {
            self.prefetching.remove(&chat.id);
        }
    }

    /// Keeps `items`' newest rows in the light cache, previews
    /// stripped so twelve chats cost text, not pictures.
    fn keep_light(&mut self, chat: ChatId, items: &[Item], pinned: Vec<Pinned>, older: Older) {
        self.light_order.retain(|kept| kept != &chat);
        self.light_order.push_front(chat.clone());
        while self.light_order.len() > LIGHT_CACHED_CHATS {
            if let Some(oldest) = self.light_order.pop_back() {
                self.light.remove(&oldest);
            }
        }
        self.light.insert(
            chat,
            CachedThread {
                items: light_items(items),
                pinned,
                older,
            },
        );
    }

    fn send_input(&self, input: Input) {
        // Most local inputs are control lane, unbounded, and
        // the worker lives as long as `self` — but ApplyBatch
        // and MediaSaved ride the bounded bulk lane, and a
        // full lane drops the whole batch: thousands of index
        // relinks or rebuilt bubbles gone with only a generic
        // lane-full line to show for it. Name what was dropped.
        let dropped = match &input {
            Input::ApplyBatch(changes) => Some(format!("apply batch of {} changes", changes.len())),
            Input::Apply(change) if matches!(&**change, MessageChange::MediaSaved { .. }) => {
                Some("media-saved relink".to_owned())
            }
            _ => None,
        };
        if !self.inputs.try_send(input)
            && let Some(dropped) = dropped
        {
            natizap_ui::log_note(&format!(
                "message worker: dropped {dropped} (bulk lane full or stopped)"
            ));
        }
    }

    fn receive(&mut self, output: Output, cx: &mut Context<Self>) {
        match output {
            Output::Prefetched {
                chat,
                items,
                pinned,
                older,
            } => {
                self.prefetching.remove(&chat);
                // Opened meanwhile: its real rows are on their way.
                if !self.threads.values().any(|thread| thread.open.id == chat) {
                    self.keep_light(chat, &items, pinned, older);
                }
            }
            Output::ArrivedMedia(fetch) => {
                // Auto-download follows the settings, not the
                // opening of the chat: an enabled kind/chat starts
                // in the background as the message arrives; a
                // disabled one waits for a press in the chat.
                let mut starting: Vec<Fetch> = Vec::new();
                for fetch in fetch {
                    if self.reconcile_saved(&fetch, cx) {
                        continue;
                    }
                    if self.starts_on_its_own(&fetch.origin.chat.clone(), &fetch, cx) {
                        starting.push(fetch);
                    }
                }
                for fetch in starting {
                    self.fetch(fetch, Then::Keep, cx);
                }
            }
            Output::HistoryFiled => {
                self.backfill_history_filed(cx);
            }
            Output::Thread {
                chat,
                items,
                fetch,
                posters,
                pinned,
                older,
                quick,
            } => {
                let receive_started = std::time::Instant::now();
                let fetch_count = fetch.len();
                // Keep these rows ready for the next opening of
                // this chat, newest shown first, capped. A
                // date-filtered showing is not kept: reopening
                // must never paint the filtered span as the chat,
                // nor the whole chat over an applied filter.
                let filtered = self
                    .threads
                    .values()
                    .any(|thread| thread.open.id == chat && thread.date_filter.is_some());
                let mut shown = false;
                let mut merged: Option<Arc<[Item]>> = None;
                for thread in self.threads_of(&chat) {
                    thread.loaded = true;
                    // A read queued before a message was sent from
                    // here (a group's members landing) must not
                    // replace the rows whole and take the sending
                    // bubble with it: it stays until a read holds
                    // it filed or settled. A date filter that
                    // excludes today keeps its span exact.
                    let keeps_sending = thread
                        .date_filter
                        .is_none_or(|filter| filter.holds(chrono::Local::now().timestamp()));
                    thread.items = match keeps_sending
                        .then(|| keeping_sending(&thread.items, &items))
                        .flatten()
                    {
                        Some(kept) => kept.into(),
                        None => Arc::clone(&items),
                    };
                    thread.pinned.clone_from(&pinned);
                    thread.older = older;
                    thread.settle_going_back();
                    if merged.is_none() {
                        merged = Some(Arc::clone(&thread.items));
                    }
                    shown = true;
                }
                // Cache the rows as shown (sending bubble kept
                // over a stale reading included), never the raw
                // reading: reopening painted the raw cache and
                // the just-sent bubble was gone until the worker
                // re-read, if it re-read at all.
                if !filtered {
                    let kept_items = merged.unwrap_or_else(|| Arc::clone(&items));
                    self.recent_order.retain(|kept| kept != &chat);
                    self.recent_order.push_front(chat.clone());
                    while self.recent_order.len() > CACHED_CHATS {
                        if let Some(oldest) = self.recent_order.pop_back() {
                            self.recent.remove(&oldest);
                        }
                    }
                    let cached_items: Arc<[Item]> = if kept_items.len() > CACHED_ROWS {
                        kept_items[kept_items.len() - CACHED_ROWS..].into()
                    } else {
                        Arc::clone(&kept_items)
                    };
                    self.recent.insert(
                        chat.clone(),
                        CachedThread {
                            items: cached_items,
                            pinned: pinned.clone(),
                            older,
                        },
                    );
                    self.keep_light(chat.clone(), &kept_items, pinned.clone(), older);
                }
                if shown {
                    // The rows paint first: starting the downloads
                    // below checks the disk for every attachment
                    // shown, and doing that before notifying kept
                    // the just-opened chat blank until it finished.
                    cx.notify();
                    // A bubble still naming its sender by a raw
                    // `@lid` was asked for nowhere: the roster ask
                    // covers members only, and this sender may not
                    // be one any more. Ask from the bubble itself.
                    if chat.is_group() {
                        self.ask_bubble_senders(&chat, &items, cx);
                    }
                    // Already on disk settles first, rules aside:
                    // the sign must clear without a download.
                    let mut starting: Vec<Fetch> = Vec::new();
                    for fetch in fetch {
                        if self.reconcile_saved(&fetch, cx) {
                            continue;
                        }
                        if self.starts_on_its_own(&chat, &fetch, cx) {
                            starting.push(fetch);
                        }
                    }
                    for fetch in starting {
                        self.fetch(fetch, Then::Keep, cx);
                    }
                    let receive_ms = receive_started.elapsed().as_millis();
                    if receive_ms > 300 {
                        natizap_ui::log_note(&format!(
                            "chat rows applied slowly: group={} quick={quick} rows={} fetch={fetch_count} took_ms={receive_ms}",
                            chat.is_group(),
                            items.len()
                        ));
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
                    // No preview-newer ask here: the worker's
                    // opening ask is the single asker (it also
                    // re-asks while the preview stands newer
                    // than anything filed). A second asker here
                    // sent a duplicate page whose chunk met
                    // the recovery chain as a repeated anchor.
                }
            }
            Output::Resend {
                chat,
                before,
                count,
            } => {
                // History recovery never asks the phone for a
                // `@call` pseudo-chat (fix412): it has no messages,
                // and the ask only proved the phantom existed.
                if chat.is_call_pseudo() {
                    natizap_ui::log_note(
                        "identity resolve: chat_kind=call_pseudo alias_found=false name_source=none history_ask=skipped",
                    );
                    return;
                }
                tracing::info!(
                    chat = chat.as_str(),
                    count,
                    "asking the phone for a chat's messages"
                );
                natizap_ui::log_note(&format!(
                    "history recovery: asking phone chat={} count={count} before_id={} before_at={}",
                    chat.as_str(),
                    if before.id.is_empty() {
                        "-"
                    } else {
                        &before.id
                    },
                    before.sent_at
                ));
                let asking = self
                    .protocol
                    .read(cx)
                    .resend_history(&chat, &before, count, cx);
                cx.spawn(async move |log, cx| {
                    if let Err(error) = asking.await {
                        tracing::warn!(%error, "could not ask for the chat's history again");
                        natizap_ui::log_note(&format!(
                            "history recovery: ask failed chat={} error={error}",
                            chat.as_str()
                        ));
                        let _ = log.update(cx, |log, cx| log.phone_refused(&chat, cx));
                    }
                })
                .detach();
            }
            Output::FullHistory { from, days } => {
                natizap_ui::log_note(&format!(
                    "history recovery: full history sync ask from={from} days={days}"
                ));
                let asking = self.protocol.read(cx).full_history_sync(from, days, cx);
                cx.spawn(async move |_log, _cx| {
                    if let Err(error) = asking.await {
                        tracing::warn!(%error, "could not ask for a full history sync");
                        natizap_ui::log_note(&format!(
                            "history recovery: full history sync ask failed error={error}"
                        ));
                    }
                })
                .detach();
            }
            Output::Unread {
                chat,
                messages,
                explicit,
            } => {
                if explicit || self.reading {
                    self.acknowledge(chat, messages, explicit, cx);
                } else {
                    tracing::info!(
                        count = messages.len(),
                        "read receipt held: window is not reading"
                    );
                    self.held_reads.push((chat, messages));
                }
            }
        }
    }
}

impl MessageLog {
    /// Tells the log whether the user is looking at the chats:
    /// while they are not, arrivals in an open chat stay unread
    /// and their acknowledgements wait; on return they go out.
    pub fn set_reading(&mut self, reading: bool, cx: &mut Context<Self>) {
        self.reading = reading;
        if reading {
            for (chat, messages) in std::mem::take(&mut self.held_reads) {
                self.acknowledge(chat, messages, false, cx);
            }
        }
    }

    /// Marks `chat` read from the list, which never opens it: its newest
    /// messages are acknowledged as opening the chat acknowledges them, so
    /// the sender gets the read receipt and the ticks change there too.
    pub fn acknowledge_chat(&self, chat: ChatId, addresses: Arc<[ChatId]>, latest: Option<String>) {
        tracing::info!("mark-read from the list: receipt asked for");
        self.send_input(Input::Acknowledge(chat, addresses, latest));
    }

    fn acknowledge(
        &self,
        chat: ChatId,
        messages: Vec<Unread>,
        explicit: bool,
        cx: &mut Context<Self>,
    ) {
        let count = messages.len();
        let marking = self.protocol.read(cx).mark_read(&chat, messages, cx);
        cx.background_spawn(async move {
            match marking.await {
                Ok(()) => tracing::info!(count, explicit, "read receipt sent to WhatsApp"),
                Err(error) => {
                    tracing::warn!(%error, count, explicit, "could not mark messages as read");
                }
            }
        })
        .detach();
    }

    /// The folder the maps of shared places are kept in.
    pub(crate) fn maps_dir(&self) -> &Arc<Path> {
        &self.maps_dir
    }
}

#[cfg(test)]
mod forward_tests {
    use natizap_protocol::{ContentKind, Forward, Media};

    use super::{ForwardRequested, Forwarded};

    fn request(kind: ContentKind, text: Option<&str>) -> ForwardRequested {
        ForwardRequested {
            messages: vec![Forwarded {
                forward: Forward {
                    kind,
                    text: text.map(str::to_owned),
                    media: Some(Media::default()),
                    extra: None,
                },
                file: None,
                view_once: false,
            }],
            note: None,
        }
    }

    #[test]
    fn only_caption_carrying_kinds_offer_a_caption() {
        assert_eq!(
            request(ContentKind::Photo, Some("cap"))
                .caption()
                .as_deref(),
            Some("cap")
        );
        assert_eq!(
            request(ContentKind::Photo, None).caption().as_deref(),
            Some("")
        );
        // Audio and text carry no caption; added text is the note.
        assert_eq!(request(ContentKind::Audio, Some("cap")).caption(), None);
        assert_eq!(request(ContentKind::Text, Some("hi")).caption(), None);
    }

    #[test]
    fn added_text_trims_and_blank_sends_none() {
        let noted =
            request(ContentKind::Text, Some("hi")).with_note(Some("  see this  ".to_owned()));
        assert_eq!(noted.note.as_deref(), Some("see this"));
        let blank = request(ContentKind::Text, Some("hi")).with_note(Some("   ".to_owned()));
        assert_eq!(blank.note, None);
    }
}

/// A short, stable tag for a message id or an address, for a log line:
/// the same one reads the same in every line, and no raw id — with the
/// chat, the number or the link behind it — lands in a log the user may
/// send on (fix451).
pub(crate) fn tag(id: &str) -> String {
    // FNV-1a, 64-bit: cheap, and not the id back again.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in id.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{:08x}", hash >> 32)
}

/// `words` with every link taken out: a client's refusal can quote the
/// address it refused, and the log is a file the user sends to someone
/// (fix451).
pub(crate) fn without_links(words: &str) -> String {
    words
        .split_whitespace()
        .map(|word| {
            let lower = word.to_ascii_lowercase();
            if lower.starts_with("http://") || lower.starts_with("https://") {
                "<link>"
            } else {
                word
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod log_line_tests {
    use super::{tag, without_links};

    #[test]
    fn a_tag_names_the_same_id_the_same_way_and_never_shows_it() {
        let id = "3EB0A1B2C3D4E5F6A7B8@s.whatsapp.net";
        assert_eq!(tag(id), tag(id));
        assert_ne!(tag(id), tag("3EB0A1B2C3D4E5F6A7B9@s.whatsapp.net"));
        assert!(!tag(id).contains('@'));
        assert!(!tag(id).contains("3EB0"));
        assert_eq!(tag(id).len(), 8);
    }

    #[test]
    fn a_link_never_reaches_the_log() {
        let said = "GET https://mmg.whatsapp.net/v/t62/x failed";
        let line = without_links(said);
        assert!(!line.contains("https://"));
        assert!(line.contains("<link>"));
        assert!(line.contains("failed"));
        assert_eq!(without_links("plain refusal"), "plain refusal");
    }
}
