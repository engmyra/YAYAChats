use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::{App, AppContext as _, Context, Entity, SharedString, Task};
use natizap_protocol::Protocol;
use natizap_protocol::whatsapp_rust::prelude::{Event, EventKind};

use natizap_protocol::{
    Account, CallOutcome, CallRecord, ChatId, ContentKind, Disappearing, Marked, PersonName, Typing,
};
use natizap_ui::{Tr as _, fill, is_right_to_left};

use crate::book::{Chat, ChatBook, ChatChange, Mute, Preview, PreviewDelivery};
use crate::crm::CrmBook;
use crate::lid_asks::{LID_ASK_CAP, lid_ask_now, lid_asks_due, lid_asks_record};
use crate::store::{ChatStore, OwnerClaim};
use crate::sync::{CHAT_EVENTS, changes};

/// Time left between background business lookups, so they stay under
/// the contacts service's rate limit.
const BUSINESS_LOOKUP_GAP: Duration = Duration::from_secs(5);

/// How long an undisclosed address waits before its next pairing
/// ask this run, by asks already made this run: a minute, then
/// backing off. The cap itself is persisted across runs and
/// shared by every ask path (see `lid_asks`); this map only
/// paces this run and stops a disclosed address being asked
/// again before the next start.
fn lid_retry_gap(asks: i64) -> Duration {
    match asks {
        0 | 1 => Duration::from_secs(60),
        2 => Duration::from_secs(5 * 60),
        3 => Duration::from_secs(15 * 60),
        _ => Duration::from_secs(60 * 60),
    }
}

/// One address's pairing asks this run: how many, and when the
/// next may go out.
#[derive(Debug, Clone, Copy)]
struct LidAsk {
    asks: i64,
    retry_at: Instant,
}

/// One line of the chat list, ready to render.
#[derive(Debug, Clone)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "marked unread, pinned, muted and verified are independent facts \
              the list shows per chat"
)]
pub struct ChatRow {
    /// The chat's address.
    pub id: ChatId,
    /// Every address its messages may be filed under, `id` first.
    pub addresses: Arc<[ChatId]>,
    /// Name to show.
    pub title: SharedString,
    /// The latest message, prefixed with its author in groups, in English
    /// whatever the interface's language, as agents read it.
    pub preview: Option<SharedString>,
    /// The latest message as the row draws it, in the interface's language.
    pub(crate) said: Option<Said>,
    /// What the latest message was, when not text: a photo, a sticker…
    pub preview_kind: Option<ContentKind>,
    /// When the latest message was sent, in Unix seconds.
    pub sent_at: Option<i64>,
    /// The latest message's id and direction: exact history anchor.
    pub preview_id: Option<String>,
    pub preview_from_me: bool,
    /// The latest message's raw kind/text/author (fix560): the
    /// preview row is the only copy left when its bubble was
    /// lost (a store-fallback run kept messages in memory
    /// only while this preview persisted), so opening the
    /// chat can rebuild a missing text bubble from it.
    pub preview_text: Option<String>,
    pub preview_author: Option<String>,
    pub preview_author_id: Option<ChatId>,
    pub preview_deleted: bool,
    /// How far the latest message has gone, when this account sent
    /// it: the ticks at the left of the preview.
    pub(crate) preview_delivery: Option<PreviewDelivery>,
    /// Unread messages.
    pub unread: u32,
    /// Marked as unread by hand.
    pub marked_unread: bool,
    /// Pinned to the top.
    pub pinned: bool,
    /// Among the favorites the phone keeps.
    pub favorite: bool,
    /// Notifications silenced.
    pub muted: bool,
    /// How long the chat stays muted, when it is: forever, or
    /// until a Unix time in seconds.
    pub mute: Option<Mute>,
    /// A business WhatsApp vouches for, shown with a seal.
    pub verified: bool,
    /// WhatsApp was already asked whether it is a business.
    pub(crate) looked_up: bool,
    /// Known to be a business, seal or not.
    pub(crate) business: bool,
    /// How long new messages last, when they disappear.
    pub disappearing: Option<Disappearing>,
    /// Whether its files download on their own: `None` follows the
    /// account setting, `Some(true)` always, `Some(false)` never.
    pub auto_download: Option<bool>,
    /// Snoozed on this computer until this Unix time, when it is.
    pub snoozed_until: Option<i64>,
    /// Locked on this computer, behind the app lock: it stays in
    /// the list with its preview hidden until the password opens it
    /// for the session.
    pub locked: bool,
    /// Archived, whether locked or not.
    pub archived: bool,
    /// Blurred on this computer until hovered.
    pub blurred: bool,
}

/// A search query prepared once: lowered words and digits.
pub(crate) struct PreparedQuery {
    words: Vec<String>,
    digits: String,
    number: bool,
}

impl PreparedQuery {
    pub(crate) fn new(query: &str) -> Self {
        let query = query.trim().to_lowercase();
        let digits: String = query.chars().filter(char::is_ascii_digit).collect();
        let number = digits.len() >= 3
            && query
                .chars()
                .all(|c| c.is_ascii_digit() || " +-()".contains(c));
        Self {
            words: query.split_whitespace().map(str::to_owned).collect(),
            digits,
            number,
        }
    }
}

impl ChatRow {
    /// Whether the chat answers a search for `query`: every word of it is
    /// in the name, ignoring case and in any order, or, for a number, its
    /// phone number holds the digits. One word behaves as it always did;
    /// two or more used to be matched as one run of text, so "ZTE Li" and
    /// "Li Zhengmao" found neither a name saved as "Li Zhengmao ZTE".
    #[must_use]
    pub fn matches(&self, query: &str) -> bool {
        self.matches_prepared(&PreparedQuery::new(query))
    }

    /// [`Self::matches`] with the query prepared once for the
    /// whole list (fix409): lowercasing/splitting per row on
    /// every render while typing or receiving was the hang.
    #[must_use]
    pub(crate) fn matches_prepared(&self, query: &PreparedQuery) -> bool {
        let by_number = query.number
            && self.addresses.iter().any(|address| {
                address.phone_number().is_some()
                    && address
                        .as_str()
                        .split('@')
                        .next()
                        .is_some_and(|user| user.contains(&query.digits))
            });
        if query.words.is_empty() || by_number {
            return true;
        }
        let title = self.title.to_lowercase();
        query.words.iter().all(|word| title.contains(word.as_str()))
    }

    fn new(
        book: &ChatBook,
        chat: &Chat,
        aliases: &[&ChatId],
        names: &HashMap<ChatId, PersonName>,
        now: i64,
    ) -> Self {
        let said = chat.preview.as_ref().map(|preview| Said {
            // A call reads as what it was, never "You: Voice call".
            by: match (&preview.author_id, &preview.author, preview.from_me) {
                _ if is_call(preview.kind) => None,
                (_, _, true) => Some(By::Me),
                (Some(author_id), author, false) => Some(By::Author {
                    name: author_label(
                        names,
                        author_id,
                        author.as_deref(),
                        book.phone_of(author_id),
                    )
                    .into(),
                    seed: author_id.as_str().to_owned().into(),
                }),
                // A preview stored before the sender's address
                // was kept (fix437): its chosen name still shows.
                (None, Some(author), false) => Some(By::Author {
                    name: author.clone().into(),
                    seed: author.clone().into(),
                }),
                (None, None, false) => None,
            },
            // Media without a caption reads as what it is.
            text: (!preview.text.is_empty() && !preview.deleted).then(|| {
                first_line(&named_preview(&preview.text, names))
                    .to_owned()
                    .into()
            }),
            kind: preview.kind,
            deleted: preview.deleted,
        });
        let preview = said.as_ref().map(|said| said.read_with(&|text| text));
        Self {
            id: chat.id.clone(),
            addresses: std::iter::once(&chat.id)
                .chain(aliases.iter().copied())
                .cloned()
                .collect(),
            title: book.title(chat, aliases).into(),
            preview,
            said,
            preview_kind: chat
                .preview
                .as_ref()
                .map(|preview| preview.kind)
                .filter(|kind| *kind != ContentKind::Text),
            sent_at: chat.preview.as_ref().map(|preview| preview.sent_at),
            preview_id: chat.preview.as_ref().and_then(|p| p.id.clone()),
            preview_from_me: chat.preview.as_ref().is_some_and(|p| p.from_me),
            preview_text: chat
                .preview
                .as_ref()
                .map(|p| p.text.clone())
                .filter(|text| !text.is_empty()),
            preview_author: chat.preview.as_ref().and_then(|p| p.author.clone()),
            preview_author_id: chat.preview.as_ref().and_then(|p| p.author_id.clone()),
            preview_deleted: chat.preview.as_ref().is_some_and(|p| p.deleted),
            preview_delivery: chat
                .preview
                .as_ref()
                .filter(|p| p.from_me && !p.deleted && !is_call(p.kind))
                .map(|p| p.delivery.unwrap_or(PreviewDelivery::Sent)),
            unread: chat.unread,
            marked_unread: chat.marked_unread,
            pinned: chat.pinned_at.is_some(),
            favorite: chat.favorite,
            muted: chat.is_muted(now),
            mute: chat.mute.filter(|_| chat.is_muted(now)),
            verified: book.verified(chat, aliases),
            looked_up: book.looked_up(chat, aliases),
            business: book.business(chat, aliases),
            disappearing: chat.disappearing.and_then(Disappearing::from_seconds),
            auto_download: chat.auto_download,
            snoozed_until: chat.snoozed_until.filter(|until| *until > now),
            locked: chat.locked,
            archived: chat.archived,
            blurred: chat.blurred,
        }
    }
}

/// A chat's latest message as its row says it: "You: Hi", "Ana: Photo".
#[derive(Debug, Clone)]
pub(crate) struct Said {
    /// Who wrote it, when the row names them.
    by: Option<By>,
    /// Its first line; `None` for media without a caption.
    text: Option<SharedString>,
    kind: ContentKind,
    /// Deleted for everyone (fix535): reads the deleted line.
    deleted: bool,
}

/// Who wrote a chat's latest message.
#[derive(Debug, Clone)]
enum By {
    Me,
    /// A group sender: the name shown, and the seed its colour
    /// is picked by — the sender's address, as their bubble
    /// colours it, so preview and bubble agree.
    Author {
        name: SharedString,
        seed: SharedString,
    },
}

/// What a group preview calls its sender, as their bubble does
/// (fix437): the saved name, else the verified business name,
/// else the chosen name after a `~`, else `@username`, else
/// the number — an unsaved sender with no chosen name used to
/// show nothing at all, and a saved name never replaced the
/// chosen one the message carried.
fn author_label(
    names: &HashMap<ChatId, PersonName>,
    author_id: &ChatId,
    chosen: Option<&str>,
    phone: Option<String>,
) -> String {
    let known = PersonName::among(names, [author_id]);
    if let Some(saved) = known.saved {
        return saved;
    }
    if let Some(business) = known.business {
        return business;
    }
    if let Some(chosen) = chosen
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .or(known.chosen)
    {
        return format!("~ {chosen}");
    }
    if let Some(username) = known.username {
        return format!("@{username}");
    }
    phone
        .or_else(|| author_id.phone_number())
        .unwrap_or_else(|| author_id.as_str().to_owned())
}

impl Said {
    /// Whether the message itself reads right to left, from its first
    /// letter with a direction: the "You: " or author prefix is Latin,
    /// so it must not decide the direction of an Arabic message.
    pub(crate) fn is_rtl(&self) -> bool {
        self.text
            .as_ref()
            .is_some_and(|text| is_right_to_left(text))
    }

    /// The group sender naming the line, with the seed their
    /// colour is picked by, for the row to draw apart from the
    /// message in that colour (fix437).
    pub(crate) fn author(&self, cx: &App) -> Option<(SharedString, Option<SharedString>)> {
        match &self.by {
            Some(By::Author { name, seed }) => Some((name.clone(), Some(seed.clone()))),
            // Own messages name themselves the same way, in the
            // accent colour (no seed): "You:" blue, message in
            // the normal preview colour, like other senders.
            Some(By::Me) => Some((cx.tr("You").into(), None)),
            None => None,
        }
    }

    /// The message alone, without its sender: the row draws
    /// the sender before it in their colour.
    pub(crate) fn message(&self, cx: &App) -> SharedString {
        if self.deleted {
            return cx.tr("This message was deleted").into();
        }
        self.text
            .clone()
            .unwrap_or_else(|| cx.tr(self.kind.label()).into())
    }

    /// The line in the interface's language.
    pub(crate) fn read(&self, cx: &App) -> SharedString {
        self.read_with(&|text| cx.tr(text))
    }

    /// The line, its words in the language `tr` reads.
    fn read_with(&self, tr: &dyn Fn(&'static str) -> &'static str) -> SharedString {
        let text = if self.deleted {
            tr("This message was deleted").into()
        } else {
            self.text
                .clone()
                .unwrap_or_else(|| tr(self.kind.label()).into())
        };
        match &self.by {
            Some(By::Me) => fill(tr("You: {message}"), &[("message", &text)]).into(),
            Some(By::Author { name, .. }) => format!("{name}: {text}").into(),
            None => text,
        }
    }
}

/// The preview's text with mentions named, as their bubble names them:
/// WhatsApp writes `@` and the person's number (or their LID's digits),
/// and the row shows the name known for either address, keeping the
/// digits only when nobody is known by them.
fn named_preview(text: &str, names: &HashMap<ChatId, PersonName>) -> String {
    let mut marked = Marked::parse(text);
    marked.name_mentions(|digits| {
        [format!("{digits}@lid"), format!("{digits}@s.whatsapp.net")]
            .iter()
            .find_map(|address| names.get(&ChatId::new(address)))
            .and_then(|name| {
                name.saved
                    .clone()
                    .or_else(|| name.business.clone())
                    .or_else(|| name.chosen.clone())
                    .or_else(|| name.username.clone())
            })
    });
    marked.text
}

/// Whether a preview is a call, missed or not.
fn is_call(kind: ContentKind) -> bool {
    matches!(
        kind,
        ContentKind::VoiceCall
            | ContentKind::VideoCall
            | ContentKind::MissedVoiceCall
            | ContentKind::MissedVideoCall
    )
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or_default()
}

#[derive(Debug, Clone, Default)]
struct Snapshot {
    rows: Arc<[ChatRow]>,
    archived: Arc<[ChatRow]>,
    snoozed: Arc<[ChatRow]>,
    locked: Arc<[ChatRow]>,
    /// The favorites whole, in the phone's order: a change
    /// here starts from this list and sends it back whole.
    favorites: Arc<[ChatId]>,
    names: Arc<HashMap<ChatId, PersonName>>,
    /// Banner text about the chat cache (fallback, blocked or
    /// cleared claim); `None` when healthy.
    notice: Option<SharedString>,
    /// Chats the startup repair moved off a LID address, for the
    /// stores keyed by address to follow in the same moment. Empty
    /// after the first snapshot.
    repaired: Vec<(ChatId, ChatId)>,
    /// Chats whose timed mute ran out since the last snapshot,
    /// already cleared in the book and the cache: the list
    /// tells the phone, so it unmutes there too.
    unmuted: Vec<ChatId>,
}

/// Requests to the sync worker, alongside protocol events.
pub(crate) enum Input {
    Event(Arc<Event>),
    Open(Option<ChatId>),
    Change(ChatChange),
    /// The clock moved: snoozed chats may have woken, mutes run out.
    Tick,
}

/// The user's chats, kept in sync with WhatsApp and cached on disk.
///
/// Opens the cache immediately, so the list shows before the connection is
/// up, then follows history syncs and live updates. Notifies observers when
/// the list changes.
#[derive(Debug)]
pub struct ChatList {
    pub(crate) protocol: Entity<Protocol>,
    /// Chats already asked whether they are businesses.
    asked: HashSet<ChatId>,
    /// Nameless groups whose name was already asked for this run.
    pub(crate) group_names_asked: HashSet<ChatId>,
    /// Whether every group's name was already read this run:
    /// once is enough, reconnects must not burst the same ask.
    pub(crate) group_names_read: bool,
    /// A group-names question is in flight, and when the last
    /// one was asked: one at a time, minutes apart, never a
    /// burst beside other group questions.
    pub(crate) group_names_asking: bool,
    pub(crate) group_names_at: Option<std::time::Instant>,
    /// Whether a question is in flight.
    asking: bool,
    /// Addresses already asked for their LID/phone pairing this
    /// run, with their retry pacing: an address WhatsApp answered
    /// for without disclosing its pair is asked again later,
    /// never in a spin, and never past the persisted cap of
    /// [`LID_ASK_CAP`] undisclosed asks in total.
    lid_asked: HashMap<ChatId, LidAsk>,
    /// The chat cache holding the persisted pairing ask counts
    /// (`lid_asks`): this list's own cache file.
    lid_asks_path: PathBuf,
    /// Whether a pairing question is in flight.
    lid_asking: bool,
    /// The chat on screen, even one with no row in the list
    /// (opened by address): its pairing is asked too.
    opened: RefCell<Option<ChatId>>,
    /// Chats marked read from the list whose newest messages still owe
    /// the sender a read receipt, for the app to acknowledge.
    pub(crate) read_receipts: RefCell<Vec<(ChatId, Arc<[ChatId]>, Option<String>)>>,
    snapshot: Snapshot,
    /// The colored labels put on chats, synced with the phone's lists.
    pub(crate) labels: crate::labels::Labels,
    /// Where the chat labels are kept, beside the cache.
    pub(crate) labels_path: PathBuf,
    /// Why the last label change did not reach the phone, while one
    /// is still waiting to go out: shown in the labels settings with
    /// the send-again button, instead of failing silently. Cleared
    /// when a send goes through whole.
    pub(crate) label_sync_error: Option<String>,
    /// Contact notes and follow-ups, kept on this computer only.
    /// The chats the startup repair moved off a LID address, waiting
    /// for the books outside this one that are keyed by address. Taken
    /// once by [`Self::take_repaired`]; empty after that.
    repaired: RefCell<Vec<(ChatId, ChatId)>>,
    /// Chats whose timed mute ran out and whose unmute has
    /// not reached the phone yet: retried on later snapshots,
    /// a minute apart, until it lands or the chat is muted
    /// again by hand.
    pending_unmute: Vec<ChatId>,
    /// When the pending unmutes were last sent.
    unmute_tried_at: Option<Instant>,
    pub(crate) crm: RefCell<CrmBook>,
    /// Where they are kept, beside the cache.
    pub(crate) crm_path: PathBuf,
    /// Who is typing or recording, in every chat.
    pub(crate) typing: Typing,
    /// Whether who is typing or recording shows in the rows:
    /// the chat settings' choice, pushed in by the shell.
    pub(crate) show_typing: bool,
    /// Everyone this account blocked, by every address they go by.
    pub(crate) blocked: HashSet<ChatId>,
    inputs: async_channel::Sender<Input>,
    _tasks: [Task<()>; 10],
}

impl ChatList {
    /// Follows `protocol`'s chat events, caching the list at `cache_path`.
    pub fn new(protocol: &Entity<Protocol>, cache_path: PathBuf, cx: &mut Context<Self>) -> Self {
        let (inputs_tx, inputs) = async_channel::unbounded();
        let events = protocol.read(cx).subscribe(CHAT_EVENTS);
        let forward_tx = inputs_tx.clone();
        let forward = cx.background_spawn(async move {
            while let Ok(event) = events.recv().await {
                if forward_tx.send(Input::Event(event)).await.is_err() {
                    break;
                }
            }
        });
        // Read on the phone: what arrived meanwhile is not new any more.
        let reads = protocol.read(cx).reads_elsewhere(cx);
        let reads_tx = inputs_tx.clone();
        cx.background_spawn(async move {
            while let Ok(read) = reads.recv().await {
                let change = ChatChange::ReadMessages(read.chat, read.ids);
                if reads_tx.send(Input::Change(change)).await.is_err() {
                    break;
                }
            }
        })
        .detach();
        // Pairings already on disk: a live group message carries
        // the sender's phone beside their LID, kept as
        // `messages.sender_phone` in the message store beside
        // this cache. Nothing read those pairs back, so a person
        // known by name under their number stayed a raw LID in
        // their 1:1 chat until WhatsApp disclosed the pairing
        // again. Read them once, read-only, and link each pair;
        // the sync worker queues them behind the loaded book and
        // drops them while another account's cache is blocked.
        {
            let messages_path = cache_path.with_file_name("messages.db");
            let pairs_tx = inputs_tx.clone();
            cx.background_spawn(async move {
                for (lid, phone) in stored_lid_pairs(&messages_path) {
                    if pairs_tx
                        .send(Input::Change(ChatChange::SameChat(lid, phone)))
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
                // Previews saved before fix535 still show the
                // removed text of a deleted heading message:
                // the message store knows which are deleted,
                // and the book changes only a preview whose
                // id matches, so the rest cost nothing.
                for (chat, id) in stored_deleted_messages(&messages_path) {
                    if pairs_tx
                        .send(Input::Change(ChatChange::MessageDeleted(chat, id)))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        let lid_asks_path = cache_path.clone();
        let labels_path = cache_path.with_file_name("labels.conf");
        let crm_path = cache_path.with_file_name("crm.conf");
        let crm = RefCell::new(CrmBook::load(&crm_path));
        let labels = crate::labels::Labels::load(&labels_path);
        // The phone's labels, live and as replayed at every launch.
        // Kept here, not in the view, so they land with no window open.
        let phone_labels = protocol.read(cx).subscribe(&[
            EventKind::LabelEditUpdate,
            EventKind::LabelAssociationUpdate,
        ]);
        let phone_labels = cx.spawn(async move |this, cx| {
            while let Ok(event) = phone_labels.recv().await {
                if this
                    .update(cx, |list, cx| list.phone_label_event(&event, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        let (snapshots_tx, snapshots) = async_channel::unbounded();
        let account = protocol.read(cx).account();
        let sync = cx.background_spawn(sync(cache_path, account, inputs, snapshots_tx));
        let apply = cx.spawn(async move |this, cx| {
            while let Ok(mut snapshot) = snapshots.recv().await {
                // Only the newest list matters if several queued up,
                // but a mute that ran out in an older one still
                // owes the phone its unmute.
                let mut unmuted = std::mem::take(&mut snapshot.unmuted);
                while let Ok(mut newer) = snapshots.try_recv() {
                    unmuted.append(&mut newer.unmuted);
                    snapshot = newer;
                }
                let applied = this.update(cx, |list, cx| {
                    let mut snapshot = snapshot;
                    let repaired = std::mem::take(&mut snapshot.repaired);
                    list.snapshot = list.mark_own(snapshot, cx);
                    for chat in unmuted {
                        if !list.pending_unmute.contains(&chat) {
                            natizap_ui::log_note(&format!(
                                "timed mute ran out, unmuting {} here and on the phone",
                                chat.as_str()
                            ));
                            list.pending_unmute.push(chat);
                        }
                    }
                    list.send_pending_unmutes(cx);
                    if !repaired.is_empty() {
                        list.move_crm(&repaired);
                        list.move_labels(&repaired);
                        *list.repaired.borrow_mut() = repaired;
                    }
                    list.resolve_lids(cx);
                    list.name_businesses(cx);
                    list.name_new_groups(cx);
                    cx.notify();
                });
                if applied.is_err() {
                    break;
                }
            }
        });
        // Snoozes and timed mutes end by the clock alone: look
        // again every few seconds so a woken chat comes back and
        // an unmuted chat sounds again on its own.
        let tick_tx = inputs_tx.clone();
        let tick = cx.spawn(async move |_, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(15))
                    .await;
                if tick_tx.send(Input::Tick).await.is_err() {
                    break;
                }
            }
        });
        // Pairing asks also run on a clock, not only when a snapshot
        // lands: an undisclosed address becomes due again while the
        // list sits unchanged, and a reconnect may disclose what
        // the first answer did not. `resolve_lids` itself paces
        // and caps, so a quiet minute asks nothing.
        let lid_clock = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(60))
                    .await;
                if this.update(cx, |list, cx| list.resolve_lids(cx)).is_err() {
                    break;
                }
            }
        });
        let typing = Self::follow_typing(protocol, cx);
        let blocks = Self::follow_connections(protocol, cx);
        let hearing = Self::follow_crm(protocol, cx);
        let follow_ups = Self::follow_up_clock(cx);
        Self {
            protocol: protocol.clone(),
            asked: HashSet::new(),
            group_names_asked: HashSet::new(),
            group_names_read: false,
            group_names_asking: false,
            group_names_at: None,
            asking: false,
            lid_asked: HashMap::new(),
            lid_asks_path,
            lid_asking: false,
            opened: RefCell::new(None),
            read_receipts: RefCell::new(Vec::new()),
            snapshot: Snapshot::default(),
            labels,
            labels_path,
            label_sync_error: None,
            repaired: RefCell::new(Vec::new()),
            pending_unmute: Vec::new(),
            unmute_tried_at: None,
            crm,
            crm_path,
            typing: Typing::default(),
            show_typing: true,
            blocked: HashSet::new(),
            inputs: inputs_tx,
            _tasks: [
                forward,
                sync,
                apply,
                typing,
                blocks,
                tick,
                hearing,
                follow_ups,
                phone_labels,
                lid_clock,
            ],
        }
    }

    /// Chats in display order; archived chats are left out.
    #[must_use]
    pub fn rows(&self) -> &Arc<[ChatRow]> {
        &self.snapshot.rows
    }

    /// The favorites whole, in the phone's order, addresses as
    /// sent: what adding or removing one here starts from.
    #[must_use]
    pub(crate) fn favorites(&self) -> Arc<[ChatId]> {
        Arc::clone(&self.snapshot.favorites)
    }

    /// Banner text about this account's chat cache, when it fell
    /// back to memory, a different account's claim is blocked, or
    /// it was backed up and cleared. `None` when healthy. The
    /// chat list view draws it; the shell may too.
    #[must_use]
    pub fn store_notice(&self) -> Option<SharedString> {
        self.snapshot.notice.clone()
    }

    /// What every chat is called, archived and locked ones included, by
    /// every address it goes by.
    #[must_use]
    pub fn titles(&self) -> HashMap<ChatId, SharedString> {
        let mut titles: HashMap<ChatId, SharedString> = self
            .rows()
            .iter()
            .chain(self.archived().iter())
            .chain(self.snoozed().iter())
            .chain(self.locked().iter())
            .flat_map(|row| {
                row.addresses
                    .iter()
                    .chain([&row.id])
                    .map(|address| (address.clone(), row.title.clone()))
            })
            .collect();
        // Saved people without a row yet: a header or notification
        // naming them must not fall back to the raw LID. A row
        // still raw under the same address the saved name arrived
        // under likewise takes the saved name, not the digits.
        for (address, name) in self.names().iter() {
            if let Some(saved) = &name.saved {
                let raw = titles.get(address).is_none_or(|title| {
                    title.as_ref() == "Unknown contact"
                        || title.as_ref() == address.as_str()
                        || address.phone_number().as_deref() == Some(title.as_ref())
                });
                if raw {
                    titles.insert(address.clone(), saved.clone().into());
                }
            }
        }
        titles
    }

    /// Everyone's names, by each address they are known under, people
    /// without a chat included. The same `Arc` until a name changes.
    #[must_use]
    pub fn names(&self) -> &Arc<HashMap<ChatId, PersonName>> {
        &self.snapshot.names
    }

    /// Archived chats, in display order; locked ones are left out.
    #[must_use]
    pub fn archived(&self) -> &Arc<[ChatRow]> {
        &self.snapshot.archived
    }

    /// Chats locked on this computer, in display order: left out of
    /// [`ChatList::rows`] and [`ChatList::archived`], and shown only once
    /// the app lock's password is typed.
    #[must_use]
    pub fn locked(&self) -> &Arc<[ChatRow]> {
        &self.snapshot.locked
    }

    /// Chats snoozed on this computer, in display order: left out of
    /// [`ChatList::rows`], and silent until they wake.
    #[must_use]
    pub fn snoozed(&self) -> &Arc<[ChatRow]> {
        &self.snapshot.snoozed
    }

    /// Every address the locked chats go by, to keep what they hold out
    /// of sight elsewhere.
    #[must_use]
    pub fn locked_addresses(&self) -> HashSet<ChatId> {
        self.snapshot
            .locked
            .iter()
            .flat_map(|row| row.addresses.iter().chain([&row.id]).cloned())
            .collect()
    }

    /// Every address the chats going by any of `chats` go by, `chats`
    /// among them: a chat named by one address is told by another.
    #[must_use]
    pub fn addresses_of(&self, chats: &HashSet<ChatId>) -> HashSet<ChatId> {
        let snapshot = &self.snapshot;
        snapshot
            .rows
            .iter()
            .chain(snapshot.archived.iter())
            .chain(snapshot.snoozed.iter())
            .chain(snapshot.locked.iter())
            .filter(|row| {
                chats.contains(&row.id) || row.addresses.iter().any(|id| chats.contains(id))
            })
            .flat_map(|row| row.addresses.iter().chain([&row.id]).cloned())
            .chain(chats.iter().cloned())
            .collect()
    }

    /// The chats the startup repair moved off a LID address, taken once
    /// by the books outside this one that are keyed by address. A caller
    /// that runs before the first snapshot gets an empty list and the
    /// moves are simply lost for that run: the addresses stay as they
    /// were, which is the state they are in today, so nothing is
    /// corrupted by it and the next start repairs them again.
    pub fn take_repaired(&self) -> Vec<(ChatId, ChatId)> {
        std::mem::take(&mut *self.repaired.borrow_mut())
    }

    /// Moves the notes, tags and follow-ups of the chats the startup
    /// repair moved off a LID address onto their phone number, in the
    /// same moment the rows moved, so the two cannot be left
    /// half-migrated. Idempotent: a second snapshot finds nothing.
    fn move_crm(&self, moves: &[(ChatId, ChatId)]) {
        let moved = self.crm.borrow_mut().move_chats(moves);
        if moved.is_empty() {
            return;
        }
        for (from, to) in &moved {
            natizap_ui::log_note(&format!(
                "crm notes and tags moved: {} -> {}",
                from.as_str(),
                to.as_str()
            ));
        }
        natizap_ui::log_note(&format!(
            "crm: {} chats' notes, tags and follow-ups moved off their LID address",
            moved.len()
        ));
        self.crm.borrow().save(&self.crm_path);
    }

    /// Moves the labels of the chats the startup repair moved off a LID
    /// address onto their phone number, in the same moment the rows
    /// moved. Idempotent: a second snapshot finds nothing.
    fn move_labels(&mut self, moves: &[(ChatId, ChatId)]) {
        let moved = self.labels.move_chats(moves);
        if moved.is_empty() {
            return;
        }
        for (from, to) in &moved {
            natizap_ui::log_note(&format!(
                "chat labels moved: {} -> {}",
                from.as_str(),
                to.as_str()
            ));
        }
        natizap_ui::log_note(&format!(
            "labels: {} chats' labels moved off their LID address",
            moved.len()
        ));
        self.labels.save(&self.labels_path);
    }

    /// Locks `row`'s chat on this computer, or unlocks it. Only here: the
    /// account's other devices keep their own.
    pub fn set_locked(&self, row: &ChatRow, locked: bool) {
        self.send(Input::Change(ChatChange::Locked(row.id.clone(), locked)));
    }

    /// Sets whether `row`'s files download on their own on this
    /// computer: `None` follows the account setting.
    pub fn set_auto_download(&self, row: &ChatRow, on: Option<bool>) {
        self.send(Input::Change(ChatChange::AutoDownload(row.id.clone(), on)));
    }

    /// Snoozes `row`'s chat on this computer until `until` (Unix
    /// seconds), or wakes it. Only here: the account's other devices
    /// keep their own.
    pub fn set_snoozed(&self, row: &ChatRow, until: Option<i64>) {
        self.send(Input::Change(ChatChange::Snoozed(row.id.clone(), until)));
    }

    /// Blurs `row`'s chat on this computer until hovered, or shows it
    /// again. Only here: the account's other devices keep their own.
    pub fn set_blurred(&self, row: &ChatRow, blurred: bool) {
        self.send(Input::Change(ChatChange::Blurred(row.id.clone(), blurred)));
    }

    /// Unlocks every locked chat, for when the app lock goes and nothing
    /// guards them any more.
    pub fn unlock_all(&self) {
        for row in self.locked().iter() {
            self.set_locked(row, false);
        }
    }

    /// Marks `id` as the chat on screen, reading it; messages arriving there
    /// while it stays open are read too.
    pub fn open(&self, id: Option<ChatId>) {
        self.opened.borrow_mut().clone_from(&id);
        if let Some(id) = &id {
            self.send(Input::Change(ChatChange::Read(id.clone(), true, None)));
        }
        self.send(Input::Open(id));
    }

    /// Names group `chat` by its subject at once, as when it was
    /// just made here: no history sync carries a new group yet, so
    /// without this its row waits unnamed until a message or a
    /// later sync names it. The row is made if it is not here yet.
    pub fn note_group_subject(&self, chat: ChatId, subject: String, at: i64) {
        self.send(Input::Change(ChatChange::Subject(chat, subject, at)));
    }

    /// Takes the chats marked read here whose newest messages still owe
    /// the sender a read receipt, for the app to acknowledge.
    pub fn take_read_receipts(&self) -> Vec<(ChatId, Arc<[ChatId]>, Option<String>)> {
        std::mem::take(&mut *self.read_receipts.borrow_mut())
    }

    /// Saves `name` as the contact name for the person going by
    /// `addresses`, on this computer: the same book entry a saved
    /// contact arriving from the phone fills, persisted with the
    /// cache, so the name shows everywhere at once and survives a
    /// restart even when the phone sync cannot go through. The
    /// addresses are linked as one person, as a contact update
    /// from the phone links them.
    pub fn save_contact_name(&self, addresses: &[ChatId], name: String) {
        let mut addresses: Vec<ChatId> = addresses
            .iter()
            .filter(|address| address.is_conversation() && !address.is_group())
            .cloned()
            .collect();
        addresses.sort();
        addresses.dedup();
        if let Some((first, rest)) = addresses.split_first() {
            for other in rest {
                self.send(Input::Change(ChatChange::SameChat(
                    first.clone(),
                    other.clone(),
                )));
            }
        }
        for address in addresses {
            self.send(Input::Change(ChatChange::ContactName(
                address,
                name.clone(),
            )));
        }
    }

    /// Files the verified business `name` a profile fetch learned
    /// under every address the person goes by, linking them as
    /// one person: filed under the number alone, a group sender
    /// writing under their LID stayed a raw `@lid` in bubble,
    /// export and agent reads while their profile named them.
    pub fn note_business_name(&self, addresses: &[ChatId], name: String, verified: bool) {
        let mut addresses: Vec<ChatId> = addresses
            .iter()
            .filter(|address| address.is_conversation() && !address.is_group())
            .cloned()
            .collect();
        addresses.sort();
        addresses.dedup();
        if let Some((first, rest)) = addresses.split_first() {
            for other in rest {
                self.send(Input::Change(ChatChange::SameChat(
                    first.clone(),
                    other.clone(),
                )));
            }
        }
        for address in addresses {
            self.send(Input::Change(ChatChange::BusinessName(
                address,
                name.clone(),
                Some(verified),
            )));
        }
    }

    /// Renames group `chat` in the list as it is now named on the phone
    /// or here, without moving it: a rename is not news, and a chat
    /// must not jump to the top because its name changed.
    pub fn note_group_renamed(&self, chat: ChatId, subject: String) {
        self.send(Input::Change(ChatChange::Renamed(chat, subject)));
    }

    /// Reflects a message this computer sent in `chat`, before WhatsApp
    /// echoes it back: what it was, and its text or caption (empty for
    /// none).
    pub fn record_sent(
        &self,
        chat: ChatId,
        kind: ContentKind,
        text: String,
        sent_at: i64,
        local_id: String,
    ) {
        // My outgoing message starts (or restarts) a no-reply timer.
        if self.crm.borrow_mut().heard(&chat, true, sent_at) {
            self.crm.borrow().save(&self.crm_path);
        }
        let preview = Preview {
            kind,
            text,
            sent_at,
            from_me: true,
            author: None,
            author_id: None,
            id: Some(local_id),
            delivery: Some(PreviewDelivery::Sending),
            deleted: false,
        };
        self.send(Input::Change(ChatChange::Message(chat, preview)));
    }

    /// WhatsApp accepted the sent message `local_id` in
    /// `chat` as `id`: its preview moves from the clock to
    /// Sent at once, without waiting for a receipt or echo
    /// that may never come (fix347).
    pub fn record_accepted(&self, chat: ChatId, local_id: String, id: String) {
        self.send(Input::Change(ChatChange::Accepted(chat, local_id, id)));
    }

    /// A message deleted for everyone from this computer
    /// (fix535): when it heads `chat`, its preview becomes
    /// the deleted line at once, as a revoke arriving live
    /// does through the sync.
    pub fn record_message_deleted(&self, chat: ChatId, id: String) {
        self.send(Input::Change(ChatChange::MessageDeleted(chat, id)));
    }

    /// Reflects calls that ended in their chats, oldest first so
    /// the newest heads the row: a missed voice or video call
    /// previews as missed; every other call previews as a plain
    /// voice or video call. No call counts the chat unread
    /// (fix522) — no-answer and phone-done calls included.
    pub fn record_calls(&self, calls: &[CallRecord]) {
        let mut calls: Vec<&CallRecord> = calls.iter().collect();
        calls.sort_by_key(|call| call.at);
        for call in calls {
            let missed = call.incoming && call.outcome == CallOutcome::Missed;
            let kind = match (missed, call.video) {
                (true, true) => ContentKind::MissedVideoCall,
                (true, false) => ContentKind::MissedVoiceCall,
                (false, true) => ContentKind::VideoCall,
                (false, false) => ContentKind::VoiceCall,
            };
            let chat = call.group.clone().unwrap_or_else(|| call.peer.clone());
            // Never preview a call under its `@call` pseudo-chat
            // (fix412): that row read "Unknown contact".
            if chat.is_call_pseudo() {
                continue;
            }
            let preview = Preview {
                kind,
                text: String::new(),
                sent_at: call.at,
                from_me: !call.incoming,
                author: None,
                author_id: None,
                id: Some(call.id.clone()),
                delivery: None,
                deleted: false,
            };
            self.send(Input::Change(ChatChange::Call(chat, preview)));
        }
    }

    /// Mutes `chat` until unmuted, or unmutes it, here and on the account's
    /// other devices.
    pub fn set_muted(&self, chat: &ChatId, muted: bool, cx: &App) {
        self.set_mute(chat, muted.then_some(Mute::Forever), cx);
    }

    /// Mutes `chat` for as long as `mute` says — an hour, until a
    /// picked time, forever — or unmutes it with `None`, here and
    /// on the account's other devices.
    pub fn set_mute(&self, chat: &ChatId, mute: Option<Mute>, cx: &App) {
        self.send(Input::Change(ChatChange::Muted(chat.clone(), mute)));
        let chosen = mute.map(|mute| match mute {
            Mute::Forever => natizap_protocol::MuteFor::Forever,
            Mute::Until(until) => natizap_protocol::MuteFor::Until(until),
        });
        let muting = self.protocol.read(cx).mute(chat, chosen, cx);
        cx.background_spawn(async move {
            if let Err(error) = muting.await {
                tracing::warn!(%error, "mute not synced to the other devices");
            }
        })
        .detach();
    }

    /// Tells the phone about chats whose timed mute ran out,
    /// so they unmute there as they already have here. A chat
    /// muted again by hand in the meantime is dropped, never
    /// unmuted under the user; one whose send fails (offline,
    /// not yet connected after a restart past the expiry) is
    /// retried on a later snapshot, a minute apart.
    fn send_pending_unmutes(&mut self, cx: &mut Context<Self>) {
        if self.pending_unmute.is_empty() {
            return;
        }
        let muted_again = |chat: &ChatId| {
            self.snapshot
                .rows
                .iter()
                .chain(self.snapshot.archived.iter())
                .chain(self.snapshot.snoozed.iter())
                .chain(self.snapshot.locked.iter())
                .any(|row| &row.id == chat && row.muted)
        };
        self.pending_unmute.retain(|chat| !muted_again(chat));
        if self.pending_unmute.is_empty()
            || self
                .unmute_tried_at
                .is_some_and(|tried| tried.elapsed() < Duration::from_secs(60))
        {
            return;
        }
        self.unmute_tried_at = Some(Instant::now());
        for chat in self.pending_unmute.clone() {
            let unmuting = self.protocol.read(cx).mute(&chat, None, cx);
            cx.spawn(async move |this, cx| match unmuting.await {
                Ok(()) => {
                    let _ = this.update(cx, |list, _| {
                        list.pending_unmute.retain(|pending| pending != &chat);
                    });
                }
                Err(error) => {
                    natizap_ui::log_note(&format!(
                        "timed mute ran out but the phone unmute did not go out ({error}); retrying"
                    ));
                }
            })
            .detach();
        }
    }

    /// Makes new messages in `chat` disappear after `timer`, or stops it,
    /// for everyone in the chat.
    pub fn set_disappearing(&self, chat: &ChatId, timer: Option<Disappearing>, cx: &App) {
        let seconds = timer.map(Disappearing::seconds);
        self.send(Input::Change(ChatChange::Disappearing(
            chat.clone(),
            seconds,
        )));
        let setting = self.protocol.read(cx).set_disappearing(chat, timer, cx);
        cx.background_spawn(async move {
            if let Err(error) = setting.await {
                tracing::warn!(%error, "disappearing messages not changed");
            }
        })
        .detach();
    }

    /// Files the account's own chat under its phone number and its LID
    /// alike: WhatsApp files messages to yourself under either, and
    /// nothing else says the two are one chat.
    pub(crate) fn link_own(&self, cx: &App) {
        let Some(me) = self.protocol.read(cx).me() else {
            return;
        };
        if let Some(lid) = me.lid {
            self.send(Input::Change(ChatChange::SameChat(lid, me.phone)));
        }
    }

    /// Names the account's own chat as the phone does, "+55 … (You)".
    fn mark_own(&self, mut snapshot: Snapshot, cx: &App) -> Snapshot {
        let protocol = self.protocol.read(cx);
        let own = |row: &ChatRow| row.addresses.iter().any(|address| protocol.is_own(address));
        if snapshot.rows.iter().any(own) {
            snapshot.rows = snapshot
                .rows
                .iter()
                .map(|row| {
                    let mut row = row.clone();
                    if own(&row) {
                        row.title = fill(cx.tr("{name} (You)"), &[("name", &row.title)]).into();
                    }
                    row
                })
                .collect();
        }
        snapshot
    }

    /// Whether `address` may be asked for its pairing now, as
    /// far as this run's pacing says: never asked, or undisclosed
    /// before, its backoff over, and under the cap. The persisted
    /// count is checked on the whole batch in `resolve_lids`.
    fn lid_due(&self, address: &ChatId) -> bool {
        self.lid_asked
            .get(address)
            .is_none_or(|ask| ask.asks < LID_ASK_CAP && Instant::now() >= ask.retry_at)
    }

    /// The connection came up: undisclosed addresses may be asked
    /// again now rather than after their backoff, the pairing
    /// often being disclosed only once the connection settles.
    /// Both caps still hold — this run's pacing and the persisted
    /// total — so a flapping connection cannot spin.
    pub(crate) fn lid_retry_now(&mut self, cx: &mut Context<Self>) {
        for ask in self.lid_asked.values_mut() {
            ask.retry_at = Instant::now();
        }
        self.resolve_lids(cx);
    }

    /// Learns the LID/phone pairing behind chats and saved
    /// contacts known under one address only. Fix32 read the
    /// pairing off contact/history sync, but those events do not
    /// arrive for everyone already stored: the name stayed under
    /// the phone number, the chat under its LID, raw in headers,
    /// missing from contact search, split in the list. The
    /// library keeps mappings on disk and the contacts service
    /// answers in batches; ask both, fifty at a time.
    fn resolve_lids(&mut self, cx: &mut Context<Self>) {
        if self.lid_asking {
            return;
        }
        let rows: Vec<&ChatRow> = self
            .snapshot
            .rows
            .iter()
            .chain(self.snapshot.archived.iter())
            .chain(self.snapshot.snoozed.iter())
            .chain(self.snapshot.locked.iter())
            .collect();
        let known: HashSet<&ChatId> = rows
            .iter()
            .flat_map(|row| row.addresses.iter().chain([&row.id]))
            .collect();
        let mut batch: Vec<ChatId> = Vec::new();
        // The open chat first: opened by address it may have no
        // row at all, so the row pass below never asks for it and
        // its header stays a raw LID. Asked while it is known
        // under one address only; once linked, its row carries
        // both and this stops.
        if let Some(opened) = self.opened.borrow().clone() {
            let linked = rows.iter().any(|row| {
                row.addresses.len() > 1
                    && row.addresses.iter().chain([&row.id]).any(|a| a == &opened)
            });
            if !opened.is_group() && !linked && self.lid_due(&opened) {
                batch.push(opened);
            }
        }
        // Chats first: a person chat with a single address and no
        // saved name showing (raw LID, bare number, unknown).
        for row in &rows {
            if row.id.is_group() || row.addresses.len() > 1 {
                continue;
            }
            let unnamed = row.title.as_ref() == "Unknown contact"
                || row
                    .addresses
                    .iter()
                    .any(|address| address.phone_number().as_deref() == Some(&*row.title))
                || row
                    .addresses
                    .iter()
                    .all(|address| address.phone_number().is_none());
            if unnamed && self.lid_due(&row.id) {
                batch.push(row.id.clone());
            }
        }
        // Then saved contacts with no chat row under the address
        // their name arrived under.
        for (address, name) in self.snapshot.names.iter() {
            if name.saved.is_some()
                && !known.contains(address)
                && self.lid_due(address)
                && !batch.contains(address)
            {
                batch.push(address.clone());
            }
        }
        // The persisted cap, shared with the roster, bubble and
        // sender asks: an address already asked undisclosed
        // `LID_ASK_CAP` times in total — in earlier runs, or by
        // another path this run — is not asked again until the
        // retry horizon, however often the list rebuilds.
        let mut batch = lid_asks_due(&self.lid_asks_path, &batch, lid_ask_now());
        batch.truncate(50);
        if batch.is_empty() {
            return;
        }
        // Count the ask now, due again only after its backoff, so
        // a snapshot landing mid-flight cannot ask twice; the
        // answer below clears disclosed addresses and re-paces
        // the undisclosed ones.
        for address in &batch {
            let ask = self.lid_asked.entry(address.clone()).or_insert(LidAsk {
                asks: 0,
                retry_at: Instant::now(),
            });
            ask.asks = ask.asks.saturating_add(1);
            ask.retry_at = Instant::now() + lid_retry_gap(ask.asks);
        }
        let asking = self.protocol.read(cx).lid_pairs(&batch, cx);
        self.lid_asking = true;
        let lid_asks_path = self.lid_asks_path.clone();
        cx.spawn(async move |this, cx| {
            let answer = asking.await;
            let retry = answer.is_err();
            // Count the answered ask in the cache, off the UI
            // thread: undisclosed addresses one nearer the cap,
            // disclosed pairs cleared. A refused ask counts
            // nothing, as it never reached WhatsApp.
            if let Ok(found) = &answer {
                let answered = batch.clone();
                let disclosed = found.pairs.clone();
                cx.background_executor()
                    .spawn(async move {
                        lid_asks_record(&lid_asks_path, &answered, &disclosed, lid_ask_now());
                    })
                    .await;
            }
            let _ = this.update(cx, |list, _cx| {
                list.lid_asking = false;
                match answer {
                    Ok(found) => {
                        let pairs = found.pairs;
                        // Disclosed addresses are done for the
                        // run (their persisted count is cleared
                        // above): their name and chat meet through
                        // SameChat below, and the pairing itself
                        // is learned, so asking again can only
                        // repeat the same answer. They stay in
                        // `lid_asked` at the cap rather than being
                        // removed: a saved contact with no chat
                        // row still qualifies on every snapshot
                        // and every minute tick (no row carries
                        // either address), and removal made it
                        // due again at once, so the same thirty
                        // or forty disclosed pairings were asked
                        // again every minute for the whole run,
                        // riding along with the undisclosed ones
                        // and keeping the log line coming. The
                        // rest were answered without a pair; they
                        // stay paced in `lid_asked` and are asked
                        // again when due, up to the cap.
                        let undisclosed = batch
                            .iter()
                            .filter(|address| {
                                !pairs
                                    .iter()
                                    .any(|(lid, phone)| *address == lid || *address == phone)
                            })
                            .count();
                        for address in &batch {
                            if pairs
                                .iter()
                                .any(|(lid, phone)| address == lid || address == phone)
                                && let Some(ask) = list.lid_asked.get_mut(address)
                            {
                                ask.asks = LID_ASK_CAP;
                            }
                        }
                        if undisclosed > 0 {
                            natizap_ui::log_note(&format!(
                                "lid pairing: {} disclosed, {undisclosed} undisclosed, counted toward the cap of {LID_ASK_CAP} asks in total, then left 30 days",
                                pairs.len()
                            ));
                        }
                        for (lid, phone) in pairs {
                            list.send(Input::Change(ChatChange::SameChat(lid, phone)));
                        }
                        // The username rode in the same answer:
                        // filed under both addresses, it names a
                        // non-contact beside their number instead
                        // of leaving the number alone.
                        for (address, username) in found.usernames {
                            list.send(Input::Change(ChatChange::Username(
                                address, username,
                            )));
                        }
                    }
                    Err(error) => {
                        // Offline or refused: the ask never reached
                        // WhatsApp, so it does not count against
                        // the cap; try again shortly, not never.
                        tracing::debug!(%error, "LID pairing lookups paused");
                        for address in &batch {
                            if let Some(ask) = list.lid_asked.get_mut(address) {
                                ask.asks = ask.asks.saturating_sub(1);
                                ask.retry_at =
                                    Instant::now() + Duration::from_secs(30);
                            }
                        }
                    }
                }
            });
            // Pace batches under the contacts rate limit; a
            // refused batch waits longer.
            cx.background_executor()
                .timer(Duration::from_secs(if retry { 30 } else { 2 }))
                .await;
            let _ = this.update(cx, |list, cx| list.resolve_lids(cx));
        })
        .detach();
    }

    /// Asks, one at a time, whether chats known only by their number are
    /// businesses, and whether businesses without a seal have one: chats
    /// from before natizap read business names from messages have neither.
    /// Each chat is asked once, ever; the answer is kept.
    fn name_businesses(&mut self, cx: &mut Context<Self>) {
        if self.asking {
            return;
        }
        let unnamed = self.snapshot.rows.iter().find(|row| {
            let unnamed = row
                .addresses
                .iter()
                .any(|address| address.phone_number().as_deref() == Some(&*row.title));
            !row.id.is_group()
                && !row.looked_up
                && !self.asked.contains(&row.id)
                && (unnamed || (row.business && !row.verified))
        });
        let Some(row) = unnamed else {
            return;
        };
        self.asked.insert(row.id.clone());
        let (id, phone) = (
            row.id.clone(),
            row.addresses
                .iter()
                .find(|address| address.phone_number().is_some())
                .cloned()
                .unwrap_or_else(|| row.id.clone()),
        );
        let asking = self.protocol.read(cx).profile(&phone, cx);
        self.asking = true;
        cx.spawn(async move |this, cx| {
            let answer = asking.await;
            // WhatsApp's contacts service refuses a burst of lookups
            // (`rate-overlimit`), and then refuses what the user opens too:
            // these background ones leave room between them.
            cx.background_executor().timer(BUSINESS_LOOKUP_GAP).await;
            let _ = this.update(cx, |list, cx| {
                let profile = match answer {
                    Ok(profile) => profile,
                    // Refused, most likely for asking too often: no more
                    // lookups this run, and this chat is asked next run.
                    Err(error) => {
                        tracing::debug!(%error, "business lookups paused until next launch");
                        return;
                    }
                };
                let named = profile
                    .business
                    .and_then(|business| Some((business.name?, business.verified)));
                if let Some((name, verified)) = named {
                    let change = ChatChange::BusinessName(id.clone(), name, Some(verified));
                    list.send(Input::Change(change));
                }
                list.send(Input::Change(ChatChange::LookedUp(id)));
                list.asking = false;
                list.name_businesses(cx);
            });
        })
        .detach();
    }

    pub(crate) fn send(&self, input: Input) {
        // The channel is unbounded and the worker lives as long as `self`.
        if self.inputs.try_send(input).is_err() {
            tracing::error!("chat list worker stopped");
        }
    }
}

/// Cache ownership/health state for the sync worker.
#[derive(Default)]
struct OwnerState {
    /// Previous account's chats kept untouched; snapshot blanks
    /// and nothing files/saves as the new account's.
    blocked: bool,
    notice: Option<SharedString>,
    /// Book was reset by a claim; names recompute.
    reset: bool,
    /// On-disk cache unusable this run; in-memory only, file
    /// untouched, ownership settling waits for a healthy run.
    fell_back: bool,
    /// Chat on screen, carried across a claim reset/reload.
    open: Option<ChatId>,
    /// `notice` is a save-failure notice (clears on next save).
    save_notice: bool,
}

/// Folds protocol events and requests into the book and the cache, off the
/// UI thread, and sends a fresh snapshot after each burst.
/// LID/phone pairs the message store already holds: live group
/// messages keep the sender's phone beside their LID
/// (`sender_phone`, group senders only; history rows carry
/// none). Read-only and best-effort: no store, no table or a
/// locked file simply yields no pairs, and the pairing asks
/// above remain the fallback.
fn stored_lid_pairs(messages_path: &Path) -> Vec<(ChatId, ChatId)> {
    let Ok(connection) = rusqlite::Connection::open_with_flags(
        messages_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    ) else {
        return Vec::new();
    };
    let _ = connection.busy_timeout(Duration::from_millis(500));
    let Ok(mut statement) = connection.prepare(
        "SELECT DISTINCT sender, sender_phone FROM messages
         WHERE sender LIKE '%@lid'
           AND sender_phone LIKE '%@s.whatsapp.net'",
    ) else {
        return Vec::new();
    };
    let Ok(rows) = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    }) else {
        return Vec::new();
    };
    rows.filter_map(Result::ok)
        .map(|(lid, phone)| (ChatId::new(&lid), ChatId::new(&phone)))
        .collect()
}

/// Messages deleted for everyone, as `(chat, id)`: what
/// repairs a stored preview still showing removed text
/// (fix535). Read-only and best-effort, as
/// `stored_lid_pairs`.
fn stored_deleted_messages(messages_path: &Path) -> Vec<(ChatId, String)> {
    let Ok(connection) = rusqlite::Connection::open_with_flags(
        messages_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    ) else {
        return Vec::new();
    };
    let _ = connection.busy_timeout(Duration::from_millis(500));
    let Ok(mut statement) =
        connection.prepare("SELECT chat, id FROM messages WHERE deleted = 1")
    else {
        return Vec::new();
    };
    let Ok(rows) = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    }) else {
        return Vec::new();
    };
    rows.filter_map(Result::ok)
        .map(|(chat, id)| (ChatId::new(&chat), id))
        .collect()
}

/// Incoming messages (calls filed as messages excluded,
/// fix536) stored for `addresses` after `after` and
/// after this account's latest own message there: what a stale
/// mark-read replay does not cover. Read-only and best-effort,
/// as `stored_lid_pairs`: no store yields none and the book's
/// recovered minimum of one stands.
fn stored_unread_count(messages_path: &Path, addresses: &[ChatId], after: i64) -> Option<u32> {
    let connection = rusqlite::Connection::open_with_flags(
        messages_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .ok()?;
    let _ = connection.busy_timeout(Duration::from_millis(500));
    let placeholders = vec!["?"; addresses.len()].join(", ");
    let count: i64 =
        connection
            .query_row(
                &format!(
                    "SELECT COUNT(*) FROM messages
                 WHERE chat IN ({placeholders}) AND from_me = 0 AND deleted = 0
                   AND sent_at > ?
                   AND kind NOT IN ('Voice call', 'Video call',
                                    'Missed voice call', 'Missed video call')
                   AND sent_at > COALESCE(
                       (SELECT MAX(sent_at) FROM messages
                        WHERE chat IN ({placeholders}) AND from_me = 1), 0)"
                ),
                rusqlite::params_from_iter(
                    addresses
                        .iter()
                        .map(|address| rusqlite::types::Value::Text(address.as_str().to_owned()))
                        .chain([rusqlite::types::Value::Integer(after)])
                        .chain(addresses.iter().map(|address| {
                            rusqlite::types::Value::Text(address.as_str().to_owned())
                        })),
                ),
                |row| row.get(0),
            )
            .ok()?;
    u32::try_from(count).ok()
}

async fn sync(
    cache_path: PathBuf,
    account: Account,
    inputs: async_channel::Receiver<Input>,
    snapshots: async_channel::Sender<Snapshot>,
) {
    let Some((mut store, mut owner)) = open_store(&cache_path) else {
        return;
    };
    let mut book = match store.load() {
        Ok(book) => book,
        Err(error) => {
            // Read-only safety: never file into a cache that could
            // not be read (it may hold a previous account's chats
            // under rows we cannot see). Fall back to memory, file
            // untouched, banner says so.
            tracing::error!(%error, "could not read the chat cache; keeping it untouched, in memory this run");
            match ChatStore::in_memory() {
                Ok(memory) => {
                    store = memory;
                    owner.fell_back = true;
                    owner.blocked = false;
                    owner.notice = Some(format!(
                        "The chat cache {} could not be read ({error}), so this run keeps the chat list in memory only. The file itself is untouched; restart to retry.",
                        cache_path.display()
                    ).into());
                    ChatBook::default()
                }
                Err(error) => {
                    tracing::error!(%error, "could not create an in-memory chat cache");
                    return;
                }
            }
        }
    };
    if !owner.fell_back {
        owner.blocked = matches!(store.blocked_jid(), Ok(Some(_)));
        if let Some(linked) = account.own_jid() {
            settle_owner(
                &mut store,
                &mut book,
                &linked,
                false,
                &cache_path,
                &mut owner,
            );
        }
    }
    let mut moved: Vec<(ChatId, ChatId)> = Vec::new();
    // A chat an earlier run merged under a LID address comes back that
    // way at every start: the row is here, but nothing titles it and
    // nothing matches it by name or number, while the messages and the
    // saved name sit under the phone number. Move it once, before the
    // first list is built, so the first render already shows it fixed.
    if !owner.fell_back && !owner.blocked {
        let repaired = book.heal_lid_rows();
        moved = repaired.clone();
        for (from, to) in &repaired {
            natizap_ui::log_note(&format!(
                "chat merged under a LID moved to its phone number: {} -> {}",
                from.as_str(),
                to.as_str()
            ));
        }
        if !repaired.is_empty() {
            natizap_ui::log_note(&format!(
                "chats merged under a LID: {} moved to their phone number",
                repaired.len()
            ));
            let dirty = book.take_dirty();
            if let Err(error) = store.save(&book, &dirty) {
                tracing::error!(%error, "could not keep the chats moved off their LID address");
            }
        }
    }
    // A timed mute that ran out while the app was shut is
    // cleared before the first list is built, so a restart
    // after the expiry never shows the chat muted again; the
    // snapshot carries it so the phone is told too.
    let mut unmuted = if owner.blocked {
        Vec::new()
    } else {
        book.expire_mutes(unix_now())
    };
    if !unmuted.is_empty() && !owner.fell_back {
        let dirty = book.take_dirty();
        if let Err(error) = store.save(&book, &dirty) {
            tracing::error!(%error, "could not keep the chats unmuted at start");
        }
    }
    let mut names = Arc::new(book.names());
    if snapshots
        .send(snapshot_for(
            &book,
            &names,
            &owner,
            std::mem::take(&mut moved),
            std::mem::take(&mut unmuted),
        ))
        .await
        .is_err()
    {
        return;
    }
    while let Ok(input) = inputs.recv().await {
        let mut ticked = matches!(input, Input::Tick);
        handle(
            &mut book,
            &mut store,
            &cache_path,
            &account,
            &mut owner,
            input,
        );
        while let Ok(input) = inputs.try_recv() {
            ticked |= matches!(input, Input::Tick);
            handle(
                &mut book,
                &mut store,
                &cache_path,
                &account,
                &mut owner,
                input,
            );
        }
        // The clock alone ends a timed mute: clear it in the
        // book (the dirty save below keeps the cache with it)
        // and carry the chat on the snapshot, so the row, the
        // menu and the notifier unmute together and the phone
        // is told. Filtering the row alone left all three
        // standing until some other change rebuilt the list.
        let unmuted = if ticked && !owner.blocked {
            book.expire_mutes(unix_now())
        } else {
            Vec::new()
        };
        if owner.blocked {
            let _ = book.take_dirty();
            names = Arc::default();
        } else {
            let dirty = book.take_dirty();
            match store.save(&book, &dirty) {
                Ok(()) => {
                    if owner.save_notice {
                        owner.save_notice = false;
                        owner.notice = None;
                    }
                }
                Err(error) => {
                    tracing::error!(%error, "could not update the chat cache");
                    owner.save_notice = true;
                    owner.notice = Some(format!(
                        "The chat cache could not be updated ({error}); chats keep showing but may not survive a restart. Copy diagnostics and send the report."
                    ).into());
                }
            }
            if !dirty.people.is_empty() || !dirty.aliases.is_empty() || owner.reset {
                names = Arc::new(book.names());
            }
            owner.reset = false;
        }
        if snapshots
            .send(snapshot_for(&book, &names, &owner, Vec::new(), unmuted))
            .await
            .is_err()
        {
            return;
        }
    }
}

/// Blank snapshot while blocked, so no reader (rows, titles,
/// names, locked/snoozed/archived) sees the previous account's
/// chats as the new account's.
fn snapshot_for(
    book: &ChatBook,
    names: &Arc<HashMap<ChatId, PersonName>>,
    owner: &OwnerState,
    repaired: Vec<(ChatId, ChatId)>,
    unmuted: Vec<ChatId>,
) -> Snapshot {
    let mut snapshot = if owner.blocked {
        Snapshot {
            notice: owner.notice.clone(),
            ..Snapshot::default()
        }
    } else {
        snapshot(book, names, owner.notice.clone())
    };
    snapshot.repaired = repaired;
    snapshot.unmuted = unmuted;
    snapshot
}

/// Settles ownership for `linked` (phone JID). Pairing claims;
/// startup/Connected seeds a legacy owner or retries a blocked /
/// differing claim. Cleared notice only after backup+clear+naming
/// really happened; failure keeps old owner+rows, blocks, blanks.
fn settle_owner(
    store: &mut ChatStore,
    book: &mut ChatBook,
    linked: &str,
    pairing: bool,
    cache_path: &Path,
    owner: &mut OwnerState,
) {
    if owner.fell_back || !linked.ends_with("@s.whatsapp.net") {
        return;
    }
    // An explicit log out left its marker beside the cache: the
    // account's data goes whoever links next, with no `.bak`
    // copy. The done file tells the next start this cache was
    // already cleared, so the new account's data is not deleted
    // then; the marker itself stands until both stores are done.
    let account_dir = cache_path.parent().unwrap_or(cache_path);
    let explicit_logout = account_dir.join("logged-out").exists();
    let mark_done = |explicit_logout: bool| {
        if explicit_logout {
            let _ = std::fs::write(account_dir.join("logged-out-chats-cleared"), "");
        }
    };
    // Same account relinking before the owner was seeded (a
    // restored backup): account.conf's number proves the cache
    // is its own; name it, clear nothing. The messages store
    // has this guard; the chat cache lacked it, so linking
    // after a restore cleared the restored chat list and only
    // new chats showed.
    if pairing
        && !explicit_logout
        && matches!(store.owner_jid(), Ok(None))
        && (matches!(store.blocked_jid(), Ok(None))
            || matches!(store.blocked_jid(), Ok(Some(ref b)) if b == linked))
        && std::fs::read_to_string(account_dir.join("account.conf"))
            .ok()
            .and_then(|conf| {
                conf.lines()
                    .find_map(|line| line.strip_prefix("phone=").map(str::to_owned))
            })
            .is_some_and(|phone| {
                let digits =
                    |text: &str| -> String { text.chars().filter(char::is_ascii_digit).collect() };
                let known = digits(&phone);
                !known.is_empty() && known == digits(linked.split('@').next().unwrap_or(linked))
            })
    {
        match store.seed_owner(linked) {
            Ok(_) => owner.blocked = false,
            Err(error) => {
                tracing::error!(%error, "could not name the chat cache owner");
            }
        }
        return;
    }
    let claim = if pairing {
        true
    } else {
        match (store.owner_jid(), store.blocked_jid()) {
            (Ok(Some(current)), Ok(marker)) => {
                explicit_logout || current != linked || marker.is_some()
            }
            (Ok(None), Ok(Some(_))) => true,
            (Ok(None), Ok(None)) if explicit_logout => true,
            (Ok(None), Ok(None)) => {
                match store.seed_owner(linked) {
                    Ok(_) => owner.blocked = false,
                    Err(error) => {
                        tracing::error!(%error, "could not name the chat cache owner");
                    }
                }
                return;
            }
            (Err(error), _) | (_, Err(error)) => {
                tracing::error!(%error, "could not read the chat cache owner");
                owner.blocked = true;
                owner.notice = Some(format!(
                    "The chat cache's owner could not be read ({error}), so its chats are kept untouched and not shown until that is resolved. Copy diagnostics and send the report."
                ).into());
                return;
            }
        }
    };
    if !claim {
        owner.blocked = false;
        return;
    }
    let backup_path = cache_path.to_path_buf();
    match store.claim_owner(linked, explicit_logout, |store| {
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S%.3f");
        let backup = backup_path.with_extension(format!("db.bak-{stamp}-{}", std::process::id()));
        store.backup_to(&backup)?;
        Ok(backup)
    }) {
        Ok(OwnerClaim::Claimed { cleared: None }) => {
            mark_done(explicit_logout);
            owner.blocked = false;
        }
        Ok(OwnerClaim::Claimed {
            cleared: Some(backup),
        }) => {
            *book = ChatBook::default();
            book.set_open(owner.open.as_ref());
            owner.blocked = false;
            owner.reset = true;
            match &backup {
                Some(backup) => {
                    owner.notice = Some(format!(
                        "A different account is paired, so the previous account's chat list was backed up whole to {} and cleared. Copy diagnostics and send the report if that was not intended.",
                        backup.display()
                    ).into());
                    tracing::warn!(%linked, backup = %backup.display(),
                        "paired as a different account; backed up and cleared the chat cache");
                }
                None => {
                    tracing::warn!(%linked,
                        "previous account logged out explicitly; chat cache cleared with no backup copy");
                }
            }
            mark_done(explicit_logout);
        }
        Ok(OwnerClaim::ClearedUnnamed { backup, error }) => {
            *book = ChatBook::default();
            book.set_open(owner.open.as_ref());
            owner.blocked = false;
            owner.reset = true;
            let kept = match &backup {
                Some(backup) => format!("backed up whole to {} and cleared", backup.display()),
                None => "cleared with no backup copy, as the explicit log out asked".to_owned(),
            };
            owner.notice = Some(format!(
                "A different account is paired, so the previous account's chat list was {kept}, but naming the new owner failed ({error}); it retries on reconnect."
            ).into());
            mark_done(explicit_logout);
        }
        Ok(OwnerClaim::Kept {
            owner: previous,
            backup,
            error,
        }) => {
            let previous = previous.as_deref().unwrap_or("a previous account");
            let kept = match &backup {
                Some(backup) => format!(
                    "was backed up whole to {} but could not be cleared ({error})",
                    backup.display()
                ),
                None => format!("could not be backed up ({error})"),
            };
            owner.notice = Some(format!(
                "A different account is paired, but the previous account's chat list {kept}, so it was kept, untouched, in {} under {previous}, and is not shown or filed into as the new account's. Restart to retry; copy diagnostics and send the report.",
                cache_path.display()
            ).into());
            tracing::error!(%error,
                "could not claim the chat cache; previous chats kept blocked");
            *book = store.load().unwrap_or_default();
            book.set_open(owner.open.as_ref());
            owner.blocked = true;
        }
        Err(error) => {
            tracing::error!(%error, "could not claim the chat cache");
            owner.blocked = true;
            owner.notice = Some(format!(
                "The chat cache could not be claimed for the paired account ({error}), so the previous account's chats are kept untouched and not shown. Copy diagnostics and send the report."
            ).into());
        }
    }
}

fn handle(
    book: &mut ChatBook,
    store: &mut ChatStore,
    cache_path: &Path,
    account: &Account,
    owner: &mut OwnerState,
    input: Input,
) {
    match input {
        Input::Event(event) if matches!(*event, Event::PairSuccess(_)) => {
            if let Event::PairSuccess(success) = &*event {
                let linked = success.id.to_non_ad().to_string();
                // Phone JID only: a LID owner would make a same-
                // account relink look like a different account.
                if linked.ends_with("@s.whatsapp.net") {
                    settle_owner(store, book, &linked, true, cache_path, owner);
                } else {
                    tracing::warn!(%linked,
                        "paired JID is not a phone JID; chat cache owner unchanged");
                }
            }
        }
        Input::Event(event) if matches!(*event, Event::Connected(_)) => {
            if let Some(linked) = account.own_jid() {
                settle_owner(store, book, &linked, false, cache_path, owner);
            }
        }
        Input::Event(event) if matches!(*event, Event::LoggedOut(_)) => {
            // Never wipe on LoggedOut alone (phone unlink, dropped
            // session): history is sent once. Clearing waits for a
            // different account's pairing; explicit log out deletes
            // the account folder at next start, by user's choice.
            tracing::warn!("logged out; keeping the chat cache");
        }
        Input::Event(event) => {
            if !owner.blocked {
                for change in changes(&event) {
                    // A stale mark-read replay over a zeroed
                    // counter: recount the stored incoming
                    // messages it does not cover, so recovery
                    // restores the exact badge, not just one.
                    let recount = match &change {
                        ChatChange::Read(id, true, Some(covered)) => book
                            .unread_recovery(id, *covered)
                            .map(|(addresses, after)| (id.clone(), addresses, after)),
                        _ => None,
                    };
                    book.apply(change);
                    if let Some((id, addresses, after)) = recount {
                        let messages_path = cache_path.with_file_name("messages.db");
                        if let Some(count) = stored_unread_count(&messages_path, &addresses, after)
                            && count > 0
                        {
                            book.apply(ChatChange::RecoverUnread(id, count));
                        }
                    }
                }
            }
        }
        Input::Open(id) => {
            owner.open.clone_from(&id);
            book.set_open(id.as_ref());
        }
        Input::Change(change) => {
            if !owner.blocked {
                book.apply(change);
            }
        }
        Input::Tick => {}
    }
}

/// Opens the cache; on failure falls back to memory with a banner
/// notice. The file is never deleted or truncated here.
fn open_store(path: &Path) -> Option<(ChatStore, OwnerState)> {
    match ChatStore::open(path) {
        Ok(store) => Some((store, OwnerState::default())),
        Err(error) => {
            tracing::error!(%error, path = %path.display(), "could not open the chat cache");
            ChatStore::in_memory()
                .inspect_err(|error| {
                    tracing::error!(%error, "could not create an in-memory chat cache");
                })
                .ok()
                .map(|store| {
                    (
                        store,
                        OwnerState {
                            fell_back: true,
                            notice: Some(
                                format!(
                                    "The chat cache {} could not be opened, so this run keeps the chat list in memory only. The file itself is untouched; restart to retry.",
                                    path.display()
                                )
                                .into(),
                            ),
                            ..OwnerState::default()
                        },
                    )
                })
        }
    }
}

fn snapshot(
    book: &ChatBook,
    names: &Arc<HashMap<ChatId, PersonName>>,
    notice: Option<SharedString>,
) -> Snapshot {
    let now = unix_now();
    let addresses = book.addresses();
    let rows = |chats: Vec<&Chat>| -> Arc<[ChatRow]> {
        chats
            .into_iter()
            .map(|chat| {
                let aliases = addresses.get(&chat.id).map_or(&[][..], Vec::as_slice);
                ChatRow::new(book, chat, aliases, names, now)
            })
            .collect()
    };
    // The Snoozed folder shows every snoozed chat, the locked ones
    // included: a chat that is both is in neither `listed` nor
    // `snoozed`, and that left it in no folder at all. The rail counts
    // the locked rows separately, so `snoozed` itself stays as it is
    // and the two sets are joined here.
    let snoozed: Vec<&Chat> = book
        .snoozed(now)
        .into_iter()
        .chain(book.locked_snoozed(now))
        .collect();
    Snapshot {
        rows: rows(book.listed(now)),
        archived: rows(book.archived()),
        snoozed: rows(snoozed),
        locked: rows(book.locked()),
        favorites: Arc::from(book.favorites()),
        names: names.clone(),
        notice,
        repaired: Vec::new(),
        unmuted: Vec::new(),
    }
}

pub(crate) fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(by: Option<By>, text: Option<&str>) -> Said {
        Said {
            by,
            text: text.map(SharedString::from),
            kind: ContentKind::Text,
            deleted: false,
        }
    }

    #[test]
    fn an_arabic_message_reads_right_to_left_despite_its_latin_prefix() {
        // The row draws "You: مرحبا" and "Ana: مرحبا"; the prefix is
        // Latin, so deciding from the drawn line would read left to
        // right and the preview would not right-align.
        assert!(said(Some(By::Me), Some("مرحبا، كيف حالك؟")).is_rtl());
        assert!(
            said(
                Some(By::Author {
                    name: "Ana".into(),
                    seed: "ana".into()
                }),
                Some("مرحبا Hello 123")
            )
            .is_rtl()
        );
    }

    #[test]
    fn an_english_message_reads_left_to_right_whatever_its_author() {
        assert!(!said(Some(By::Me), Some("Hello")).is_rtl());
        assert!(
            !said(
                Some(By::Author {
                    name: "أحمد".into(),
                    seed: "ahmad".into()
                }),
                Some("Hello")
            )
            .is_rtl()
        );
        assert!(!said(None, Some("Hello مرحبا")).is_rtl());
    }

    #[test]
    fn a_preview_names_mentions_by_number_and_lid_and_keeps_unknown_digits() {
        let names = HashMap::from([
            (
                ChatId::new("260977000001@s.whatsapp.net"),
                PersonName {
                    saved: Some("Christopher Rollout LTS".to_owned()),
                    chosen: None,
                    business: None,
                    username: None,
                },
            ),
            (
                ChatId::new("75595853598825@lid"),
                PersonName {
                    saved: None,
                    chosen: Some("Gift TL".to_owned()),
                    business: None,
                    username: None,
                },
            ),
        ]);
        assert_eq!(
            named_preview("@260977000001 @75595853598825 @123456789 please go", &names),
            "@Christopher Rollout LTS @Gift TL @123456789 please go"
        );
    }

    #[test]
    fn a_group_preview_names_its_sender_saved_username_or_number() {
        let lid = ChatId::new("75595853598825@lid");
        let names = HashMap::from([(
            lid.clone(),
            PersonName {
                saved: Some("QORIX-store".to_owned()),
                chosen: Some("qorix".to_owned()),
                business: None,
                username: Some("qorixstore".to_owned()),
            },
        )]);
        // Saved wins over the chosen name the message carried.
        assert_eq!(
            author_label(&names, &lid, Some("qorix"), Some("+260 977 000001".into())),
            "QORIX-store"
        );
        // Unsaved, no chosen name: the username, then the number.
        let bare = HashMap::from([(
            lid.clone(),
            PersonName {
                saved: None,
                chosen: None,
                business: None,
                username: Some("qorixstore".to_owned()),
            },
        )]);
        assert_eq!(author_label(&bare, &lid, None, None), "@qorixstore");
        assert_eq!(
            author_label(&HashMap::new(), &lid, None, Some("+260 977 000001".into())),
            "+260 977 000001"
        );
        assert_eq!(
            author_label(&HashMap::new(), &lid, Some("qorix"), None),
            "~ qorix"
        );
    }

    #[test]
    fn media_without_a_caption_reads_left_to_right() {
        assert!(!said(Some(By::Me), None).is_rtl());
    }
}
