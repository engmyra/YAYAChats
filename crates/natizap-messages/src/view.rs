use gpui::prelude::*;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use gpui::{
    AnyView, App, ClipboardItem, Context, Div, Entity, EventEmitter, FocusHandle, Focusable,
    KeyDownEvent, ListAlignment, ListState, Pixels, Point, SharedString, Window, div, px, rgb,
};
use natizap_playback::Recorder;
use natizap_profiles::ProfilePictures;
use natizap_protocol::{
    ActionError, ChatId, ContentKind, Extra, GroupInvite, JoinOutcome, Reply, ScheduledCall,
};
use natizap_spelling::Spelling;
use natizap_ui::Tr as _;
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{
    Button, ButtonVariant, ContextClicked, DateTimePicker, FilesPasted, PhotoEdit, Submitted,
    TextInput,
};

use crate::authors::Tint;

use crate::carousel::Carousel;
use crate::emoji::EmojiPicker;
use crate::extra_view::InviteJoin;
use crate::items::{Bubble, Item, MediaView};
use crate::keys::{FindInChat, SumUpChat};
use crate::log::{
    DocumentReady, MessageLog, OpenChat, Pane, RedownloadDone, SendFailed, SoundFailed, SoundReady,
};
use crate::media_browser::MediaBrowser;
use crate::poll::Ballot;
use crate::poll_composer::PollComposer;
use crate::rich_text::HoveredLink;
use crate::selection::Selection;
use crate::send_preview::SendPreview;
use crate::topics::TopicBook;
use crate::voice::Voices;

mod arrivals;
mod attach;
mod backdrop;
mod blur;
mod carousel;
mod composer;
mod contact_filter;
mod dictating;
mod drafts;
mod drop;
mod earlier;
mod edit_photo;
mod editing;
mod exporting;
mod find;
mod gif_tab;
mod going;
mod header;
mod info;
mod list;
mod marking;
pub(crate) mod mentions;
mod message_menu;
mod note_recorder;
mod notes;
mod pdf;
mod photo_drafts;
mod pinned;
mod plans;
pub(crate) mod quick;
mod reacting;
mod recorder;
mod reminding;
mod replying;
mod saving;
mod scheduling;
mod scrolling;
mod smart;
mod spelling;
mod stickers;
mod suggesting;
mod summing;
mod text;
mod thread;
mod tiling;
mod translating;
mod tray;
mod typing;
mod undo;
mod unread;
mod viewer;
mod voice_notes;
pub use voice_notes::VoiceBar;
mod votes;

use arrivals::Arrivals;
pub use attach::ContactsRequested;
pub use carousel::PlayRequested;
use dictating::Dictation;
use drafts::Drafts;
pub use drafts::DraftsChanged;
use drop::FilesDragged;
use editing::EditState;
use going::GoingTo;
pub use header::{ChatClosed, HeaderNotes, HeaderTag, MuteRequested};
use header::{header, header_alone, top_inset};
use info::MessageInfo;
use marking::Marking;
use message_menu::MessagePopup;
pub use plans::{PlanDismissed, PlanOffer, PlanTaken};
use scrolling::Places;
use spelling::Spellcheck;
pub use stickers::StickerFavoriteToggled;
pub(crate) use text::author_name;
pub use tiling::{DraggedPane, MaximizeToggled, Tiling};
pub(crate) use translating::translation_line;
use tray::Tray;
use unread::UnreadBand;
pub use viewer::MediaBrowserChanged;

/// Width of the column a community's announcements read in.
const CENTERED_WIDTH: f32 = 720.0;

/// How far a message that just arrived rises into place, in pixels.
const ARRIVAL_RISE: f32 = 14.0;

/// The conversation pane: header, messages and composer for the open chat,
/// or a hint to pick one.
#[derive(Debug)]
pub struct ConversationView {
    log: Entity<MessageLog>,
    /// Where it shows: the log keeps one chat open for each.
    pane: Pane,
    /// How its pane sits among the others.
    tiling: Tiling,
    /// What AI agents do in which chats.
    agents: HashMap<ChatId, SharedString>,
    /// The open contact's tags and whether anything is kept about them,
    /// for the header; `None` where notes do not apply, as in a group.
    header_notes: Option<HeaderNotes>,
    /// Whether the drag under way carries files.
    files_dragged: FilesDragged,
    /// Files dropped on a chat in the list, waiting for that chat to
    /// become the shown one before they stage in its preview.
    pending_drop: Option<(SharedString, Vec<PathBuf>)>,
    /// A group message to reply to privately once its
    /// author's own chat is the shown one (fix347).
    pending_private_reply: Option<(ChatId, Bubble)>,
    /// Text a pasted WhatsApp link carried (`wa.me/…?text=…`,
    /// fix441), to stand in that chat's composer once it is the
    /// shown one and its own draft has come back: the draft swap
    /// would wipe it if it went in before.
    pending_prefill: Option<(SharedString, String)>,
    /// Plans agreed in chats, offered for the calendar in theirs.
    plans: Vec<PlanOffer>,
    pictures: Entity<ProfilePictures>,
    composer: Entity<TextInput>,
    messages: ListState,
    shown_chat: Option<SharedString>,
    replying: Option<Replying>,
    /// The replies thread panel, while it shows.
    thread: Option<thread::Thread>,
    /// The message being edited in the composer, if one is.
    editing: EditState,
    /// What was being written in the chats not on screen.
    drafts: Drafts,
    /// The composer is being swapped between chats: its clearing and
    /// refilling is not typing, and must not touch either draft.
    swapping_drafts: bool,
    /// The messages chosen to act on together, while choosing.
    marking: Option<Marking>,
    /// Where the chats left were scrolled to.
    places: Places,
    /// Where the open chat's unread messages start.
    unread: UnreadBand,
    /// The bubble whose quick reactions are open.
    reacting: Option<SharedString>,
    /// The emoji and stickers tray, when open, and the tab it shows.
    tray: Tray,
    emoji_picker: Entity<EmojiPicker>,
    voices: Voices,
    /// The voice notes right after the playing one in its chat,
    /// captured when it started, so the chain keeps playing in
    /// order after the user leaves that chat.
    voice_queue: std::collections::VecDeque<crate::items::MediaView>,
    /// The chat the playing voice note came from, for the player
    /// bar above the tabs.
    voice_from: Option<SharedString>,
    /// Whether a task is redrawing the playing note.
    ticking: bool,
    /// A message's right-click menu or delete question, when open.
    message_popup: Option<MessagePopup>,
    /// The new file name being typed in the rename dialog, and
    /// why the last try was refused, if it was.
    rename_input: Entity<TextInput>,
    rename_error: Option<SharedString>,
    /// The local note being typed in its dialog (fix263).
    note_input: Entity<TextInput>,
    /// This account's topics, for Save to wallet (fix467).
    topics: Option<Entity<TopicBook>>,
    /// A new topic's name being typed in the picker.
    topic_input: Entity<TextInput>,
    /// OK was pressed in the topic picker with no topic chosen:
    /// the picker warns and stays open (fix478).
    topic_warn: bool,
    /// Duplicate warning in the topic picker (fix486): the name
    /// already used, or the topic an item already stands in.
    topic_dup: Option<SharedString>,
    /// Save-to-wallet drop list open, wallets ticked in it
    /// (staged until OK, fix499), and the Add Note field.
    topic_drop: bool,
    topic_chosen: std::collections::HashSet<i64>,
    topic_note_input: Entity<TextInput>,
    /// Which of the chat's pins the pinned bar shows, newest
    /// first; a click on the bar moves it to the next older.
    pinned_index: usize,
    /// The list of every pin in the chat shows under the bar.
    pinned_list: bool,
    /// How joining from a group invitation went, by message id
    /// (fix445): its card says how it ended, and a refusal offers
    /// Join again. Kept for the view's life only; the invitation
    /// itself, code and expiry, is kept with the message.
    invite_joins: Arc<HashMap<String, InviteJoin>>,
    /// The message being reacted to from the full picker, and where.
    reaction_picker: Option<(SharedString, Point<Pixels>)>,
    reaction_emojis: Entity<EmojiPicker>,
    /// Where the plus button's menu is open.
    attach_at: Option<Point<Pixels>>,
    /// Where the send button's menu of times to send later is open.
    later_at: Option<Point<Pixels>>,
    /// The custom reminder time being typed, and whether the last try
    /// could not be read as a future date and time.
    reminder_at: Entity<TextInput>,
    reminder_bad: bool,
    /// The calendar a custom reminder time is picked on.
    reminder_picker: Entity<DateTimePicker>,
    /// The calendar a custom send-later time is picked on, while its
    /// dialog is open.
    later_picker: Option<Entity<DateTimePicker>>,
    /// How often a message sent later repeats, as its dialog chose.
    later_repeat: Option<crate::repeat::Repeat>,
    /// How often a reminder repeats, as its dialog chose.
    reminder_repeat: Option<crate::repeat::Repeat>,
    spelling: Spellcheck,
    /// Typing suggestions over the composer.
    suggesting: suggesting::Suggesting,
    /// The message whose info shows.
    info: Option<MessageInfo>,
    /// Which listed quick reply Enter uses.
    quick_lit: usize,
    /// A poll being written.
    poll_draft: Option<Entity<PollComposer>>,
    /// The poll bubble whose votes show, by id.
    votes_shown: Option<SharedString>,
    /// Text selected in a message.
    selection: Option<Selection>,
    /// The link the pointer rests on.
    hovered_link: Option<HoveredLink>,
    /// The bubble row the pointer rests on, for Ctrl+C.
    pub(crate) hovered_bubble: Option<SharedString>,
    /// Messages that just arrived, to animate in.
    arrivals: Arrivals,
    /// A message being gone to, until it shows.
    going_to: Option<GoingTo>,
    /// The message just gone to, lit up for a moment, and when.
    flash: Option<(SharedString, Instant)>,
    /// The sticker shown large.
    viewing: Option<MediaView>,
    /// The document reader open over the window, with its tabs.
    pdf: Option<crate::pdf::Reader>,
    /// A document asked to open, waiting for its file: when it
    /// lands in the reader, this names the message it came in.
    pending_document: Option<MediaView>,
    /// The pending document was asked into a main tab, not the
    /// reader dialog over the chat.
    pending_document_tab: bool,
    /// The reader fills this pane as a main tab's document, not a
    /// dialog over the chat behind it.
    reader_in_tab: bool,
    /// The photo or video open over the window, among the chat's others.
    carousel: Option<Carousel>,
    /// A wallet Preview stands over the Wallet (fix510): this
    /// view draws only its viewer, never the chat behind it,
    /// and closing it leaves the Wallet showing.
    wallet_preview: bool,
    /// The search in the open chat, while its bar shows.
    find: Option<find::Find>,
    /// Only some people's messages showing, while its bar shows.
    contact_filter: Option<contact_filter::ContactFilter>,
    /// The messages the list shows, to keep its place when they change.
    shown_items: Arc<[Item]>,
    /// The list is scrolled up, away from the latest messages.
    away_from_end: bool,
    /// Where the header's menu is open.
    chat_menu: Option<Point<Pixels>>,
    /// The export dialog's choices, while it is open.
    exporting: Option<exporting::Exporting>,
    /// A thumbnail clicked once, waiting to see whether a second
    /// click makes it a double-click reply instead of opening it:
    /// its generation and the media.
    pending_thumbnail: Option<(u64, MediaView)>,
    thumbnail_generation: u64,
    /// A voice note being recorded.
    recorder: Option<Recorder>,
    /// The chat the recording under way is for: the note lands there, not
    /// in the chat open when it is sent (fix353a).
    recording_for: Option<ChatId>,
    /// A voice note recorded and waiting to be listened to and sent.
    pending_voice: Option<recorder::PendingVoice>,
    /// The paused recording playing back so far (fix428);
    /// dropping it stops it. Its round tells a finished
    /// playback's timer from a later one.
    paused_listen: Option<natizap_playback::Clip>,
    paused_listen_round: u64,
    /// The chat a recording was left behind in, while the
    /// keep-or-discard question stands over the chat moved to
    /// (fix419): Keep stops it into that chat's voice draft,
    /// Discard throws it away, and backing out returns there.
    recording_prompt: Option<OpenChat>,
    /// The chat shown last, whole: returning to it after the
    /// recording question needs more than its address.
    shown_open: Option<OpenChat>,
    /// Why the microphone would not record, shown for a while.
    mic_problem: Option<SharedString>,
    /// A bubble's text was just copied, shown for a while.
    copied: bool,
    /// A floating message over the conversation for a few seconds:
    /// why a clicked file would not open. Its number tells a later
    /// message's timer from an earlier one's.
    media_notice: Option<(u64, SharedString)>,
    dictation: Dictation,
    /// The favorite stickers to pick from, as the app hands them over.
    sticker_picker: Option<AnyView>,
    /// The hashes of the favorite stickers.
    favorite_stickers: HashSet<String>,
    /// Files about to be sent, shown in place of the messages.
    sending: Option<Entity<SendPreview>>,
    /// The staged preview is collapsed to the Photo draft bar over
    /// the composer: the files stay staged in `sending`, the
    /// conversation and composer show and work, Open restores the
    /// preview. Per pane, like the preview itself; leaving the
    /// chat keeps the staged files as its auto-saved draft instead.
    sending_minimized: bool,
    /// The open chat's photo drafts, offered over the composer.
    photo_drafts: Vec<crate::photo_drafts::PhotoDraft>,
    /// The photo draft open in the preview, if it came from one: sent
    /// or kept again, it is forgotten; closed, it stays kept.
    photo_draft_open: Option<String>,
    /// A photo draft is being copied into the drafts folder.
    saving_photo_draft: bool,
    /// Which keeping of the staged draft is current: a save that
    /// finishes after the files were sent or thrown away deletes what
    /// it kept instead of bringing the draft back.
    auto_draft_gen: u64,
    /// Which debounced keeping is latest, so only it flushes.
    auto_draft_schedule: u64,
    /// The newest staged snapshot waiting for the save under way.
    auto_draft_pending: Vec<(String, crate::send_preview::PreviewDrafted)>,
    /// The snapshot last kept, so unchanged staging is not kept again.
    auto_draft_saved: Option<crate::send_preview::PreviewDrafted>,
    /// The staged draft was not saved because the chat already
    /// holds three: the warning shows over the composer until
    /// the chat is left or a draft saves again.
    draft_limit_warning: bool,
    /// A photo being edited over the window, from the carousel or a
    /// message's menu.
    editing_photo: Option<Entity<PhotoEdit>>,
    /// The window of a chat's media, links and docs.
    browsing: Option<Entity<MediaBrowser>>,
    /// The composer takes the keyboard back at the next draw, after a
    /// window that had it closed.
    refocus: bool,
    /// Mentions being written in the composer.
    mentions: mentions::Mentions,
    /// The tray's GIF tab, and the pictures GIFs drawn in the chat let go.
    gif_tray: gif_tab::GifTray,
    notes: notes::Notes,
    noting: note_recorder::Noting,
    /// What the user missed, summed up over the messages, while asked for.
    summing: Option<summing::Summing>,
    /// What of this conversation the privacy blur hides.
    blur: blur::BlurState,
}

/// The user clicked the conversation's header to see the chat's profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileRequested {
    /// Whose profile: the chat's phone-number address when it has one.
    pub chat: ChatId,
    /// The address their small picture is kept under, the one chats and
    /// messages show them by.
    pub seen_as: ChatId,
    /// The chat's name, shown until the profile loads.
    pub title: SharedString,
    /// A business WhatsApp vouches for.
    pub verified: bool,
    /// Open on the notes and tags kept about them, ready to edit, as
    /// the header's tag button asks; the profile itself otherwise.
    pub notes: bool,
}

impl EventEmitter<ProfileRequested> for ConversationView {}

/// The attachment a document came in, kept opaque for the window
/// to hand back when the document's main tab shows: Reply, Forward
/// and Go to message in the reader need the message it names.
#[derive(Debug, Clone)]
pub struct DocumentMedia(pub(crate) MediaView);

/// The user asked this document into a main tab like a chat's:
/// from its message menu, or the reader's Open in new tab. The
/// file is on disk; `source` is the chat open where it was asked.
#[derive(Debug, Clone)]
pub struct DocumentTabRequested {
    pub name: String,
    pub file: std::path::PathBuf,
    pub media: Option<DocumentMedia>,
    pub source: Option<crate::log::OpenChat>,
}

impl EventEmitter<DocumentTabRequested> for ConversationView {}

/// The reader in a main tab was closed from its own header: the
/// window closes that tab, as its tab button would.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DocumentTabClosed;

impl EventEmitter<DocumentTabClosed> for ConversationView {}
impl EventEmitter<DraftsChanged> for ConversationView {}

/// The conversation takes the keyboard in its composer, where the user
/// is about to type.
impl Focusable for ConversationView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.composer.focus_handle(cx)
    }
}

/// The user asked to call the person the open chat is with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallRequested {
    /// Who to call.
    pub peer: ChatId,
    /// With the camera on.
    pub video: bool,
}

impl EventEmitter<CallRequested> for ConversationView {}

/// The user pressed Join call on a scheduled-call invitation
/// (fix382): join its call link, filed under the open chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledCallJoinRequested {
    /// The chat the invitation is in.
    pub peer: ChatId,
    /// The call link to join.
    pub link: String,
    /// With the camera on.
    pub video: bool,
    /// Joiners wait for approval (fix400), as this account's own
    /// copy of the invitation remembers choosing.
    pub approval_required: bool,
}

impl EventEmitter<ScheduledCallJoinRequested> for ConversationView {}

/// The user pressed Join on a private group invitation (fix445): join
/// the group it names, with the code it carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupInviteJoinRequested {
    /// The invitation message, so its card can say how the join ended.
    pub message_id: String,
    /// Who sent it: the admin WhatsApp's V4 invite joins with.
    pub inviter: ChatId,
    /// The group the invitation names, when it names one.
    pub group: Option<ChatId>,
    /// The code that joins it.
    pub code: String,
    /// When the code stops working, in Unix seconds, when the
    /// invitation says.
    pub expiration: Option<i64>,
    /// The group's name as the invitation spells it, to open the
    /// group under once joined.
    pub name: String,
}

impl EventEmitter<GroupInviteJoinRequested> for ConversationView {}

/// The user pressed Add to calendar on a scheduled-call invitation
/// (fix382).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledCallCalendarRequested {
    /// The chat the invitation is in.
    pub chat: ChatId,
    /// The invitation message's id, so adding twice adds once.
    pub message_id: String,
    /// The scheduled call to put on the calendar.
    pub call: ScheduledCall,
}

impl EventEmitter<ScheduledCallCalendarRequested> for ConversationView {}

/// The user clicked a phone number in a message, to chat with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatRequested {
    /// The number's phone-number address.
    pub phone: ChatId,
}

impl EventEmitter<ChatRequested> for ConversationView {}

/// The user clicked a WhatsApp link in a message (fix456):
/// open it here, as a pasted one opens, not in the browser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhatsAppLinkRequested(pub natizap_protocol::WhatsAppLink);

impl EventEmitter<WhatsAppLinkRequested> for ConversationView {}

/// The user backed out of leaving a recording behind (fix419):
/// show the chat it belongs to again, recording still under way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordingReturnRequested {
    /// The chat the recording belongs to.
    pub chat: OpenChat,
}

impl EventEmitter<RecordingReturnRequested> for ConversationView {}

impl EventEmitter<ContactsRequested> for ConversationView {}

impl EventEmitter<ChatClosed> for ConversationView {}
impl EventEmitter<MediaBrowserChanged> for ConversationView {}
impl EventEmitter<MaximizeToggled> for ConversationView {}

impl EventEmitter<MuteRequested> for ConversationView {}

impl EventEmitter<StickerFavoriteToggled> for ConversationView {}

/// The message the next one will reply to, as the composer shows it.
#[derive(Debug, Clone)]
struct Replying {
    reply: Reply,
    author: SharedString,
    color: Tint,
}

impl ConversationView {
    /// Hands this conversation the account's topics (fix467).
    pub fn set_topics(&mut self, topics: Entity<TopicBook>, cx: &mut Context<Self>) {
        self.topics = Some(topics);
        cx.notify();
    }

    /// Creates a view that follows `log`'s open chat.
    pub fn new(
        log: Entity<MessageLog>,
        pane: Pane,
        pictures: Entity<ProfilePictures>,
        spelling: Entity<Spelling>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&pictures, |_, _, cx| cx.notify()).detach();
        let messages = ListState::new(0, ListAlignment::Bottom, px(600.0));
        Self::watch_scroll(&messages, cx);
        Self::restore_drafts(&log, cx);
        let composer = cx.new(|cx| {
            TextInput::new("Message", cx)
                .wrapping()
                .menu_from_owner()
                .accepting_pasted_files()
        });
        let reminder_at = cx.new(|cx| TextInput::new("2026-12-31 09:00", cx));
        let rename_input = cx.new(|cx| TextInput::new("New file name", cx));
        let note_input = cx.new(|cx| TextInput::new("Note", cx).wrapping());
        let topic_input = cx.new(|cx| TextInput::new("New wallet name", cx));
        let topic_note_input = cx.new(|cx| TextInput::new("Add Note", cx).wrapping());
        let reminder_picker = cx.new(|_| DateTimePicker::soon());
        let (emoji_picker, reaction_emojis) = Self::emoji_pickers(window, cx);
        // The send button turns into a microphone when the field empties,
        // and an `@` offers the group's members.
        cx.observe(&composer, |this, _, cx| {
            this.draft_typed(cx);
            this.follow_mention(cx);
            this.check_spelling(cx);
            cx.notify();
        })
        .detach();
        // Checked again as the dictionaries load or learn a word, and as
        // the setting turns it on or off.
        cx.observe(&spelling, |this, _, cx| this.check_spelling(cx))
            .detach();
        cx.subscribe(&composer, |this, _, clicked: &ContextClicked, cx| {
            this.offer_corrections(clicked, cx);
        })
        .detach();
        cx.subscribe_in(&composer, window, |this, _, _: &Submitted, window, cx| {
            this.send(window, cx);
        })
        .detach();
        cx.subscribe_in(
            &composer,
            window,
            |_, _, pasted: &FilesPasted, window, cx| {
                Self::stage_pasted(pasted, window, cx);
            },
        )
        .detach();
        cx.observe_in(&log, window, |this, log, window, cx| {
            this.follow(&log, window, cx);
            this.check_spelling(cx);
            this.settle_carousel(cx);
        })
        .detach();
        cx.subscribe(&log, |this, _, failed: &SendFailed, cx| {
            let problem = format!("{} {}", cx.tr("Could not send:"), failed.reason);
            this.show_problem(problem.into(), cx);
        })
        .detach();
        cx.subscribe(&log, |this, _, ready: &SoundReady, cx| {
            this.voices.downloaded(&ready.message_id, &ready.file);
            this.keep_ticking(cx);
        })
        .detach();
        cx.subscribe(&log, |this, _, failed: &SoundFailed, cx| {
            this.voices.failed(&failed.message_id);
            cx.notify();
        })
        .detach();
        // A document the reader reads, here or just downloaded, opens
        // in a reader tab rather than the system's app.
        cx.subscribe(&log, |this, _, done: &RedownloadDone, cx| {
            this.show_media_notice(
                if done.ok {
                    "New copy saved beside your file — both kept"
                } else {
                    "Redownload failed — your file was kept as it is"
                },
                cx,
            );
        })
        .detach();
        cx.subscribe(&log, |this, _, ready: &DocumentReady, cx| {
            let name = ready
                .file
                .file_name()
                .map(|name| crate::media::shown_name(&name.to_string_lossy()).to_owned())
                .unwrap_or_else(|| "Document".to_owned());
            // The attachment this document was asked to open
            // from, when it is the one that landed: it names
            // the message for the viewer's Reply, Forward and
            // Go to message, which the file alone cannot.
            let media = this
                .pending_document
                .take()
                .filter(|media| media.fetch.message_id == ready.message_id);
            // Only the document asked into a tab goes there; a
            // different one landing first opens as it always did
            // and the ask stays waiting for its own.
            let asked_tab = this.pending_document_tab && media.is_some();
            if asked_tab {
                this.pending_document_tab = false;
                let source = this.log.read(cx).open_chat(this.pane).cloned();
                cx.emit(DocumentTabRequested {
                    name,
                    file: ready.file.clone(),
                    media: media.map(DocumentMedia),
                    source,
                });
            } else {
                this.open_document(name, ready.file.clone(), media, cx);
            }
        })
        .detach();
        // Which GIFs are favorites, for the menus of the GIFs in chats.
        cx.defer_in(window, |this, _, cx| this.load_gifs(cx));
        Self {
            log,
            pane,
            tiling: Tiling::Alone,
            files_dragged: FilesDragged::default(),
            pending_drop: None,
            pending_private_reply: None,
            pending_prefill: None,
            agents: HashMap::new(),
            header_notes: None,
            invite_joins: Arc::new(HashMap::new()),
            plans: Vec::new(),
            pictures,
            composer,
            messages,
            shown_chat: None,
            replying: None,
            thread: None,
            editing: EditState::Idle,
            drafts: Drafts::default(),
            swapping_drafts: false,
            marking: None,
            places: Places::default(),
            unread: UnreadBand::default(),
            reacting: None,
            tray: Tray::default(),
            emoji_picker,
            voices: Voices::default(),
            voice_queue: std::collections::VecDeque::new(),
            voice_from: None,
            ticking: false,
            message_popup: None,
            rename_input,
            rename_error: None,
            note_input,
            topics: None,
            topic_input,
            topic_warn: false,
            topic_dup: None,
            topic_drop: false,
            topic_chosen: std::collections::HashSet::new(),
            topic_note_input,
            pinned_index: 0,
            pinned_list: false,
            reaction_picker: None,
            attach_at: None,
            later_at: None,
            reminder_at,
            reminder_bad: false,
            reminder_picker,
            later_picker: None,
            later_repeat: None,
            reminder_repeat: None,
            spelling: Spellcheck::new(spelling),
            suggesting: suggesting::Suggesting::default(),
            info: None,
            quick_lit: 0,
            poll_draft: None,
            votes_shown: None,
            selection: None,
            hovered_link: None,
            hovered_bubble: None,
            arrivals: Arrivals::default(),
            going_to: None,
            flash: None,
            viewing: None,
            pdf: None,
            pending_document: None,
            pending_document_tab: false,
            reader_in_tab: false,
            carousel: None,
            wallet_preview: false,
            find: None,
            contact_filter: None,
            shown_items: Arc::from([]),
            away_from_end: false,
            chat_menu: None,
            exporting: None,
            pending_thumbnail: None,
            thumbnail_generation: 0,
            recorder: None,
            recording_for: None,
            pending_voice: None,
            paused_listen: None,
            paused_listen_round: 0,
            recording_prompt: None,
            shown_open: None,
            mic_problem: None,
            copied: false,
            media_notice: None,
            dictation: Dictation::default(),
            sticker_picker: None,
            favorite_stickers: HashSet::new(),
            sending: None,
            sending_minimized: false,
            photo_drafts: Vec::new(),
            photo_draft_open: None,
            saving_photo_draft: false,
            auto_draft_gen: 0,
            auto_draft_schedule: 0,
            auto_draft_pending: Vec::new(),
            auto_draft_saved: None,
            draft_limit_warning: false,
            editing_photo: None,
            browsing: None,
            refocus: false,
            mentions: mentions::Mentions::default(),
            gif_tray: gif_tab::GifTray::new(cx),
            notes: notes::Notes::default(),
            noting: note_recorder::Noting::default(),
            summing: None,
            reaction_emojis,
            blur: blur::BlurState::default(),
        }
    }

    fn follow(&mut self, log: &Entity<MessageLog>, window: &mut Window, cx: &mut Context<Self>) {
        let (open, open_whole, unread, items) = {
            let log = log.read(cx);
            let open_whole = log.open_chat(self.pane).cloned();
            let open = open_whole
                .as_ref()
                .map(|chat| SharedString::from(chat.id.as_str().to_owned()));
            let unread = log.open_chat(self.pane).map_or(0, |chat| chat.unread);
            (open, open_whole, unread, log.shared_items(self.pane))
        };
        let ids = items.iter().filter_map(|item| match item {
            Item::Bubble(bubble) => Some(&bubble.id),
            Item::Day(_) | Item::PinnedNotice(_) | Item::Note(_) => None,
        });
        if open == self.shown_chat {
            self.arrivals.saw(ids, Instant::now());
        } else {
            self.arrivals.reset(ids);
        }
        let same_chat = open == self.shown_chat;
        if !same_chat {
            // Leaving the chat an active recording belongs to
            // asks keep or discard (fix419), instead of the
            // recording bar silently following into the new
            // chat. The question stands over the chat moved to;
            // backing out of it returns. A kept voice draft
            // (fix427) never asks: it simply waits, previewed
            // only in its own chat on returning there.
            let active_recording = self
                .recorder
                .is_some()
                .then_some(self.recording_for.as_ref())
                .flatten();
            if let Some(left_whole) = self.shown_open.clone()
                && recorder::leaving_prompts(
                    active_recording,
                    &left_whole.id,
                    open_whole.as_ref().map(|chat| &chat.id),
                )
            {
                self.recording_prompt = Some(left_whole);
            }
            let left = std::mem::replace(&mut self.shown_chat, open);
            let opened = self.shown_chat.clone();
            self.swap_drafts(left.clone(), opened.as_ref(), window, cx);
            self.apply_prefill(window, cx);
            self.swap_places(left.clone(), opened.as_ref());
            self.unread.opened(unread);
            self.header_notes = None;
            self.summing = None;
            self.marking = None;
            self.info = None;
            self.replying = None;
            self.pinned_index = 0;
            self.pinned_list = false;
            self.thread = None;
            self.reacting = None;
            self.tray.close();
            // The files and the media window were for the chat left
            // behind: what was staged there stays as its draft, kept
            // automatically, and its bar offers it on return.
            self.flush_preview_draft(left.as_ref().map(SharedString::as_str), cx);
            self.sending = None;
            self.sending_minimized = false;
            self.photo_draft_open = None;
            self.auto_draft_saved = None;
            self.draft_limit_warning = false;
            self.photo_drafts = Vec::new();
            self.refresh_photo_drafts(cx);
            if self.browsing.take().is_some() {
                cx.emit(MediaBrowserChanged);
            }
            self.find = None;
            self.contact_filter = None;
            // A voice note keeps playing across chats, with its
            // player bar above the tabs; only its own controls, a
            // video note, or the end of its chain stop it.
            self.stop_note(cx);
            self.discard_note(cx);
            // A newly opened chat is where the user is about to type.
            // If the chat left behind had files staged, the composer
            // was not drawn there, so also refocus at the next draw,
            // when this chat's composer is on screen.
            let focus: FocusHandle = self.composer.focus_handle(cx);
            window.focus(&focus, cx);
            self.refocus = true;
        }
        self.shown_open = open_whole;
        // Files dropped on this chat's row in the list stage now that
        // it is the shown chat, after the draft swap above.
        if let Some((person, bubble)) = self.pending_private_reply.take() {
            let addresses = log
                .read(cx)
                .open_chat(self.pane)
                .map(|chat| chat.addresses.clone())
                .unwrap_or_default();
            if addresses.contains(&person) {
                self.set_replying(&bubble, cx);
            } else if !same_chat {
                // Another chat opened instead: the private
                // reply is dropped, never quoted elsewhere.
            } else {
                self.pending_private_reply = Some((person, bubble));
            }
        }
        if let Some((chat, paths)) = self.pending_drop.take() {
            if self.shown_chat.as_ref() == Some(&chat) {
                self.stage(paths, None, window, cx);
            } else {
                self.pending_drop = Some((chat, paths));
            }
        }
        let items = self.contact_filtered(items);
        self.refill(items, same_chat);
        self.auto_translate_open(cx);
        self.keep_going(cx);
        cx.notify();
    }
}

impl ConversationView {
    /// Makes the next message a reply to `bubble`'s, without
    /// moving the keyboard: a reply made once its chat has
    /// opened and shown the message (Reply in a viewer opened
    /// from the all-chats window) has no press to focus from,
    /// so the next draw's refocus puts the keyboard in the
    /// composer instead.
    pub(super) fn set_replying(&mut self, bubble: &Bubble, cx: &mut Context<Self>) {
        self.cancel_edit(cx);
        let reply = bubble.reply.clone();
        let (author, color) = match (&reply.sender, &bubble.sender) {
            (None, _) => (cx.tr("You").into(), Tint::Accent),
            (Some(_), Some(group_sender)) => (group_sender.name.clone(), group_sender.color),
            (Some(sender), None) => {
                let title = self
                    .log
                    .read(cx)
                    .open_chat(self.pane)
                    .map(|chat| chat.title.clone());
                (title.unwrap_or_default(), Tint::person(sender.as_str()))
            }
        };
        self.replying = Some(Replying {
            reply,
            author,
            color,
        });
        self.refocus = true;
        cx.notify();
    }

    /// Makes the next message a reply to `bubble`'s, and puts the
    /// keyboard in the composer so the reply can be written at once,
    /// however the reply was picked: the menu, the hover button, a
    /// double click, the thread panel or the keyboard.
    pub(crate) fn reply_to(
        &mut self,
        bubble: &Bubble,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_replying(bubble, cx);
        window.focus(&self.composer.focus_handle(cx), cx);
        // Some ways of picking a reply run on the press itself —
        // a double click on the row, a menu row — and the press
        // goes on to the window's own focus handling after this,
        // which took the keyboard straight back out of the
        // composer. Focus again once the press has finished
        // (deferred) and at the next draw (`refocus`), so the
        // keyboard lands in the composer however the reply was
        // picked: hover button, menu, double click, thread panel,
        // carousel or keyboard.
        self.refocus = true;
        cx.defer_in(window, |this, window, cx| {
            window.focus(&this.composer.focus_handle(cx), cx);
        });
        cx.notify();
    }

    /// Replies privately to `bubble`'s author: opens their
    /// own chat with the group message quoted (fix347).
    pub(crate) fn reply_privately(&mut self, bubble: &Bubble, cx: &mut Context<Self>) {
        let Some(sender) = &bubble.sender else { return };
        if !bubble.chat.is_group() || bubble.from_me {
            return;
        }
        let mut bubble = bubble.clone();
        bubble.reply.quoted_chat = Some(bubble.chat.clone());
        let person = sender.profile.clone();
        self.pending_private_reply = Some((person.clone(), bubble));
        cx.emit(ChatRequested { phone: person });
        cx.notify();
    }

    /// Opens an attachment, downloading it first: videos in the carousel,
    /// anything else as the system or its bubble plays it.
    pub(crate) fn open_media(&mut self, media: &MediaView, cx: &mut Context<Self>) {
        // A file whose download already failed has nothing to open:
        // say why, floating, instead of a viewer that does nothing.
        if self.media_refused(media, cx) {
            return;
        }
        if media.fetch.kind == ContentKind::Video {
            self.view_media(media, cx);
            return;
        }
        // Only a document the reader reads lands in it here; another
        // document opens in the system's app and must not leave its
        // name waiting for a later document's arrival.
        if media.fetch.kind == ContentKind::Document
            && media
                .fetch
                .media
                .file_name
                .as_deref()
                .is_some_and(|name| crate::office::DocumentKind::of_name(name).is_some())
        {
            self.pending_document = Some(media.clone());
        }
        let (fetch, file) = (media.fetch.clone(), media.file.clone());
        self.log
            .update(cx, |log, cx| log.open_media(fetch, file.as_deref(), cx));
    }

    /// Opens a document attachment in a main tab like a chat's,
    /// downloading it first: when it lands the window is asked for
    /// the tab instead of the reader dialog opening here.
    pub(crate) fn open_media_in_tab(&mut self, media: &MediaView, cx: &mut Context<Self>) {
        if self.media_refused(media, cx) {
            return;
        }
        let readable = media.fetch.kind == ContentKind::Document
            && media
                .fetch
                .media
                .file_name
                .as_deref()
                .is_some_and(|name| crate::office::DocumentKind::of_name(name).is_some());
        if !readable {
            self.open_media(media, cx);
            return;
        }
        self.pending_document = Some(media.clone());
        self.pending_document_tab = true;
        let (fetch, file) = (media.fetch.clone(), media.file.clone());
        self.log
            .update(cx, |log, cx| log.open_media(fetch, file.as_deref(), cx));
    }

    /// Closes the quick reactions, the emoji picker, the speed menu and
    /// the attach menu.
    pub(crate) fn close_popups(&mut self, cx: &mut Context<Self>) {
        let menu_was_open = self.voices.close_speed_menu();
        let picker_was_open = self.reaction_picker.take().is_some();
        let attach_was_open = self.attach_at.take().is_some() | self.later_at.take().is_some();
        if self.reacting.is_some()
            || self.tray.is_open()
            || menu_was_open
            || picker_was_open
            || attach_was_open
        {
            self.reacting = None;
            self.tray.close();
            cx.notify();
        }
    }

    /// Says in the header when AI agents work in the open chat and how:
    /// "Claude Code is reading…", by any address of the chat.
    pub fn set_agents_at_work(
        &mut self,
        agents: HashMap<ChatId, SharedString>,
        cx: &mut Context<Self>,
    ) {
        if self.agents != agents {
            self.agents = agents;
            cx.notify();
        }
    }

    /// Dismisses a question open over the conversation, as pressing
    /// outside it or its cancel answer does; says whether one was
    /// open. Escape reaches here when the keyboard is not inside
    /// the dialog itself, which answers Escape on its own.
    fn close_dialog(&mut self, cx: &mut Context<Self>) -> bool {
        // Backing out of the recording question stays with the
        // recording (fix419): it is never thrown away by a
        // dismissal.
        if self.recording_prompt.is_some() {
            self.stay_with_recording(cx);
            return true;
        }
        let closed = if self
            .marking
            .as_mut()
            .is_some_and(|marking| std::mem::take(&mut marking.deleting))
        {
            true
        } else if std::mem::take(&mut self.dictation.asking)
            || self.later_picker.take().is_some()
            || self.poll_draft.take().is_some()
            || self.votes_shown.take().is_some()
            || self.exporting.take().is_some()
        {
            true
        } else {
            false
        };
        if closed {
            cx.notify();
        }
        closed
    }

    /// Backs out of whatever is open, innermost first: a question, a
    /// message's menu, popups, panels, the selected text, then the
    /// reply being composed. Returns whether anything was open;
    /// escape and the back button both use it.
    pub fn step_back(&mut self, cx: &mut Context<Self>) -> bool {
        if self.editing_photo.is_some() {
            // The editor answers Escape itself; the carousel hidden
            // under it must not close first.
            return true;
        }
        if self.close_dialog(cx) {
            // A question over the conversation was answered by
            // backing out of it; what it asked about stays as it was.
        } else if self.close_corrections(cx) {
            // The composer's menu was open.
        } else if self
            .carousel
            .as_mut()
            .is_some_and(|carousel| carousel.scan.take().is_some())
        {
            // The scan panel closes before the viewer under it.
            if let Some(carousel) = self.carousel.as_mut() {
                carousel.scan_input = None;
                carousel.scanning = gpui::Task::ready(());
            }
            cx.notify();
        } else if self.pdf.is_some() {
            // The document reader answers Escape before what is under
            // it, closing every tab and deleting their drawn pages.
            self.close_reader(cx);
        } else if self.carousel.is_some() {
            self.close_carousel(cx);
        } else if self.viewing.take().is_some() || self.browsing.take().is_some() {
            cx.emit(MediaBrowserChanged);
            cx.notify();
        } else if self.sending.is_some() && !self.sending_minimized {
            // Backing out of the preview minimizes it to the Photo
            // draft bar, as its minimize button does: what is
            // staged stays staged and its draft is kept now, not
            // on the debounce. Minimized already, Escape falls
            // through to whatever else is open, and never throws
            // the staged files away.
            let chat = self.shown_chat.clone();
            self.flush_preview_draft(chat.as_ref().map(SharedString::as_str), cx);
            self.sending_minimized = true;
            // The composer returns under the bar; it was not drawn
            // under the preview, so it takes the keyboard back at
            // the next draw rather than now.
            self.refocus = true;
            cx.notify();
        } else if self.thread.take().is_some() {
            cx.notify();
        } else if self.info.take().is_some() {
            cx.notify();
        } else if self.pinned_list {
            self.pinned_list = false;
            cx.notify();
        } else if self.message_popup.is_some() {
            self.close_message_popup(cx);
        } else if self.voices.close_speed_menu() {
            cx.notify();
        } else if self.reacting.is_some()
            || self.tray.is_open()
            || self.reaction_picker.is_some()
            || self.attach_at.is_some()
            || self.later_at.is_some()
        {
            self.close_popups(cx);
        } else if self.contact_filter_back(cx) {
            // The contact picker, then the filter itself, closed.
        } else if self.end_marking(cx)
            || self.selection.take().is_some()
            || self.replying.take().is_some()
            || self.cancel_edit(cx)
        {
            cx.notify();
        } else {
            return false;
        }
        true
    }

    /// Votes for `options` on the poll `ballot` is for.
    pub(crate) fn vote(&mut self, ballot: &Ballot, options: Vec<String>, cx: &mut Context<Self>) {
        self.log.update(cx, |log, cx| log.vote(ballot, options, cx));
    }
}

impl Render for ConversationView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        // A wallet Preview (fix510) draws only the viewer over
        // the Wallet: no chat behind it, and closing the viewer
        // returns to the Wallet, never to Chats.
        if self.wallet_preview {
            if self.carousel.is_none()
                && self.pdf.is_none()
                && self.viewing.is_none()
                && self.pending_document.is_none()
            {
                self.wallet_preview = false;
            } else {
                return div()
                    .size_full()
                    .relative()
                    .children(self.picture_viewer(window, cx))
                    .children(self.pdf_viewer(window, cx))
                    .children(if self.editing_photo.is_none() {
                        self.carousel_view(window, cx)
                    } else {
                        None
                    })
                    .children(self.photo_editor_view(window, cx))
                    .children(self.media_notice_pill(window, cx))
                    .into_any_element();
            }
        }
        self.gif_tray.retired.free(window);
        // An edit given up, or a refused one reopening (fix443):
        // the composer is refilled with the draft from before the
        // edit, or with the refused edit's own text.
        if let Some(text) = self.editing.take_refill() {
            self.composer.update(cx, |composer, cx| {
                composer.clear(window, cx);
                if !text.is_empty() {
                    composer.insert(&text, window, cx);
                }
            });
        }
        // While messages are being marked the marking bar stands
        // where the composer would, and while files are staged the
        // composer is not drawn at all: keep the refocus waiting
        // until the composer is drawn again, or it focuses a field
        // that is not on screen and the keyboard is lost.
        if self.marking.is_none()
            && (self.sending.is_none() || self.sending_minimized)
            && std::mem::take(&mut self.refocus)
        {
            window.focus(&self.composer.focus_handle(cx), cx);
        }
        let open = self
            .log
            .read(cx)
            .open_chat(self.pane)
            .map(|chat| chat.id.clone());
        let picture = open.and_then(|chat| {
            self.pictures
                .update(cx, |pictures, cx| pictures.picture(&chat, cx))
        });
        let log = self.log.read(cx);
        let members = log.members_line(self.pane, cx);
        let presence = log.presence_line(self.pane, cx);
        if self.reader_in_tab && self.pdf.is_some() {
            // A document's main tab: the reader is the pane, as a
            // chat is in its tab, not a dialog over the chat.
            return div()
                .size_full()
                .relative()
                .bg(rgb(theme.pane))
                .children(self.pdf_viewer(window, cx))
                .children(self.media_notice_pill(window, cx))
                .into_any_element();
        }
        let Some(chat) = log.open_chat(self.pane).cloned() else {
            // No chat open: the app shows its own empty state, but a
            // window opened over this pane (the all-chats media
            // browser from the rail, say) still shows here, and
            // what it opens over itself.
            return div()
                .size_full()
                .relative()
                .bg(rgb(theme.pane))
                .children(self.picture_viewer(window, cx))
                .children(self.carousel_view(window, cx))
                .children(self.pdf_viewer(window, cx))
                .children(self.photo_editor_view(window, cx))
                .children(self.media_notice_pill(window, cx))
                .into_any_element();
        };
        let pinned = log.pinned(self.pane).to_vec();
        if pinned.is_empty() {
            self.pinned_index = 0;
            self.pinned_list = false;
        } else if self.pinned_index >= pinned.len() {
            self.pinned_index = pinned.len() - 1;
        }
        let banners = log.store_banners();
        let date_filtered = log.date_filter(self.pane).is_some();
        drop(log);
        // Each store banner carries the Copy diagnostics button
        // its text asks for, so the report is one press away
        // where the warning shows.
        let banner_rows: Vec<Div> = banners
            .into_iter()
            .enumerate()
            .map(|(index, reason)| {
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_4()
                    .py_2()
                    .bg(rgb(theme.raised))
                    .border_t_1()
                    .border_color(rgb(theme.line))
                    .text_sm()
                    .text_color(rgb(theme.text))
                    .child(div().flex_1().min_w_0().child(reason))
                    .child(
                        Button::new(SharedString::from(format!(
                            "store-banner-diagnostics-{index}"
                        )))
                        .label(cx.tr("Copy diagnostics"))
                        .variant(ButtonVariant::Ghost)
                        .on_click(cx.listener(|this, _, _, cx| this.copy_diagnostics(cx))),
                    )
            })
            .collect();
        let agent = chat
            .addresses
            .iter()
            .find_map(|address| self.agents.get(address).cloned());
        let inset = top_inset(
            self.find.is_some(),
            !pinned.is_empty(),
            self.contact_filter_inset(&chat.title, cx),
            date_filtered,
        );
        let messages = self.message_list(&chat.id, inset, window, cx);
        // The privacy blur's area: hovering it reveals what it hides,
        // and its cover sits over the messages while they are blurred.
        let messages = div()
            .id(SharedString::from(format!(
                "blur-area-{}",
                self.pane.number()
            )))
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.blur_hovered(*hovered, cx);
            }))
            .child(messages)
            .children(self.blur_cover(cx));
        let buttons = self.pane_buttons(cx);
        let header = header(
            &chat,
            picture,
            members,
            presence,
            agent,
            self.header_notes.as_ref(),
            buttons,
            self.blur.name_hidden(),
            self.filtering_by_contact() || date_filtered,
            cx,
        );
        let header = self.dragging_pane(header, chat.title.clone());

        div()
            .size_full()
            .relative()
            .group("conversation")
            .flex()
            .flex_col()
            .bg(rgb(theme.pane))
            // The replies panel sits beside the conversation,
            // not over its messages: reserve its strip.
            .when(self.thread.is_some(), |pane| pane.pr(px(340.0)))
            .map(|pane| self.takes_files(pane, cx))
            // Ctrl+C with bubble text highlighted copies that text,
            // caught on the way down before the composer's own Copy
            // action can take the shortcut (or lose it): the
            // highlighted stretch is what the user means.
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                let key = &event.keystroke;
                if key.key == "c" && key.modifiers.secondary(cx) && this.selected_text(cx).is_some()
                {
                    cx.stop_propagation();
                    this.copy_shortcut(cx);
                }
            }))
            .on_key_down(cx.listener(Self::key_down))
            .on_action(cx.listener(|this, _: &FindInChat, window, cx| this.open_find(window, cx)))
            .on_action(
                cx.listener(|this, _: &natizap_ui::text_input::Copy, _, cx| {
                    this.copy_shortcut(cx);
                }),
            )
            .on_action(
                cx.listener(|this, action, window, cx| this.reply_earlier(action, window, cx)),
            )
            .on_action(cx.listener(|this, action, window, cx| this.reply_later(action, window, cx)))
            .on_action(cx.listener(|this, action, _, cx| this.copy_chosen(action, cx)))
            .on_action(cx.listener(|this, action, _, cx| this.react_chosen(action, cx)))
            .on_action(cx.listener(|this, action, _, cx| this.star_chosen(action, cx)))
            .on_action(cx.listener(|this, action, _, cx| this.forward_chosen(action, cx)))
            .on_action(cx.listener(|this, action, _, cx| this.delete_chosen(action, cx)))
            .on_action(cx.listener(|this, _: &SumUpChat, _, cx| this.sum_up(cx)))
            .map(|pane| {
                if let Some(preview) = self.sending.clone().filter(|_| !self.sending_minimized) {
                    // Pasted, dropped or picked files wait in a panel
                    // inside this chat's borders, under the header:
                    // capped both ways, the picture fitted inside it,
                    // caption and options always showing. The main
                    // composer and its icon row are not drawn while
                    // files are staged (below): the preview's own
                    // caption field is where the user writes, and the
                    // composer — draft text, reply and edit bars
                    // included, all kept in state — returns exactly
                    // as it was when the preview closes. Minimized,
                    // the preview is not drawn here at all: the
                    // conversation shows, the composer and its icons
                    // work under the Photo draft bar, and Open on
                    // that bar brings this panel back as it was.
                    pane.child(header_alone(header)).child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .px_4()
                            .py_2()
                            .child(
                                div()
                                    .w_full()
                                    .h_full()
                                    .min_w_0()
                                    .min_h_0()
                                    .max_w(px(720.0))
                                    .max_h(px(640.0))
                                    .rounded_xl()
                                    .overflow_hidden()
                                    .border_1()
                                    .border_color(rgb(theme.line))
                                    .bg(rgb(theme.pane))
                                    .child(preview),
                            ),
                    )
                } else {
                    pane.child(self.under_glass(header, messages, &pinned, &chat.title, cx))
                }
            })
            .children(banner_rows)
            .children(self.draft_limit_warning.then(|| {
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_4()
                    .py_2()
                    .bg(rgb(theme.raised))
                    .border_t_1()
                    .border_color(rgb(theme.line))
                    .text_sm()
                    .text_color(rgb(theme.text))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(cx.tr(crate::photo_drafts::DRAFT_LIMIT_WARNING)),
                    )
                    .child(
                        Button::new("draft-limit-warning-close")
                            .label(cx.tr("Close"))
                            .variant(ButtonVariant::Ghost)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.draft_limit_warning = false;
                                cx.notify();
                            })),
                    )
            }))
            .children(self.typing_note(cx))
            // No composer (or marking bar standing in for it) while
            // the preview panel shows: no empty strip is left under
            // it, which takes the freed height instead. Minimized,
            // the composer returns in full under the Photo draft
            // bar — typing, sending text and every icon work while
            // the files stay staged.
            .children(if self.sending.is_none() || self.sending_minimized {
                Some(match self.marking_bar(cx) {
                    Some(bar) => bar.into_any_element(),
                    None => self.composer(window, cx).into_any_element(),
                })
            } else {
                None
            })
            .children(self.files_dragged.zone(theme, cx))
            .children(self.message_popup(cx))
            .children(self.marking_dialog(cx))
            .children(self.info_dialog(window, cx))
            .children(self.dictate_dialog(cx))
            .children(self.reaction_picker(cx))
            .children(self.attach_menu(cx))
            .children(self.later_menu(cx))
            .children(self.later_dialog(cx))
            .children(self.corrections_menu(cx))
            .children(self.poll_dialog(window, cx))
            .children(self.votes_dialog(window, cx))
            .children(self.picture_viewer(window, cx))
            .children(self.pdf_viewer(window, cx))
            // Editing hides the carousel (its state kept, back on
            // close) so it cannot paint over the editor or steal
            // its keyboard.
            .children(if self.editing_photo.is_none() {
                self.carousel_view(window, cx)
            } else {
                None
            })
            .children(self.photo_editor_view(window, cx))
            .children(self.thread_panel(cx))
            .children(self.chat_menu(cx))
            .children(self.export_dialog(cx))
            .children(self.recording_dialog(cx))
            .children(self.media_notice_pill(window, cx))
            .into_any_element()
    }
}

impl ConversationView {
    /// Copies the diagnostics report (version, system, this
    /// store's banners and notes, the log's tail, identifiers
    /// scrubbed) to the clipboard, building it off the UI thread
    /// because it reads the log file.
    pub(crate) fn copy_diagnostics(&mut self, cx: &mut Context<Self>) {
        let extra = self.log.read(cx).diagnostics_lines();
        let building = cx.background_spawn(async move { natizap_ui::diagnostics_text(&extra) });
        cx.spawn(async move |this, cx| {
            let text = building.await;
            let _ = this.update(cx, |this, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                this.show_copied(cx);
            });
        })
        .detach();
    }

    /// Calls the open chat back, with the camera on (`video`) or not, as a
    /// call's bubble does when clicked; a group's call rings its members.
    pub(crate) fn call_back(&mut self, video: bool, cx: &mut Context<Self>) {
        let Some(chat) = self
            .log
            .read(cx)
            .open_chat(self.pane)
            .map(|chat| chat.id.clone())
        else {
            return;
        };
        cx.emit(CallRequested { peer: chat, video });
    }

    /// Joins `call` by its link, as its invitation card's Join call
    /// button does (fix382); no link, no join to ask for.
    pub(crate) fn join_scheduled(&mut self, call: &ScheduledCall, cx: &mut Context<Self>) {
        let (Some(link), Some(chat)) = (
            call.join_link.clone(),
            self.log
                .read(cx)
                .open_chat(self.pane)
                .map(|chat| chat.id.clone()),
        ) else {
            return;
        };
        cx.emit(ScheduledCallJoinRequested {
            peer: chat,
            link,
            video: call.video,
            approval_required: call.approval_required,
        });
    }

    /// Asks to join the group `invite` names, as its card's Join row
    /// does (fix445), with `inviter` -- who sent it, the admin
    /// WhatsApp's V4 join joins with, never the chat it arrived in
    /// when that is a group. The card says Joining until the answer
    /// comes back through [`ConversationView::invite_joined`].
    pub fn join_invite(
        &mut self,
        message_id: &str,
        invite: &GroupInvite,
        inviter: &ChatId,
        cx: &mut Context<Self>,
    ) {
        if matches!(
            self.invite_joins.get(message_id),
            Some(InviteJoin::Joining | InviteJoin::Joined | InviteJoin::Pending)
        ) {
            return;
        }
        Arc::make_mut(&mut self.invite_joins).insert(message_id.to_owned(), InviteJoin::Joining);
        cx.notify();
        cx.emit(GroupInviteJoinRequested {
            message_id: message_id.to_owned(),
            inviter: inviter.clone(),
            group: invite.group.clone(),
            code: invite.code.clone(),
            expiration: invite.expiration,
            name: invite.name.clone(),
        });
    }

    /// How joining from the invitation in `message_id` ended, as the
    /// app found it (fix445): the card says so, and a refusal stays
    /// on it above a fresh Join row.
    pub fn invite_joined(
        &mut self,
        message_id: &str,
        joined: Result<JoinOutcome, ActionError>,
        cx: &mut Context<Self>,
    ) {
        let join = match joined {
            Ok(JoinOutcome::Joined(_)) => InviteJoin::Joined,
            Ok(JoinOutcome::Pending(_)) => InviteJoin::Pending,
            Err(error) => InviteJoin::Failed(error.to_string()),
        };
        Arc::make_mut(&mut self.invite_joins).insert(message_id.to_owned(), join);
        cx.notify();
    }

    /// Sends a failed scheduled-call invitation again as itself,
    /// as its card's Send again row does (fix394) -- the same
    /// path the message menu's Send again takes (fix389), never
    /// the call's title as a plain text.
    pub(crate) fn send_scheduled_again(
        &mut self,
        message_id: &str,
        extra: Extra,
        cx: &mut Context<Self>,
    ) {
        let pane = self.pane;
        self.log.update(cx, |log, cx| {
            log.send_extra_again(pane, message_id.to_owned(), extra, cx);
        });
    }

    /// Puts `call` on the calendar, as its invitation card's Add to
    /// calendar button does (fix382).
    pub(crate) fn calendar_scheduled(
        &mut self,
        message_id: &str,
        call: &ScheduledCall,
        cx: &mut Context<Self>,
    ) {
        let Some(chat) = self
            .log
            .read(cx)
            .open_chat(self.pane)
            .map(|chat| chat.id.clone())
        else {
            return;
        };
        cx.emit(ScheduledCallCalendarRequested {
            chat,
            message_id: message_id.to_owned(),
            call: call.clone(),
        });
    }
}
