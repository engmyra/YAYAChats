use std::collections::{HashMap, HashSet};

use natizap_protocol::{ChatId, ContentKind, PersonName};

/// `name` as a name to show: trimmed, and nothing when it is
/// blank — WhatsApp sends empty and whitespace names, and one
/// must not win over a real name under another address, or
/// replace "Unknown contact" with a blank.
fn named(name: &Option<String>) -> Option<String> {
    name.as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
}

/// How far a chat's latest message, sent by this account, has gone:
/// the ticks at the left of its preview, as in its bubble. A group
/// follows the bubble: the first delivered/read receipt moves it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum PreviewDelivery {
    Sending,
    Sent,
    Delivered,
    Read,
}

impl PreviewDelivery {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Sending => "sending",
            Self::Sent => "sent",
            Self::Delivered => "delivered",
            Self::Read => "read",
        }
    }

    pub(crate) fn from_name(name: &str) -> Option<Self> {
        [Self::Sending, Self::Sent, Self::Delivered, Self::Read]
            .into_iter()
            .find(|delivery| delivery.name() == name)
    }
}

/// The latest message of a chat, as shown under its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Preview {
    /// What it is: text, a photo, a sticker…
    pub(crate) kind: ContentKind,
    /// Its text, a caption or a file's name; empty when it has none.
    pub(crate) text: String,
    /// When it was sent, in Unix seconds.
    pub(crate) sent_at: i64,
    /// Whether this account sent it.
    pub(crate) from_me: bool,
    /// Who sent it, for group chats: the name they chose, as the
    /// message carried it. The row resolves the shown name from
    /// `author_id` (saved, business, username, number); this is
    /// the fallback for a preview stored before the address was.
    pub(crate) author: Option<String>,
    /// The sender's address, for group chats (fix437): without
    /// it an unsaved sender with no chosen name showed no name
    /// at all in the preview, and a saved name never replaced
    /// the chosen one.
    pub(crate) author_id: Option<ChatId>,
    /// Its message id: the exact anchor a history ask counts back from.
    pub(crate) id: Option<String>,
    /// How far it has gone, when this account sent it.
    pub(crate) delivery: Option<PreviewDelivery>,
    /// Deleted for everyone (fix535): the row reads "This
    /// message was deleted", never the text it carried.
    pub(crate) deleted: bool,
}

impl Preview {
    /// A call, missed or not, however it arrived: as a call
    /// record, a call stub message, or a history preview. A
    /// call is not a message and never counts unread (fix522,
    /// fix536).
    pub(crate) fn is_call(&self) -> bool {
        matches!(
            self.kind,
            ContentKind::VoiceCall
                | ContentKind::VideoCall
                | ContentKind::MissedVoiceCall
                | ContentKind::MissedVideoCall
        )
    }
}

/// How long a chat stays muted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mute {
    /// Until unmuted by hand.
    Forever,
    /// Until this Unix time, in seconds.
    Until(i64),
}

impl Mute {
    /// The mute in seconds, as the book counts: a stamp in
    /// milliseconds (WhatsApp's app-state unit, and what an older
    /// cache may hold) is read back to seconds, so a timed mute
    /// never stands for tens of thousands of years.
    pub(crate) fn in_seconds(self) -> Self {
        match self {
            Self::Until(until) if until > 100_000_000_000 => Self::Until(until / 1000),
            other => other,
        }
    }

    /// Whether the mute still stands at Unix time `now`.
    pub(crate) fn stands(self, now: i64) -> bool {
        match self.in_seconds() {
            Self::Forever => true,
            Self::Until(until) => until > now,
        }
    }

    /// The mute while it still stands at `now`, in seconds;
    /// `None` once a timed mute has run out.
    pub(crate) fn live(self, now: i64) -> Option<Self> {
        self.stands(now).then(|| self.in_seconds())
    }
}

/// Unix time now, in seconds.
fn now_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX)
        })
}

/// A chat as the list knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent flags of a chat, each a column of the store"
)]
pub(crate) struct Chat {
    /// The chat's address.
    pub(crate) id: ChatId,
    /// Group subject, or the name WhatsApp attached to the chat.
    pub(crate) subject: Option<String>,
    /// The latest message.
    pub(crate) preview: Option<Preview>,
    /// Latest activity, in Unix seconds; orders the list.
    pub(crate) active_at: i64,
    /// Messages received since the chat was last read.
    pub(crate) unread: u32,
    /// Marked as unread by hand, independently of `unread`.
    pub(crate) marked_unread: bool,
    /// Latest message time known read here or on another device:
    /// the guard that keeps unread recovery (below) from
    /// resurrecting a badge the user already read away in this
    /// app, whose opening sends a receipt but may leave the
    /// phone's mark-read action covering only older messages.
    pub(crate) read_until: Option<i64>,
    /// Latest message time read in this app itself: opened,
    /// marked read here, or replied to. A history snapshot
    /// whose evidence ends at or before it predates that
    /// reading, so its unread count must not resurrect the
    /// badge. Kept apart from `read_until`, which a phone
    /// mark-read also sets: the phone's own history count
    /// still recovers a counter its replay zeroed.
    pub(crate) read_here_until: Option<i64>,
    /// When the chat was pinned, in Unix seconds.
    pub(crate) pinned_at: Option<i64>,
    /// Whether, and until when, notifications are silenced.
    pub(crate) mute: Option<Mute>,
    /// Hidden in the archive.
    pub(crate) archived: bool,
    /// Seconds new messages last before disappearing, when they do.
    pub(crate) disappearing: Option<u32>,
    /// Among the favorites the phone keeps.
    pub(crate) favorite: bool,
    /// Locked on this computer: out of the list, behind the app lock.
    pub(crate) locked: bool,
    /// Whether its files download on their own on this computer:
    /// `None` follows the account setting, `Some(true)` always,
    /// `Some(false)` never. Local only; nothing is sent to WhatsApp.
    pub(crate) auto_download: Option<bool>,
    /// Snoozed on this computer until this Unix time: out of the list,
    /// in the Snoozed folder, and silent. Local only.
    pub(crate) snoozed_until: Option<i64>,
    /// Blurred on this computer: its name, preview and messages hide
    /// until hovered. Local only.
    pub(crate) blurred: bool,
}

impl Chat {
    fn new(id: ChatId) -> Self {
        Self {
            id,
            subject: None,
            preview: None,
            active_at: 0,
            unread: 0,
            marked_unread: false,
            read_until: None,
            read_here_until: None,
            pinned_at: None,
            mute: None,
            archived: false,
            favorite: false,
            locked: false,
            auto_download: None,
            snoozed_until: None,
            blurred: false,
            disappearing: None,
        }
    }

    /// Whether notifications are silenced at Unix time `now`.
    #[must_use]
    pub(crate) fn is_muted(&self, now: i64) -> bool {
        self.mute.is_some_and(|mute| mute.stands(now))
    }

    /// Whether the chat is snoozed at Unix time `now`.
    #[must_use]
    pub(crate) fn is_snoozed(&self, now: i64) -> bool {
        self.snoozed_until.is_some_and(|until| until > now)
    }

    /// Latest activity the row itself evidences: its ordering
    /// time or its preview's, whichever is newer. This is what
    /// a deleted-chat tombstone is judged against (fix444): a
    /// row evidencing nothing after the deletion is the stub a
    /// setting replay made, not the chat come back.
    fn activity(&self) -> i64 {
        self.active_at
            .max(self.preview.as_ref().map_or(0, |preview| preview.sent_at))
    }

    /// A row no message or subject ever made: no preview, no
    /// activity, and none of the state kept only on this
    /// computer (lock, blur, snooze, download choice) or the
    /// phone's favorites, which no replay here can restore.
    /// What is left — a pin, a mute, an archive, a read mark —
    /// is exactly what a connect-time setting replay creates
    /// for a chat deleted before tombstones were kept, and the
    /// phone replays it again if the chat truly stands.
    fn is_empty_stub(&self) -> bool {
        self.preview.is_none()
            && self.active_at == 0
            && !self.locked
            && !self.blurred
            && self.snoozed_until.is_none()
            && self.auto_download.is_none()
            && !self.favorite
    }

    /// Notes messages up to `at` as read, never moving backwards.
    fn read_up_to(&mut self, at: i64) {
        if at > 0 {
            self.read_until = self.read_until.max(Some(at));
        }
    }

    /// Notes messages up to `at` as read in this app itself,
    /// never moving backwards.
    fn read_here_up_to(&mut self, at: i64) {
        self.read_up_to(at);
        if at > 0 {
            self.read_here_until = self.read_here_until.max(Some(at));
        }
    }

    fn show(&mut self, mut preview: Preview) {
        self.active_at = self.active_at.max(preview.sent_at);
        if self
            .preview
            .as_ref()
            .is_none_or(|current| current.sent_at <= preview.sent_at)
        {
            // The same message seen again (its echo after a receipt,
            // a history snapshot) never moves its ticks backwards.
            if let Some(current) = &self.preview
                && current.from_me
                && preview.from_me
                && current.sent_at == preview.sent_at
                && (current.id.is_none() || preview.id.is_none() || current.id == preview.id)
            {
                preview.delivery = preview.delivery.max(current.delivery);
                preview.id = preview.id.or_else(|| current.id.clone());
            }
            self.preview = Some(preview);
        }
    }

    fn absorb(&mut self, other: Chat) {
        // Whether the absorbed row ever held a message, read before its
        // preview is taken below.
        let held_a_message = other.preview.is_some() || other.active_at != 0;
        // A count collected under one address for messages the
        // other address's row was already read past — here, or
        // on the phone while the app was away (fix591: the
        // mark-read landed under one address, the message
        // under the other) — is stale: adding it resurrects a
        // badge read away before the two addresses were linked.
        let other_at = other.preview.as_ref().map(|preview| preview.sent_at);
        let self_at = self.preview.as_ref().map(|preview| preview.sent_at);
        let other_read_here = other_at.is_some_and(|at| {
            self.read_here_until.is_some_and(|until| until >= at)
                || self.read_until.is_some_and(|until| until >= at)
        });
        let self_read_here = self_at.is_some_and(|at| {
            other.read_here_until.is_some_and(|until| until >= at)
                || other.read_until.is_some_and(|until| until >= at)
        });
        self.subject = self.subject.take().or(other.subject);
        if let Some(preview) = other.preview {
            self.show(preview);
        }
        self.active_at = self.active_at.max(other.active_at);
        // The two addresses collected their arrivals apart, each
        // counted once under one of them, so the merged chat
        // holds both counts; the larger alone left split chats
        // showing fewer unread than they hold, or none worth
        // the name beside a preview that is plainly new.
        self.unread = (if self_read_here { 0 } else { self.unread })
            .saturating_add(if other_read_here { 0 } else { other.unread });
        self.marked_unread |= other.marked_unread;
        self.read_until = self.read_until.max(other.read_until);
        self.read_here_until = self.read_here_until.max(other.read_here_until);
        self.pinned_at = self.pinned_at.max(other.pinned_at);
        // A timed mute that has run out is no mute: it must not
        // win over the other address's live one, nor stand again.
        let now = now_seconds();
        self.mute = self
            .mute
            .and_then(|mute| mute.live(now))
            .or_else(|| other.mute.and_then(|mute| mute.live(now)));
        self.favorite |= other.favorite;
        self.auto_download = self.auto_download.or(other.auto_download);
        self.blurred |= other.blurred;
        // The three that can take the chat out of the list travel only
        // from a row that held a message. A row that existed because a
        // name arrived for the address was never a conversation, and
        // its archive, lock or snooze would hide the one that is:
        // `listed` leaves out all three.
        if held_a_message {
            self.archived &= other.archived;
            self.locked |= other.locked;
            self.snoozed_until = self.snoozed_until.max(other.snoozed_until);
        }
    }
}

/// What a person is called. Kept apart from chats: names arrive for
/// everyone in the address book, not only for people with a chat.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Person {
    /// Name saved in the phone's address book.
    pub(crate) contact_name: Option<String>,
    /// Name the person chose for themselves.
    pub(crate) push_name: Option<String>,
    /// For a business account, the name WhatsApp verified for it.
    pub(crate) business_name: Option<String>,
    /// Their Meta username, without the `@`, when published.
    pub(crate) username: Option<String>,
    /// WhatsApp vouches for the business, which then shows a seal.
    pub(crate) verified: bool,
    /// WhatsApp was already asked whether this is a business, so it is not
    /// asked again.
    pub(crate) looked_up: bool,
}

/// Snapshot of one chat from a history sync. History can arrive after live
/// messages, so it never replaces newer information.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct HistoryChat {
    /// Group subject or WhatsApp's name for the chat.
    pub(crate) name: Option<String>,
    /// The newest message in the snapshot.
    pub(crate) preview: Option<Preview>,
    /// Latest activity, in Unix seconds.
    pub(crate) active_at: i64,
    /// Unread messages at snapshot time, when the snapshot carries a
    /// count at all: a stub for the address a chat moved away from can
    /// arrive without one, and reading that silence as zero wiped the
    /// counter off a chat holding unread messages.
    pub(crate) unread: Option<u32>,
    /// Marked as unread by hand, when the snapshot says.
    pub(crate) marked_unread: Option<bool>,
    /// When the chat was pinned.
    pub(crate) pinned_at: Option<i64>,
    /// Whether the snapshot said anything about pinning at all:
    /// `pinned_at: None` with this set means unpinned on the
    /// phone, without it means the snapshot was silent.
    pub(crate) pinned_known: bool,
    /// Mute state.
    pub(crate) mute: Option<Mute>,
    /// Archived.
    pub(crate) archived: bool,
    /// Seconds new messages last, when they disappear.
    pub(crate) disappearing: Option<u32>,
}

/// A pin or unpin, with when WhatsApp says it happened and
/// whether it is the connect-time full-sync replay: the replay
/// carries every `pin_v1` index the account holds, including a
/// stale one under the address a chat moved away from (the LID
/// beside its phone number, say), in no promised order. Without
/// the time and the provenance an old alias unpin replayed after
/// the live pin unpinned the chat here while the phone kept it
/// pinned, so fewer pins showed than the phone holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PinChange {
    /// When the chat was pinned, or `None` for an unpin.
    pub(crate) pinned_at: Option<i64>,
    /// When the pin/unpin action was made, Unix seconds; 0 when
    /// the source does not say.
    pub(crate) action_at: i64,
    /// The connect-time app-state replay, not a live action.
    pub(crate) full_sync: bool,
}

impl PinChange {
    /// A pin/unpin made here and now, from the list menu.
    pub(crate) fn local(pinned_at: Option<i64>, now: i64) -> Self {
        Self {
            pinned_at,
            action_at: now,
            full_sync: false,
        }
    }
}

/// An archive, delete or clear, with which messages the action
/// covers and when it was made: app-state sync replays these at
/// every connect, including a stale one under the address a chat
/// moved away from (its LID beside its phone number, say), whose
/// range ends at the stub's last message. A genuine phone action
/// on the live chat covers its latest message and was made after
/// it, whichever address WhatsApp addresses it to; the replayed
/// stub covers only older messages. Without the range the two
/// were told apart by address alone, so a phone archive/delete
/// addressed to the alias was dropped with the stub and the chat
/// stayed in the list here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CoveredAction {
    /// Messages sent up to this Unix time are the ones the action
    /// was made over, when the source says; `None` is a deliberate
    /// action here and now, covering everything the chat holds.
    pub(crate) covered_until: Option<i64>,
    /// When the action was made, Unix seconds; 0 when the source
    /// does not say.
    pub(crate) action_at: i64,
    /// The connect-time app-state replay, not a live action.
    pub(crate) full_sync: bool,
}

impl CoveredAction {
    /// An action made here and now, from the list menu.
    pub(crate) fn local(now: i64) -> Self {
        Self {
            covered_until: None,
            action_at: now,
            full_sync: false,
        }
    }
}

/// One fact learned about the chats, from history or live updates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ChatChange {
    /// A chat as seen in a history sync.
    History(ChatId, HistoryChat),
    /// A new message arrived or was sent.
    Message(ChatId, Preview),
    /// A message was deleted for everyone (fix535): when it
    /// heads its chat, the preview becomes the deleted line
    /// instead of keeping the removed text. Chat and id.
    MessageDeleted(ChatId, String),
    /// WhatsApp accepted a sent message: chat, its local id
    /// (the preview's id while sending), its real id.
    Accepted(ChatId, String, String),
    /// A call ended in this chat, as its preview. A call is not
    /// a message: no-answer, declined, and calls done on the
    /// phone preview here but never count the chat unread
    /// (fix522); only messages do. The call history re-files
    /// every kept call at startup, so the same call (its id)
    /// and older ones change nothing again.
    Call(ChatId, Preview),
    /// Two JIDs address the same chat: WhatsApp moves 1:1 chats from phone
    /// numbers to LIDs and still uses both.
    SameChat(ChatId, ChatId),
    /// A group's subject, learned outside a history sync (a group
    /// just made here has no history yet, and its creation stub
    /// carries no name), with when it was learned, in Unix seconds.
    Subject(ChatId, String, i64),
    /// A group renamed, here or on the phone. Unlike [`Self::Subject`]
    /// it is not news of activity: the chat keeps its place in the
    /// list, only its name changes.
    Renamed(ChatId, String),
    /// Name from the phone's address book.
    ContactName(ChatId, String),
    /// Name the person chose for themselves.
    PushName(ChatId, String),
    /// Their Meta username, without the `@`, learned from the
    /// contacts service beside their pairing.
    Username(ChatId, String),
    /// A business account's verified name, and whether WhatsApp vouches for
    /// it with a seal, when the source says.
    BusinessName(ChatId, String, Option<bool>),
    /// WhatsApp answered whether the chat is a business.
    LookedUp(ChatId),
    /// Pinned, or unpinned, as [`PinChange`] says.
    Pinned(ChatId, PinChange),
    /// Muted, or unmuted.
    Muted(ChatId, Option<Mute>),
    /// New messages disappear after this many seconds, or stay.
    Disappearing(ChatId, Option<u32>),
    /// Archived or unarchived, as [`CoveredAction`] says.
    Archived(ChatId, bool, CoveredAction),
    /// Read on another device (`true`) or marked as unread (`false`),
    /// covering messages sent up to the given Unix time when the
    /// source says which ones it covers. App-state sync replays
    /// this action at every connect, long after newer messages
    /// arrived unread: unbounded, the replay zeroed their counter
    /// and the row looked read while the phone still showed it
    /// unread. `None` is a deliberate action here and now, covering
    /// everything the chat holds.
    Read(ChatId, bool, Option<i64>),
    /// These messages were read on another device: the chat is read
    /// only when its latest message is among them, so a replayed
    /// receipt for an older message never clears a newer unread one.
    ReadMessages(ChatId, Vec<String>),
    /// Unread recounted from the stored messages after a stale
    /// mark-read replay proved the counter had been zeroed by an
    /// older build: raises the counter to the count, never lowers.
    RecoverUnread(ChatId, u32),
    /// Messages cleared; the chat stays.
    Cleared(ChatId, CoveredAction),
    /// A delivered/read receipt for these messages in this chat:
    /// the preview's ticks move forward when it is one of them (or
    /// carries no id, as a message sent from this computer does
    /// until WhatsApp echoes it).
    PreviewDelivery(ChatId, Vec<String>, PreviewDelivery),
    /// The chat was deleted.
    Deleted(ChatId, CoveredAction),
    /// The favorites, the whole list: every other chat is none.
    Favorites(Vec<ChatId>),
    /// Locked on this computer, or unlocked.
    Locked(ChatId, bool),
    /// Its files download on their own, or follow the account setting.
    AutoDownload(ChatId, Option<bool>),
    /// Snoozed on this computer until the given Unix time, or woken.
    Snoozed(ChatId, Option<i64>),
    /// Blurred on this computer, or shown again.
    Blurred(ChatId, bool),
}

/// What changed since the last [`ChatBook::take_dirty`], for persistence.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Dirty {
    /// Chats added, changed or removed; look each up to tell which.
    pub(crate) chats: HashSet<ChatId>,
    /// New `(alias, chat)` pairs.
    pub(crate) aliases: Vec<(ChatId, ChatId)>,
    /// Alias rows to delete: a survivor naming itself is not an
    /// alias, and keeping the row let a restored or relinked
    /// cache carry the duplicate-reading state forward.
    pub(crate) removed_aliases: Vec<ChatId>,
    /// People whose names changed.
    pub(crate) people: HashSet<ChatId>,
    /// Deleted-chat tombstones added, moved or cleared; look
    /// each up in the book to tell which, as with `chats`.
    pub(crate) deleted_chats: HashSet<ChatId>,
}

/// Every known chat, and the rules for folding changes into them.
#[derive(Debug, Default)]
pub(crate) struct ChatBook {
    chats: HashMap<ChatId, Chat>,
    aliases: HashMap<ChatId, ChatId>,
    /// Deleted chats and when they were deleted (fix444),
    /// keyed by the address the chat is resolved to. The row
    /// going was not enough: app-state full sync replays the
    /// chat's mute, pin, archive and read indexes at every
    /// connect, and each replay created the row again as an
    /// empty stub. A tombstone blocks those setting replays
    /// and any history or message no newer than the deletion;
    /// activity newer than it is the chat come back, and
    /// clears the tombstone. Persisted in `deleted_chats`, so
    /// it holds across restarts, and swept onto the surviving
    /// address whenever addresses merge.
    deleted: HashMap<ChatId, i64>,
    /// Names by the address they arrived under; a chat finds them through any
    /// of its addresses.
    people: HashMap<ChatId, Person>,
    /// The chat on screen: what arrives there is read as it arrives.
    open: Option<ChatId>,
    /// Newest pin/unpin action time applied per chat this run:
    /// the full-sync replay can carry an older duplicate index
    /// after a newer one, and the older must not win. Memory
    /// only; the replay it guards against is per connect.
    pin_action_at: HashMap<ChatId, i64>,
    /// Newest archive/unarchive action time applied or confirmed
    /// per chat this run, as `pin_action_at` for pins: app-state
    /// full sync replays every archive index at every connect,
    /// and a replay older than the newest decision this run (a
    /// manual unarchive here, say) must not undo it. Memory
    /// only; the replay it guards against is per connect, and
    /// the archived flag itself is persisted, so a replay that
    /// merely confirms it needs no time to be a no-op.
    archive_action_at: HashMap<ChatId, i64>,
    /// Archive actions already logged as skipped this run, by
    /// the address they were made to, the state they asked for,
    /// when they were made and why they were skipped: the same
    /// stale-alias or unknown-chat index replayed at every
    /// reconnect is logged once a run, not once a connect. The
    /// action itself is still judged afresh each time; only
    /// its log line is remembered.
    archive_skip_logged: HashSet<(ChatId, bool, i64, &'static str)>,
    /// Pin changes received/applied/skipped this run, for the
    /// diagnostic log line: counts only, never which chat.
    pin_counts: (u32, u32, u32),
    /// The favorites as the phone last sent them, whole and in
    /// its order, addresses as sent: sending a change back
    /// replaces the phone's whole list, so a list rebuilt from
    /// the known chats alone would drop a favorite whose chat
    /// is not known here and shuffle the rest. Seeded at
    /// restore from the persisted favorite chats until the
    /// phone's list next arrives.
    favorites: Vec<ChatId>,
    /// Message ids the phone read before those messages filed
    /// here (fix591): at connect the read-elsewhere receipt can
    /// land ahead of the offline message it covers, and judging
    /// it only against the preview standing then forgot it, so
    /// the message filed unread although the phone had read it.
    /// Memory only, bounded per chat; the receipt it guards
    /// against is replayed per connect.
    read_elsewhere_ids: HashMap<ChatId, Vec<String>>,
    dirty: Dirty,
}

impl ChatBook {
    /// Rebuilds a book from persisted chats, aliases, people
    /// and deleted-chat tombstones.
    pub(crate) fn restore(
        chats: impl IntoIterator<Item = Chat>,
        aliases: impl IntoIterator<Item = (ChatId, ChatId)>,
        people: impl IntoIterator<Item = (ChatId, Person)>,
        deleted: impl IntoIterator<Item = (ChatId, i64)>,
    ) -> Self {
        // A `@call` pseudo-chat an earlier run filed a missed
        // call under (fix412) heals away on restore: it named
        // nobody ("Unknown contact" tab/list/header), and the
        // call itself refiles under its real peer from the
        // synced record. Marked dirty so persistence drops it.
        let mut phantom: Vec<ChatId> = Vec::new();
        let chats: Vec<Chat> = chats
            .into_iter()
            .filter(|chat| {
                let keep = !chat.id.is_call_pseudo();
                if !keep {
                    phantom.push(chat.id.clone());
                }
                keep
            })
            .collect();
        let mut book = Self {
            chats: chats
                .into_iter()
                .map(|chat| (chat.id.clone(), chat))
                .collect(),
            // A broadcast or channel is nobody's other address:
            // a status poster's alternate was once linked to
            // `status@broadcast`, which then swallowed that
            // person's chat whole. Drop such aliases on the way
            // in, healing a cache that already holds one. A
            // self-alias is dropped too: an old backup can carry
            // survivor -> survivor, and it must not re-enter the
            // book on restore/relink.
            aliases: aliases
                .into_iter()
                .filter(|(alias, chat)| {
                    alias != chat && alias.is_conversation() && chat.is_conversation()
                })
                .collect(),
            // Tombstones as persisted, before the sweep below
            // moves each onto the address its chat resolves
            // to: a delete filed under the LID and a row under
            // the number (or the other way round) are one chat.
            deleted: deleted.into_iter().collect(),
            people: people.into_iter().collect(),
            open: None,
            pin_action_at: HashMap::new(),
            archive_action_at: HashMap::new(),
            archive_skip_logged: HashSet::new(),
            pin_counts: (0, 0, 0),
            favorites: Vec::new(),
            read_elsewhere_ids: HashMap::new(),
            dirty: Dirty {
                chats: phantom.into_iter().collect(),
                ..Dirty::default()
            },
        };
        // Empty stubs an earlier run persisted — a setting
        // replay resurrecting a chat deleted before
        // tombstones were kept — heal away here, marked dirty
        // so persistence drops them, as the phantom above.
        let stubs: Vec<ChatId> = book
            .chats
            .values()
            .filter(|chat| chat.is_empty_stub())
            .map(|chat| chat.id.clone())
            .collect();
        for stub in stubs {
            book.chats.remove(&stub);
            book.dirty.chats.insert(stub);
        }
        // A row and a tombstone for one chat, however they
        // came to stand together: activity newer than the
        // deletion is the chat come back and clears the
        // tombstone; anything older is the stub the deletion
        // already answered, and the row goes.
        book.sweep_deleted();
        // Until the phone's whole list next arrives, the
        // persisted favorite chats are the best list there is.
        book.favorites = book
            .chats
            .values()
            .filter(|chat| chat.favorite)
            .map(|chat| chat.id.clone())
            .collect();
        book
    }

    /// Moves chats an earlier run merged under a LID address onto the
    /// phone number the same person is known by (and a bot chat
    /// merged under its phone-number alias back onto its `@bot`
    /// address), once per start, and
    /// returns each move as `(from, to)` for the log. It is the same
    /// chat either way; what changes is which address names it, so the
    /// list can title it, search can match its digits, and the messages
    /// filed under the phone number belong to it again. A second run
    /// finds nothing to move.
    pub(crate) fn heal_lid_rows(&mut self) -> Vec<(ChatId, ChatId)> {
        let mut repairs: Vec<(ChatId, ChatId)> = self
            .aliases
            .iter()
            .filter_map(|(alias, keep)| {
                let old = final_chat(&self.aliases, keep);
                // A bot chat merged under its phone-number alias
                // by an earlier run moves back onto its `@bot`
                // address, the only one it receives on; a
                // person's chat merged under a LID moves onto
                // the phone number, as before.
                let repair = (alias.is_bot() && !old.is_bot())
                    || (alias.phone_number().is_some()
                        && old.phone_number().is_none()
                        && !old.is_bot());
                repair.then(|| (alias.clone(), old))
            })
            .collect();
        // A fixed order, so two starts repair the same way.
        repairs.sort();
        // Where each LID's chat ends up. Two phone numbers can name the
        // same LID - the same person saved twice, or a number changed
        // and both kept - and the first repair of the pass moves the
        // row; the second finds it gone and follows it to that survivor.
        let mut survivors: HashMap<ChatId, ChatId> = HashMap::new();
        let mut moved: Vec<(ChatId, ChatId)> = Vec::new();
        for (phone, old) in repairs {
            if survivors.contains_key(&old) {
                // Moved already by an earlier entry of this pass. Its
                // own address is pointed at the survivor below, with
                // every other address that led to the LID.
                continue;
            }
            let survivor = match self.chats.remove(&old) {
                Some(mut chat) => {
                    chat.id = phone.clone();
                    match self.chats.remove(&phone) {
                        // A row is here under the phone number already:
                        // fold the LID row into it rather than overwrite
                        // it, so a preview, a count or a flag only one of
                        // them held is not lost.
                        Some(mut existing) => {
                            existing.absorb(chat);
                            self.chats.insert(phone.clone(), existing);
                        }
                        None => {
                            self.chats.insert(phone.clone(), chat);
                        }
                    }
                    self.dirty.chats.insert(old.clone());
                    self.dirty.chats.insert(phone.clone());
                    if self.open.as_ref() == Some(&old) {
                        self.open = Some(phone.clone());
                    }
                    moved.push((old.clone(), phone.clone()));
                    phone.clone()
                }
                // No row under the LID: the chat is filed under the
                // phone number already, or nowhere. Every address that
                // led there still points at this phone number below.
                None => phone.clone(),
            };
            survivors.insert(old, survivor);
        }
        // Every address that led to one of those LIDs leads to its
        // survivor now, in one pass over the whole map rather than one
        // rewrite inside the move loop: a rewrite there could be skipped
        // by an early exit, and the address it skipped filed the chat
        // under a LID again at its next event, so the following start
        // healed the same chat a second time.
        let mut rewrites: Vec<(ChatId, ChatId)> = self
            .aliases
            .iter()
            .filter_map(|(alias, target)| {
                let end = final_chat(&self.aliases, target);
                survivors
                    .get(&end)
                    .map(|survivor| (alias.clone(), survivor.clone()))
            })
            .collect();
        rewrites.extend(
            survivors
                .iter()
                .map(|(old, survivor)| (old.clone(), survivor.clone())),
        );
        for (alias, survivor) in rewrites {
            if alias == survivor {
                // The survivor's own entry can still name the
                // address it came from. Delete it instead of
                // rewriting it to survivor -> survivor: that
                // self-alias persisted, was backed up/restored,
                // and made readings ask for the survivor twice.
                // No entry is the correct state for a chat's own
                // address; resolve() then stops there naturally.
                if self.aliases.remove(&alias).is_some()
                    && !self.dirty.removed_aliases.contains(&alias)
                {
                    self.dirty.removed_aliases.push(alias);
                }
                continue;
            }
            if self.aliases.get(&alias) == Some(&survivor) {
                continue;
            }
            self.aliases.insert(alias.clone(), survivor.clone());
            self.dirty.aliases.push((alias, survivor));
        }
        // A tombstone filed under the address a chat moved
        // away from follows it onto the survivor, and a row
        // the heal just moved onto a tombstoned address is
        // judged against the deletion, as at restore.
        self.sweep_deleted();
        moved
    }

    /// Looks up a chat by any of its JIDs.
    #[must_use]
    pub(crate) fn get(&self, id: &ChatId) -> Option<&Chat> {
        self.chats.get(self.resolve(id))
    }

    /// Whether a stale mark-read covering up to `covered_until`
    /// proves this chat's counter was zeroed and should be
    /// recounted from the stored messages: the same guard the
    /// recovery in `apply` uses, answered before the change is
    /// folded so the worker can count first. Returns every
    /// address the chat goes by and the time to count after.
    pub(crate) fn unread_recovery(
        &self,
        id: &ChatId,
        covered_until: i64,
    ) -> Option<(Vec<ChatId>, i64)> {
        let chat = self.get(id)?;
        let preview = chat.preview.as_ref()?;
        if chat.unread != 0
            || chat.marked_unread
            || preview.from_me
            || preview.sent_at <= covered_until
            || chat
                .read_until
                .is_some_and(|until| preview.sent_at <= until)
        {
            return None;
        }
        let mut addresses = vec![chat.id.clone()];
        addresses.extend(
            self.aliases
                .iter()
                .filter(|(alias, target)| {
                    **alias != chat.id && final_chat(&self.aliases, target) == chat.id
                })
                .map(|(alias, _)| alias.clone()),
        );
        let after = covered_until.max(chat.read_until.unwrap_or(0));
        Some((addresses, after))
    }

    /// Folds one change into the book.
    pub(crate) fn apply(&mut self, change: ChatChange) {
        match change {
            ChatChange::SameChat(a, b) => self.link(&a, &b),
            ChatChange::Deleted(id, action) => {
                let resolved = self.resolve(&id).clone();
                // A delete addressed to an alias whose range ends
                // before the live chat's latest message is a stub
                // for the address the chat moved away from,
                // replayed at connect beside the live conversation
                // under its kept address: resolving it deleted the
                // live row while its messages stayed in the store,
                // so search found the chat and the list did not.
                // A delete covering the latest message is the
                // phone deleting this chat, alias or not. The
                // stale alias delete leaves no tombstone either:
                // the chat lives, and one would block its
                // settings and drop its row at the next sweep.
                if !resolved.is_conversation() {
                    // Status, a channel, a call pseudo-address:
                    // never a chat row, never a tombstone.
                } else if resolved != id && !self.alias_action_current(&resolved, action) {
                    natizap_ui::log_note(&format!(
                        "chat delete for alias {} ignored as stale, chat lives at {}",
                        id.as_str(),
                        resolved.as_str()
                    ));
                } else {
                    // When the deletion was made, as the source
                    // says it: the action's own time, else the
                    // last message it covered. A live action
                    // saying neither is about the chat now.
                    let known_at = if action.action_at > 0 {
                        Some(action.action_at)
                    } else {
                        action.covered_until.filter(|at| *at > 0)
                    };
                    let row_activity = self.chats.get(&resolved).map(Chat::activity);
                    // A replayed delete older than the activity
                    // the row evidences is the connect replay
                    // of the deletion the chat has since come
                    // back from — a newer message resurrected
                    // it — and replaying it must not delete the
                    // resurrected chat again. A replay saying
                    // no time at all proves nothing either, as
                    // with an alias. A live delete always
                    // lands, here or on the phone, even over a
                    // future-dated latest message: it is about
                    // the chat as it stands now, as a live
                    // archive or pin is.
                    let stale_replay = action.full_sync
                        && match (known_at, row_activity) {
                            (Some(at), Some(activity)) => activity > at,
                            (None, Some(activity)) => activity > 0,
                            _ => false,
                        };
                    if stale_replay {
                        natizap_ui::log_note(&format!(
                            "chat delete for {} ignored as stale, chat has newer activity",
                            resolved.as_str()
                        ));
                        // The row outlived any tombstone standing
                        // beside it; the resurrection clears it.
                        if self.deleted.remove(&resolved).is_some() {
                            self.dirty.deleted_chats.insert(resolved);
                        }
                    } else {
                        // The tombstone covers everything the
                        // row evidenced, not only when the
                        // delete was made: a future-dated latest
                        // message replayed from history after a
                        // local delete is still the deleted
                        // chat's past, not its return.
                        let deleted_at = known_at
                            .unwrap_or_else(now_seconds)
                            .max(row_activity.unwrap_or(0));
                        let removed = self.chats.remove(&resolved).is_some();
                        if removed {
                            self.dirty.chats.insert(resolved.clone());
                            if self.open.as_ref() == Some(&resolved) {
                                self.open = None;
                            }
                        }
                        // The tombstone stands even when no row
                        // was here — deleted on the phone before
                        // this run ever listed it, say — or the
                        // setting replays that follow at connect
                        // would make the stub the delete was
                        // meant to prevent. It only ever moves
                        // forward: an older replay of an earlier
                        // deletion must not lower it and let
                        // activity between the two resurrect
                        // the chat. The same deletion replayed
                        // at every connect changes nothing and
                        // says nothing.
                        let standing = self.deleted.get(&resolved).copied();
                        if standing.is_none_or(|at| deleted_at > at) {
                            self.deleted.insert(resolved.clone(), deleted_at);
                            self.dirty.deleted_chats.insert(resolved.clone());
                            natizap_ui::log_note(&format!(
                                "chat deleted from the list: {}",
                                resolved.as_str()
                            ));
                        } else if removed {
                            natizap_ui::log_note(&format!(
                                "chat deleted from the list: {}",
                                resolved.as_str()
                            ));
                        }
                    }
                }
            }
            ChatChange::History(id, history) => {
                let own_address = self.resolve(&id) == &id;
                let pin_before = self.get(&id).and_then(|chat| chat.pinned_at);
                let history_pin = (history.pinned_known, history.pinned_at);
                // A snapshot no newer than the chat's deletion
                // is the history of a deleted chat, replayed:
                // folding it would resurrect the row with its
                // old preview, pin and archive. One evidencing
                // activity after the deletion is the chat come
                // back and clears the tombstone.
                let activity = history.active_at.max(
                    history
                        .preview
                        .as_ref()
                        .map_or(0, |preview| preview.sent_at),
                );
                if !self.update_activity(&id, activity, |chat| {
                    chat.subject = chat.subject.take().or(history.name);
                    // A snapshot older than the latest message already
                    // known says nothing about what is unread now:
                    // raising the count from it resurrects a badge
                    // the user already read away. A snapshot whose
                    // latest message is newer than everything known
                    // is the phone's own count and stands as sent,
                    // clearing included. Anything in between only
                    // ever raises, as before.
                    let snapshot_at = history.preview.as_ref().map(|preview| preview.sent_at);
                    let known_at = chat.preview.as_ref().map(|preview| preview.sent_at);
                    // The included messages can be a truncated tail
                    // older than the latest known one while the
                    // conversation's own activity time is current: its
                    // unread count is then the phone's current count
                    // and stands as sent, clearing included (fix591).
                    let current_by_activity = known_at
                        .is_some_and(|known| history.active_at >= known && snapshot_at < known_at);
                    // Read here past everything this snapshot
                    // evidences: its count was taken before that
                    // reading (the phone may never have been told,
                    // or its snapshot is the older half of the
                    // sync), so raising from it brings back a
                    // badge the user already saw disappear, with
                    // no new message. A snapshot evidencing a
                    // message after the reading still counts.
                    let evidence_at = if current_by_activity {
                        history.active_at
                    } else {
                        snapshot_at.unwrap_or(history.active_at)
                    };
                    // The phone's count can carry the call
                    // itself: a lone unread whose snapshot
                    // preview is an incoming call (answered on
                    // another device included) is that call,
                    // not a message (fix536). A larger count
                    // holds messages too and stands.
                    let history_unread = match (history.unread, history.preview.as_ref()) {
                        (Some(1), Some(preview)) if preview.is_call() && !preview.from_me => {
                            Some(0)
                        }
                        (unread, _) => unread,
                    };
                    let read_here = known_at.is_some()
                        && chat
                            .read_here_until
                            .is_some_and(|until| until >= evidence_at);
                    if read_here
                        && (current_by_activity || snapshot_at.is_none() || snapshot_at >= known_at)
                        && (history_unread.is_some_and(|unread| unread > 0)
                            || history.marked_unread == Some(true))
                    {
                        natizap_ui::log_note(
                            "history unread ignored: chat was read here after that snapshot",
                        );
                    }
                    match (snapshot_at, known_at) {
                        (Some(_), Some(_)) if current_by_activity => {
                            // A current snapshot counting none
                            // unread is the phone saying the chat
                            // was read there while this app was
                            // away (fix591): its included tail may
                            // stop short of the latest message, but
                            // its activity time evidences that
                            // message, so the zero stands and
                            // clears. Raise-only kept the badge
                            // forever when no live receipt came.
                            if history_unread == Some(0)
                                && history.marked_unread != Some(true)
                            {
                                if chat.unread > 0 {
                                    natizap_ui::log_note(
                                        "phone read cleared unread: history snapshot counts none",
                                    );
                                }
                                chat.unread = 0;
                                if history.marked_unread == Some(false) {
                                    chat.marked_unread = false;
                                }
                                chat.read_up_to(history.active_at);
                            } else if !read_here {
                                if let Some(unread) = history_unread {
                                    chat.unread = chat.unread.max(unread);
                                }
                                if let Some(marked) = history.marked_unread {
                                    chat.marked_unread |= marked;
                                }
                            }
                        }
                        (Some(snapshot), Some(known)) if snapshot < known => {}
                        (Some(snapshot), Some(known)) if snapshot >= known => {
                            // The phone's own count stands as sent,
                            // clearing included: a snapshot whose
                            // latest message is the one already known
                            // is the phone's current count for it, so
                            // reading on the phone (unread 0, marked
                            // false) clears the sign here instead of
                            // the raise-only fold keeping it forever.
                            // But only a count it
                            // actually sent. A stub that carries none is
                            // silence, and silence keeps the counter the
                            // chat already holds.
                            if let Some(unread) = history_unread
                                && (!read_here || unread == 0)
                            {
                                chat.unread = unread;
                                if unread == 0
                                    && let Some(snapshot) = snapshot_at
                                {
                                    chat.read_up_to(snapshot);
                                }
                            }
                            if let Some(marked) = history.marked_unread
                                && (!read_here || !marked)
                            {
                                chat.marked_unread = marked;
                            }
                        }
                        _ => {
                            // A stub carrying no preview message
                            // but current activity and a count of
                            // none is the same phone-read evidence
                            // as above (fix591): clearing included,
                            // or the badge outlives the reading.
                            if known_at.is_some_and(|known| history.active_at >= known)
                                && history_unread == Some(0)
                                && history.marked_unread != Some(true)
                            {
                                if chat.unread > 0 {
                                    natizap_ui::log_note(
                                        "phone read cleared unread: history snapshot counts none",
                                    );
                                }
                                chat.unread = 0;
                                if history.marked_unread == Some(false) {
                                    chat.marked_unread = false;
                                }
                                chat.read_up_to(history.active_at);
                            } else if !read_here {
                                // Only ever raises, and only from a count that
                                // was sent. Written out rather than leaning on
                                // `Option`'s ordering, where `None` sorts below
                                // every `Some`: `max` would work and read as a
                                // bug.
                                if let Some(unread) = history_unread {
                                    chat.unread = chat.unread.max(unread);
                                }
                                if let Some(marked) = history.marked_unread {
                                    chat.marked_unread |= marked;
                                }
                            }
                        }
                    }
                    // A history snapshot must not archive a chat
                    // already known here: after a relink the sync
                    // carries a stub for the address the chat moved
                    // away from (its LID, say) beside the live
                    // conversation, and the stub can say archived
                    // while the chat itself is not. Folding both
                    // into the healed row with a one-way latch took
                    // a listed chat out of the list seconds after
                    // it appeared. A snapshot only settles the
                    // archive of a chat first seen in it; archiving
                    // a known chat arrives as its own live update.
                    let first_seen = chat.preview.is_none() && chat.active_at == 0;
                    if let Some(preview) = history.preview {
                        chat.show(preview);
                    }
                    chat.active_at = chat.active_at.max(history.active_at);
                    // A current snapshot from the chat's own address
                    // settles pinning exactly, unpin included: the old
                    // one-way `or` kept a chat pinned here forever
                    // after the phone unpinned it. An alias stub or an
                    // old snapshot only ever adds a pin.
                    if history.pinned_known
                        && (first_seen
                            || (own_address && (current_by_activity || snapshot_at >= known_at)))
                    {
                        chat.pinned_at = history.pinned_at;
                    } else {
                        chat.pinned_at = chat.pinned_at.or(history.pinned_at);
                    }
                    // As in `absorb`: an expired timed mute, here
                    // or in the snapshot, is no mute, so a replay
                    // of the old mute cannot resurrect it after
                    // it ran out and was cleared.
                    let now = now_seconds();
                    chat.mute = chat
                        .mute
                        .and_then(|mute| mute.live(now))
                        .or_else(|| history.mute.and_then(|mute| mute.live(now)));
                    if first_seen {
                        chat.archived = history.archived;
                    }
                    // Pinned on the phone means in its main list:
                    // a snapshot (or the row it folds into) saying
                    // archived as well is the stale half, and
                    // `listed` would hide the pin in the archive.
                    if chat.pinned_at.is_some() {
                        chat.archived = false;
                    }
                    chat.disappearing = chat.disappearing.or(history.disappearing);
                }) {
                    return;
                }
                // Only a snapshot that pins, or unpins a chat
                // pinned here, is news worth a log line: every
                // other conversation carries `pinned=0` too.
                if history_pin.0 && (history_pin.1.is_some() || pin_before.is_some()) {
                    let pin_after = self.get(&id).and_then(|chat| chat.pinned_at);
                    let applied = pin_after == history_pin.1 && pin_before != pin_after
                        || pin_after.is_some() && history_pin.1.is_some();
                    self.log_pin(
                        history_pin.1.is_some(),
                        "history",
                        applied,
                        if applied {
                            "applied"
                        } else if !own_address {
                            "alias_snapshot_kept_pin"
                        } else {
                            "old_snapshot_kept_pin"
                        },
                    );
                }
            }
            ChatChange::Message(id, preview) => {
                let on_screen = self.open.as_ref() == Some(self.resolve(&id));
                // Read on the phone before it filed here
                // (fix591): the receipt landed first and its
                // ids were kept, so this arrival is not new.
                let read_elsewhere = preview.id.as_ref().is_some_and(|message_id| {
                    self.read_elsewhere_ids
                        .get(self.resolve(&id))
                        .is_some_and(|ids| ids.contains(message_id))
                });
                // No newer than the deletion: an old message
                // delivered or replayed late, not the chat
                // come back. Newer clears the tombstone.
                self.update_activity(&id, preview.sent_at, |chat| {
                    // Only a message at least as new as the
                    // latest known one can read the chat: an
                    // older one delivered late (an own reply
                    // from the phone queued behind newer
                    // arrivals, say) must not wipe the count
                    // of messages that came after it and are
                    // still unread — that left chats with new
                    // messages and no sign on their row.
                    let latest = chat
                        .preview
                        .as_ref()
                        .is_none_or(|current| preview.sent_at >= current.sent_at);
                    // The same message delivered again (an offline
                    // queue replayed at reconnect, say), or one at
                    // or before the time already read to, is not
                    // new: counting it brings the badge back with
                    // no new message behind it.
                    let same_message = preview.id.is_some()
                        && chat
                            .preview
                            .as_ref()
                            .is_some_and(|current| current.id == preview.id);
                    let already_read = chat
                        .read_until
                        .is_some_and(|until| preview.sent_at <= until);
                    if preview.is_call() {
                        // A call stub arrives as a message too
                        // (fix536): answered on another device,
                        // declined, or missed, it previews but
                        // never adds unread, and an outgoing
                        // call does not read messages either.
                        // An existing badge may be a message's
                        // behind this preview, so it stands;
                        // the stale call badge is cleaned at
                        // load and in history counts (fix536).
                        if latest && on_screen {
                            chat.read_here_up_to(preview.sent_at);
                        }
                    } else if latest && read_elsewhere {
                        // The phone read up to this message
                        // while the app was away: nothing
                        // before it stands unread either.
                        if chat.unread > 0 {
                            natizap_ui::log_note(
                                "phone read cleared unread: receipt arrived before the message",
                            );
                        }
                        chat.unread = 0;
                        chat.marked_unread = false;
                        chat.read_up_to(preview.sent_at);
                    } else if latest && (preview.from_me || on_screen) {
                        // Replying from any device, or reading as it arrives,
                        // reads the chat, as on mobile.
                        chat.unread = 0;
                        chat.marked_unread = false;
                        chat.read_here_up_to(preview.sent_at);
                    } else if !preview.from_me
                        && !on_screen
                        && !same_message
                        && !already_read
                        && !read_elsewhere
                    {
                        chat.unread = chat.unread.saturating_add(1);
                    }
                    chat.show(preview);
                });
            }
            ChatChange::MessageDeleted(id, message_id) => {
                // No row is made for it, and only the heading
                // message changes: deleting an older one leaves
                // the preview as it stands.
                let resolved = self.resolve(&id).clone();
                if let Some(chat) = self.chats.get_mut(&resolved)
                    && let Some(preview) = chat.preview.as_mut()
                    && preview.id.as_deref() == Some(message_id.as_str())
                    && !preview.deleted
                {
                    preview.deleted = true;
                    preview.text.clear();
                    preview.kind = ContentKind::Text;
                    preview.delivery = None;
                    self.dirty.chats.insert(resolved);
                }
            }
            ChatChange::Accepted(id, local_id, real_id) => {
                self.update(&id, |chat| {
                    if let Some(preview) = chat.preview.as_mut()
                        && preview.id.as_deref() == Some(local_id.as_str())
                        && preview.delivery == Some(PreviewDelivery::Sending)
                    {
                        preview.id = Some(real_id);
                        preview.delivery = Some(PreviewDelivery::Sent);
                    }
                });
            }
            ChatChange::Call(id, preview) => {
                let on_screen = self.open.as_ref() == Some(self.resolve(&id));
                // As a message: a call no newer than the
                // deletion — the call history re-files every
                // kept call at startup — must not resurrect
                // the deleted chat; a newer one does.
                self.update_activity(&id, preview.sent_at, |chat| {
                    let current = chat.preview.as_ref();
                    let same_call = current
                        .is_some_and(|current| current.id.is_some() && current.id == preview.id);
                    let latest = current.is_none_or(|current| preview.sent_at >= current.sent_at);
                    // A call never counts the chat unread
                    // (fix522): no-answer, declined, and calls
                    // done on the phone preview here only. The
                    // old missed add, taken back only while the
                    // call still headed the row, leaked a badge
                    // whenever a message or another call landed
                    // before the phone's answered word arrived.
                    if !same_call && latest && on_screen {
                        chat.read_here_up_to(preview.sent_at);
                    }
                    chat.show(preview);
                });
            }
            // A subject learned after the deletion — a group
            // made or remade here — is activity and resurrects
            // the chat; one learned no later than it does not.
            ChatChange::Subject(id, subject, at) => {
                self.update_activity(&id, at, |chat| {
                    if !subject.trim().is_empty() {
                        chat.subject = Some(subject);
                    }
                    chat.active_at = chat.active_at.max(at);
                });
            }
            ChatChange::Renamed(id, subject) => {
                // The row has to be here to be renamed: a rename for an
                // address with no row makes no empty stub, as an archive
                // does not. `update` would make one.
                let resolved = self.resolve(&id).clone();
                // A rename is not activity: it must not keep
                // or revive a deleted chat's row.
                if !self.tombstone_blocks(&resolved, None)
                    && !subject.trim().is_empty()
                    && let Some(chat) = self.chats.get_mut(&resolved)
                {
                    chat.subject = Some(subject);
                    self.dirty.chats.insert(resolved);
                }
            }
            ChatChange::ContactName(id, name) => {
                self.person(id).contact_name = Some(name);
            }
            ChatChange::PushName(id, name) => self.person(id).push_name = Some(name),
            ChatChange::Username(id, name) => self.person(id).username = Some(name),
            ChatChange::BusinessName(id, name, verified) => {
                let person = self.person(id);
                person.business_name = Some(name);
                if let Some(verified) = verified {
                    person.verified = verified;
                }
            }
            ChatChange::LookedUp(id) => self.person(id).looked_up = true,
            ChatChange::Pinned(id, pin) => self.apply_pin(&id, pin),
            ChatChange::Muted(id, mute) => {
                // A replayed mute whose time has passed (the
                // app-state full sync brings it back at every
                // connect) is an unmute, not a mute standing
                // again; a live one is kept in seconds.
                let mute = mute.and_then(|mute| mute.live(now_seconds()));
                self.update(&id, |chat| chat.mute = mute);
            }
            ChatChange::Disappearing(id, seconds) => {
                self.update(&id, |chat| chat.disappearing = seconds);
            }
            ChatChange::Archived(id, archived, action) => {
                let resolved = self.resolve(&id).clone();
                if self
                    .chats
                    .get(&resolved)
                    .is_some_and(|chat| chat.archived == archived)
                {
                    // Already in the state asked for: the
                    // connect replay of an archive index the
                    // chat already stands under, a duplicate
                    // index under its other address, or the
                    // menu asking twice. Archiving applies
                    // once and stays; a repeat is a no-op, with
                    // no state rewrite (nothing dirty, so no
                    // cache write) and no log line, however
                    // often the replay brings it back. The
                    // action's time is still noted, so an older
                    // replay asking for the other state is
                    // known stale below.
                    self.note_archive_action(&resolved, action.action_at);
                } else if action.full_sync
                    && action.action_at > 0
                    && self
                        .archive_action_at
                        .get(&resolved)
                        .is_some_and(|&newest| action.action_at < newest)
                {
                    // A replay older than the newest archive
                    // decision applied this run: unarchived by
                    // hand here after the phone archived it,
                    // say, and the connect replay of that
                    // archive must not take the chat out of the
                    // list again. Silent, as the same-state
                    // repeat above: it changes nothing. A
                    // replay with no time said, or one made in
                    // the same second as the newest decision,
                    // still lands below, as with pins: nothing
                    // proves it the older of the two.
                } else if archived
                    && resolved != id
                    && !self.alias_action_current(&resolved, action)
                {
                    // As with a delete: an archive addressed to an
                    // alias whose range ends before the live chat's
                    // latest message is the moved-away stub replayed
                    // at connect, and resolving it archived the live
                    // row out of the list. One covering the latest
                    // message is the phone archiving this chat.
                    // Unarchiving through an alias still restores it.
                    self.log_archive_skip_once(
                        &id,
                        archived,
                        action.action_at,
                        "alias_stale",
                        format!(
                            "chat archive for alias {} ignored as stale, chat lives at {}",
                            id.as_str(),
                            resolved.as_str()
                        ),
                    );
                } else if archived && !self.chats.contains_key(&resolved) {
                    // An archive for an address with no chat
                    // here must not create the empty Unknown
                    // stub rows the connect replay left in the
                    // archive. A chat first seen later settles
                    // its archive from its history snapshot.
                    self.log_archive_skip_once(
                        &id,
                        archived,
                        action.action_at,
                        "unknown",
                        format!(
                            "chat archive for unknown {} ignored, no chat row",
                            id.as_str()
                        ),
                    );
                } else if self.update_landed(&id, |chat| chat.archived = archived) {
                    // An unarchive replayed for a deleted chat
                    // is blocked in `update` and lands nowhere:
                    // no stub row, no archive decision noted
                    // against a chat that is not here.
                    if archived {
                        natizap_ui::log_note(&format!(
                            "chat archived out of the list: {}",
                            resolved.as_str()
                        ));
                    }
                    self.note_archive_action(&resolved, action.action_at);
                }
            }
            ChatChange::Favorites(ids) => self.set_favorites(&ids),
            ChatChange::Locked(id, locked) => self.update(&id, |chat| chat.locked = locked),
            ChatChange::AutoDownload(id, on) => {
                self.update(&id, |chat| chat.auto_download = on);
            }
            ChatChange::Snoozed(id, until) => {
                self.update(&id, |chat| chat.snoozed_until = until);
            }
            ChatChange::Blurred(id, blurred) => {
                self.update(&id, |chat| chat.blurred = blurred);
            }
            ChatChange::Read(id, read, covered_until) => self.update(&id, |chat| {
                // A replayed action covering only messages older
                // than the latest known one says nothing about
                // that message: it arrived after the action, so
                // its unread (or its read state) stands.
                let stale = covered_until.is_some_and(|until| {
                    chat.preview
                        .as_ref()
                        .is_some_and(|preview| preview.sent_at > until)
                });
                if stale {
                    // Quiet (fix409): full-sync replays logged
                    // this per chat at every connect.
                    // Recovery: an older build let this replay
                    // zero the counter, and ignoring it now keeps
                    // that zero forever. The phone's latest
                    // mark-read covers only up to `covered_until`,
                    // so a newer incoming preview the user has
                    // not read here (the read marker) is unread
                    // on the phone: at least that one message.
                    // The list worker recounts the stored
                    // messages and raises this to the exact
                    // count; a current history count does too.
                    // Own latest, marked-unread (already signed)
                    // and already-counted chats are untouched, as
                    // are archived/muted/locked ones' flags: only
                    // the counter comes back.
                    if read
                        && chat.unread == 0
                        && !chat.marked_unread
                        && let Some(preview) = &chat.preview
                        && !preview.from_me
                        && !preview.is_call()
                        && chat.read_until.is_none_or(|until| preview.sent_at > until)
                    {
                        chat.unread = 1;
                        natizap_ui::log_note(
                            "unread recovered: a newer message stands after the last mark-read",
                        );
                    }
                    return;
                }
                if read {
                    chat.unread = 0;
                    let covered = covered_until
                        .or_else(|| chat.preview.as_ref().map(|preview| preview.sent_at));
                    if let Some(at) = covered {
                        // No covered bound is a deliberate reading
                        // here (opened, marked read, mark all):
                        // later history must not undo it. A bound
                        // is the phone's action replayed, whose
                        // own history count may still recover.
                        if covered_until.is_none() {
                            chat.read_here_up_to(at);
                        } else {
                            chat.read_up_to(at);
                        }
                    }
                }
                chat.marked_unread = !read;
            }),
            ChatChange::ReadMessages(id, ids) => {
                // Keep the ids (fix591): at connect this
                // receipt can land before the offline message
                // it covers files, and judging it only against
                // the preview standing now forgot the reading.
                let resolved = self.resolve(&id).clone();
                let kept = self.read_elsewhere_ids.entry(resolved).or_default();
                for message_id in &ids {
                    if !kept.contains(message_id) {
                        kept.push(message_id.clone());
                    }
                }
                if kept.len() > 200 {
                    kept.drain(..kept.len() - 200);
                }
                self.update(&id, |chat| {
                    let latest_read = match chat.preview.as_ref() {
                        // The latest message is our own and carries
                        // no id to match (a history preview can):
                        // nothing after it is unread by arrival, so
                        // a receipt for what came before it reads
                        // the chat. An incoming latest message with
                        // no id proves nothing either way and keeps
                        // its badge rather than risk clearing a
                        // newer unread on a replayed receipt.
                        Some(preview) if preview.id.is_none() => preview.from_me && !ids.is_empty(),
                        // Our own latest message, or a call heading
                        // the row: nothing after the read messages is
                        // unread by arrival, so the phone reading
                        // what came before reads the chat even when
                        // the preview's own id is not among them.
                        Some(preview) if preview.from_me || preview.is_call() => !ids.is_empty(),
                        Some(preview) => preview
                            .id
                            .as_ref()
                            .is_some_and(|latest| ids.iter().any(|id| id == latest)),
                        None => false,
                    };
                    if latest_read {
                        chat.unread = 0;
                        chat.marked_unread = false;
                        if let Some(preview) = &chat.preview {
                            let at = preview.sent_at;
                            chat.read_up_to(at);
                        }
                    }
                })
            }
            ChatChange::RecoverUnread(id, count) => self.update(&id, |chat| {
                if count > chat.unread
                    && chat
                        .preview
                        .as_ref()
                        .is_some_and(|preview| !preview.from_me)
                {
                    chat.unread = count;
                    natizap_ui::log_note(&format!(
                        "unread recovered from stored messages: count={count}"
                    ));
                }
            }),
            ChatChange::Cleared(id, action) => {
                // As with a delete: a stale clear replayed for the
                // moved-away address must not wipe the live row's
                // preview; one covering the latest message is the
                // phone clearing this chat.
                let resolved = self.resolve(&id).clone();
                if resolved == id || self.alias_action_current(&resolved, action) {
                    self.update(&id, |chat| chat.preview = None);
                }
            }
            ChatChange::PreviewDelivery(id, ids, delivery) => {
                // Only a chat already known: a receipt must not
                // create an empty row.
                if self.get(&id).is_some() {
                    self.update(&id, |chat| {
                        if let Some(preview) = &mut chat.preview
                            && preview.from_me
                            && preview
                                .id
                                .as_ref()
                                .is_none_or(|latest| ids.iter().any(|id| id == latest))
                        {
                            preview.delivery = preview.delivery.max(Some(delivery));
                        }
                    });
                }
            }
        }
    }

    /// Notes `action_at` as an archive decision time for
    /// `resolved`, keeping the newest: the guard a full-sync
    /// replay older than it is judged against. A source that
    /// says no time notes nothing.
    fn note_archive_action(&mut self, resolved: &ChatId, action_at: i64) {
        if action_at > 0 {
            let newest = self.archive_action_at.entry(resolved.clone()).or_insert(0);
            *newest = (*newest).max(action_at);
        }
    }

    /// Logs a skipped archive action once a run: the same index
    /// replayed at every reconnect said the same line at every
    /// connect, burying the one archive that did land.
    fn log_archive_skip_once(
        &mut self,
        id: &ChatId,
        archived: bool,
        action_at: i64,
        reason: &'static str,
        line: String,
    ) {
        if self
            .archive_skip_logged
            .insert((id.clone(), archived, action_at, reason))
        {
            natizap_ui::log_note(&line);
        }
    }

    /// Whether an archive/delete/clear addressed to an alias is
    /// about the chat as it stands: it covers the latest known
    /// message and was not made before that message arrived. The
    /// connect replay of a moved-away stub fails both; a phone
    /// action on the live chat, live or replayed after being made
    /// offline, passes both. No preview known is nothing to be
    /// stale against.
    fn alias_action_current(&self, resolved: &ChatId, action: CoveredAction) -> bool {
        let latest = self
            .chats
            .get(resolved)
            .and_then(|chat| chat.preview.as_ref())
            .map_or(0, |preview| preview.sent_at);
        if action.action_at > 0 && action.action_at < latest {
            return false;
        }
        match action.covered_until {
            Some(covered) => covered >= latest,
            // No range said: a live action is about the chat now;
            // a replayed one proves nothing and stays ignored.
            None => !action.full_sync,
        }
    }

    /// Folds a pin/unpin in, guarding the full-sync replay the
    /// way archive/delete already guard theirs: an unpin
    /// addressed to an alias is the stale duplicate index for
    /// the address the chat moved away from, and resolving it
    /// unpinned the live row while the phone kept it pinned.
    /// A replayed action older than the newest one applied for
    /// the chat this run likewise loses, whichever address it
    /// came under. A live action, and any pin, still lands: a
    /// pin for a chat with no row makes its row, and a pinned
    /// chat leaves the archive, as on the phone. An unpin for
    /// a chat with no row makes no empty stub.
    fn apply_pin(&mut self, id: &ChatId, pin: PinChange) {
        let resolved = self.resolve(id).clone();
        let source = if pin.full_sync { "full_sync" } else { "live" };
        if !resolved.is_conversation() {
            self.log_pin(pin.pinned_at.is_some(), source, false, "not_a_conversation");
            return;
        }
        if pin.pinned_at.is_none() && resolved != *id {
            self.log_pin(false, source, false, "alias_unpin");
            return;
        }
        if pin.full_sync
            && pin.action_at > 0
            && self
                .pin_action_at
                .get(&resolved)
                .is_some_and(|&newest| pin.action_at < newest)
        {
            self.log_pin(pin.pinned_at.is_some(), source, false, "stale_replay");
            return;
        }
        if pin.pinned_at.is_none() && !self.chats.contains_key(&resolved) {
            self.log_pin(false, source, false, "unknown_unpin");
            return;
        }
        let was_archived = self.chats.get(&resolved).is_some_and(|chat| chat.archived);
        let is_new = !self.chats.contains_key(&resolved);
        if !self.update_landed(id, |chat| {
            chat.pinned_at = pin.pinned_at;
            if pin.pinned_at.is_some() {
                chat.archived = false;
            }
        }) {
            // The pin index of a deleted chat, replayed at
            // connect: blocked in `update`, no stub row, and
            // no pin/archive decision noted against it.
            self.log_pin(pin.pinned_at.is_some(), source, false, "deleted");
            return;
        }
        if pin.pinned_at.is_some() {
            // Pinning takes the chat out of the archive, as on
            // the phone: that is the newest archive decision
            // too, so an older archive replayed after it does
            // not archive the pinned chat back out of the list.
            self.note_archive_action(&resolved, pin.action_at);
        }
        if pin.action_at > 0 {
            let newest = self.pin_action_at.entry(resolved).or_insert(0);
            *newest = (*newest).max(pin.action_at);
        }
        let reason = if is_new {
            "applied_new_row"
        } else if was_archived && pin.pinned_at.is_some() {
            "applied_unarchived"
        } else {
            "applied"
        };
        self.log_pin(pin.pinned_at.is_some(), source, true, reason);
    }

    /// One diagnostic line per pin change, counts only: how
    /// many were received/applied/skipped this run, why this
    /// one landed or not, and where the pinned chats stand
    /// (total, and how many the main list cannot show because
    /// they are archived, locked or snoozed here).
    fn log_pin(&mut self, pinned: bool, source: &str, applied: bool, reason: &str) {
        self.pin_counts.0 = self.pin_counts.0.saturating_add(1);
        if applied {
            self.pin_counts.1 = self.pin_counts.1.saturating_add(1);
        } else {
            self.pin_counts.2 = self.pin_counts.2.saturating_add(1);
        }
        let (received, applied_count, skipped) = self.pin_counts;
        let pinned_chats: Vec<&Chat> = self
            .chats
            .values()
            .filter(|chat| chat.pinned_at.is_some())
            .collect();
        let total = pinned_chats.len();
        let archived = pinned_chats.iter().filter(|chat| chat.archived).count();
        let locked = pinned_chats.iter().filter(|chat| chat.locked).count();
        let snoozed = pinned_chats
            .iter()
            .filter(|chat| chat.snoozed_until.is_some())
            .count();
        natizap_ui::log_note(&format!(
            "pin sync {}: pinned={pinned} source={source} reason={reason} \
             received={received} applied={applied_count} skipped={skipped} \
             pinned_total={total} pinned_archived={archived} \
             pinned_locked={locked} pinned_snoozed={snoozed}",
            if applied { "applied" } else { "skipped" }
        ));
    }

    /// Clears every timed mute that has run out by Unix time
    /// `now`, returning the chats it unmuted. Filtering the row
    /// alone left the expired mute standing in the book and the
    /// cache: the icon and the notifier only cleared when some
    /// other change rebuilt the list, a restart or a history
    /// replay could bring the mute back, and the phone was
    /// never told. Forever mutes are untouched. A stamp held
    /// in milliseconds is first read back to seconds, and only
    /// cleared if that time has passed too.
    pub(crate) fn expire_mutes(&mut self, now: i64) -> Vec<ChatId> {
        let mut unmuted = Vec::new();
        for chat in self.chats.values_mut() {
            let Some(mute) = chat.mute else { continue };
            match mute.live(now) {
                Some(live) => {
                    if live != mute {
                        chat.mute = Some(live);
                        self.dirty.chats.insert(chat.id.clone());
                    }
                }
                None => {
                    chat.mute = None;
                    self.dirty.chats.insert(chat.id.clone());
                    unmuted.push(chat.id.clone());
                }
            }
        }
        unmuted
    }

    /// The chat list as shown at Unix time `now`: pinned chats first,
    /// most recently pinned on top, then the rest by latest activity.
    /// Archived, locked and snoozed chats are left out.
    #[must_use]
    pub(crate) fn listed(&self, now: i64) -> Vec<&Chat> {
        self.ordered(|chat| !chat.archived && !chat.locked && !chat.is_snoozed(now))
    }

    /// The archived chats, in the list's order; locked ones are left
    /// out, snoozed ones stay: the archive outranks a snooze.
    #[must_use]
    pub(crate) fn archived(&self) -> Vec<&Chat> {
        self.ordered(|chat| chat.archived && !chat.locked)
    }

    /// The chats snoozed at Unix time `now`, in the list's order;
    /// locked ones are left out (the lock outranks a snooze) and
    /// archived ones stay in the archive.
    #[must_use]
    pub(crate) fn snoozed(&self, now: i64) -> Vec<&Chat> {
        self.ordered(|chat| !chat.archived && !chat.locked && chat.is_snoozed(now))
    }

    /// The chats snoozed at Unix time `now` that are locked as well. The
    /// Snoozed folder lists them with the rest; `snoozed` leaves them
    /// out because the rail counts the locked rows on their own, and a
    /// chat counted in both would sign twice.
    #[must_use]
    pub(crate) fn locked_snoozed(&self, now: i64) -> Vec<&Chat> {
        self.ordered(|chat| !chat.archived && chat.locked && chat.is_snoozed(now))
    }

    /// The locked chats, archived or not, in the list's order.
    #[must_use]
    pub(crate) fn locked(&self) -> Vec<&Chat> {
        self.ordered(|chat| chat.locked)
    }

    fn ordered(&self, shown: impl Fn(&Chat) -> bool) -> Vec<&Chat> {
        let mut chats: Vec<&Chat> = self.chats.values().filter(|chat| shown(chat)).collect();
        chats.sort_by(|a, b| {
            // Pinned chats keep their places whatever arrives: chats pinned
            // in the same second, as a restored phone pins them, stay in
            // one order instead of trading places with each message.
            let activity = if a.pinned_at.is_some() {
                std::cmp::Ordering::Equal
            } else {
                b.active_at.cmp(&a.active_at)
            };
            b.pinned_at
                .cmp(&a.pinned_at)
                .then(activity)
                .then_with(|| a.id.cmp(&b.id))
        });
        chats
    }

    /// Every address of each chat that has more than one, keyed by the
    /// address the chat is listed under.
    pub(crate) fn addresses(&self) -> HashMap<&ChatId, Vec<&ChatId>> {
        let mut addresses: HashMap<&ChatId, Vec<&ChatId>> = HashMap::new();
        for (alias, chat) in &self.aliases {
            // Key by where the chain ends, not the next hop: a
            // two-hop alias (older merge, then a later one)
            // keyed under the middle address, which is no
            // listed chat, so readings of the survivor never
            // asked for messages filed under the first address.
            let mut end = chat;
            for _ in 0..ALIAS_HOPS {
                match self.aliases.get(end) {
                    Some(next) if next != end => end = next,
                    _ => break,
                }
            }
            // A healed row's survivor entry names itself; listing
            // it as its own alias made every reading ask for that
            // address twice and UNION ALL filed each message
            // twice — sent bubbles duplicated in healed (LID/bot)
            // chats, and the duplicates crowded older and
            // received messages out of the shown window.
            if alias != end {
                addresses.entry(end).or_default().push(alias);
            }
        }
        addresses
    }

    /// The name to show for `chat`, given its other addresses: the address
    /// book wins, as on the phone, then the chat's own name, a business's
    /// verified name, the person's self-chosen name, and the phone number.
    #[must_use]
    pub(crate) fn title(&self, chat: &Chat, aliases: &[&ChatId]) -> String {
        let addresses = || std::iter::once(&chat.id).chain(aliases.iter().copied());
        let people = || addresses().filter_map(|address| self.people.get(address));
        people()
            .find_map(|person| named(&person.contact_name))
            .or_else(|| named(&chat.subject))
            .or_else(|| people().find_map(|person| named(&person.business_name)))
            .or_else(|| {
                people()
                    .find_map(|person| named(&person.push_name))
                    .map(|name| format!("~ {name}"))
            })
            .or_else(|| {
                people()
                    .find_map(|person| named(&person.username))
                    .map(|name| format!("@{name}"))
            })
            .or_else(|| addresses().find_map(ChatId::phone_number))
            // A group is not a contact: until its subject is known
            // it is a group, not an "Unknown contact".
            .unwrap_or_else(|| {
                if chat.id.is_group() {
                    "Group".to_owned()
                } else {
                    "Unknown contact".to_owned()
                }
            })
    }

    /// The phone number the person at `id` is known by, through
    /// any of their addresses: a group sender filed under a LID
    /// whose pairing is known reads as their number, never the
    /// LID's digits.
    #[must_use]
    pub(crate) fn phone_of(&self, id: &ChatId) -> Option<String> {
        let end = final_chat(&self.aliases, id);
        std::iter::once(id)
            .chain(std::iter::once(&end))
            .chain(
                self.aliases
                    .iter()
                    .filter(|(_, target)| final_chat(&self.aliases, target) == end)
                    .map(|(alias, _)| alias),
            )
            .find_map(ChatId::phone_number)
    }

    /// Whether `chat` is known to be a business.
    #[must_use]
    pub(crate) fn business(&self, chat: &Chat, aliases: &[&ChatId]) -> bool {
        std::iter::once(&chat.id)
            .chain(aliases.iter().copied())
            .filter_map(|address| self.people.get(address))
            .any(|person| person.business_name.is_some())
    }

    /// Whether WhatsApp was already asked whether `chat` is a business.
    #[must_use]
    pub(crate) fn looked_up(&self, chat: &Chat, aliases: &[&ChatId]) -> bool {
        std::iter::once(&chat.id)
            .chain(aliases.iter().copied())
            .filter_map(|address| self.people.get(address))
            .any(|person| person.looked_up)
    }

    /// Whether `chat` is a business WhatsApp vouches for.
    #[must_use]
    pub(crate) fn verified(&self, chat: &Chat, aliases: &[&ChatId]) -> bool {
        std::iter::once(&chat.id)
            .chain(aliases.iter().copied())
            .filter_map(|address| self.people.get(address))
            .any(|person| person.verified)
    }

    /// Everyone's names, by each address they are known under.
    #[must_use]
    pub(crate) fn names(&self) -> HashMap<ChatId, PersonName> {
        let mut names: HashMap<ChatId, PersonName> = self
            .people
            .iter()
            .filter_map(|(id, person)| {
                let name = PersonName {
                    saved: named(&person.contact_name),
                    chosen: named(&person.push_name),
                    business: named(&person.business_name),
                    username: named(&person.username),
                };
                (name.saved.is_some()
                    || name.chosen.is_some()
                    || name.business.is_some()
                    || name.username.is_some())
                    .then(|| (id.clone(), name))
            })
            .collect();
        // A person saved under their phone number is the same person
        // under their LID, which is how status updates and groups name
        // them. Merge field by field across every address until
        // nothing moves: one pass in map order left an address
        // unknown when its alias was visited before the address the
        // name was saved under, and a saved name under one address
        // never met a chosen name under another.
        loop {
            let mut moved = false;
            for (alias, chat) in &self.aliases {
                let merged = PersonName {
                    saved: names
                        .get(alias)
                        .and_then(|name| name.saved.clone())
                        .or_else(|| names.get(chat).and_then(|name| name.saved.clone())),
                    chosen: names
                        .get(alias)
                        .and_then(|name| name.chosen.clone())
                        .or_else(|| names.get(chat).and_then(|name| name.chosen.clone())),
                    business: names
                        .get(alias)
                        .and_then(|name| name.business.clone())
                        .or_else(|| names.get(chat).and_then(|name| name.business.clone())),
                    username: names
                        .get(alias)
                        .and_then(|name| name.username.clone())
                        .or_else(|| names.get(chat).and_then(|name| name.username.clone())),
                };
                if merged.saved.is_none()
                    && merged.chosen.is_none()
                    && merged.business.is_none()
                    && merged.username.is_none()
                {
                    continue;
                }
                for address in [alias, chat] {
                    if names.get(address) != Some(&merged) {
                        names.insert(address.clone(), merged.clone());
                        moved = true;
                    }
                }
            }
            if !moved {
                break;
            }
        }
        names
    }

    /// A person's names, for persistence.
    pub(crate) fn person_named(&self, id: &ChatId) -> Option<&Person> {
        self.people.get(id)
    }

    /// Marks `id` as the chat on screen, or none.
    pub(crate) fn set_open(&mut self, id: Option<&ChatId>) {
        self.open = id.map(|id| self.resolve(id).clone());
    }

    /// Returns and forgets what changed since the previous call.
    pub(crate) fn take_dirty(&mut self) -> Dirty {
        std::mem::take(&mut self.dirty)
    }

    fn person(&mut self, id: ChatId) -> &mut Person {
        self.dirty.people.insert(id.clone());
        self.people.entry(id).or_default()
    }

    fn resolve<'a>(&'a self, id: &'a ChatId) -> &'a ChatId {
        // An address can name another that itself moved: an older merge
        // ran the other way, or two phone numbers were folded into one
        // chat in two steps. Follow it to the end, as the startup repair
        // does, so an event never files a chat under an address that is
        // no longer a chat. One hop is the normal case and lands on the
        // same answer it always did.
        let mut at = id;
        for _ in 0..ALIAS_HOPS {
            match self.aliases.get(at) {
                Some(next) if next != at => at = next,
                _ => break,
            }
        }
        at
    }

    /// The favorites whole, in the phone's order, addresses as
    /// sent: what a change here must start from, so nothing
    /// the phone keeps is dropped on the way back.
    pub(crate) fn favorites(&self) -> &[ChatId] {
        &self.favorites
    }

    /// Makes `ids` the favorites, and only them.
    fn set_favorites(&mut self, ids: &[ChatId]) {
        // Kept whole and as sent, a repeat only once: this is
        // the list a later change here sends back.
        let mut kept: Vec<ChatId> = Vec::with_capacity(ids.len());
        for id in ids {
            if !kept.contains(id) {
                kept.push(id.clone());
            }
        }
        self.favorites = kept;
        let wanted: HashSet<ChatId> = ids.iter().map(|id| self.resolve(id).clone()).collect();
        for chat in self.chats.values_mut() {
            let favorite = wanted.contains(&chat.id);
            if chat.favorite != favorite {
                chat.favorite = favorite;
                self.dirty.chats.insert(chat.id.clone());
            }
        }
    }

    /// When the chat at `id` was deleted, if its tombstone
    /// stands: what persistence writes for a dirty tombstone.
    pub(crate) fn deleted_at(&self, id: &ChatId) -> Option<i64> {
        self.deleted.get(id).copied()
    }

    /// Whether a tombstone blocks a change to the chat at
    /// `resolved`, reconciling the tombstone with the row as
    /// it stands. `activity` is the time the change itself
    /// evidences — a message, a call, a history snapshot, a
    /// subject — or `None` for a setting, which evidences
    /// nothing: a mute, pin, lock, read, unarchive or kin
    /// replayed at connect must not recreate a deleted chat,
    /// however new the replay claims to be, because on the
    /// phone there is no chat left to set anything on until
    /// activity makes one again. Activity newer than the
    /// deletion, the change's own or the row's, is that chat
    /// come back and clears the tombstone. A row evidencing
    /// nothing newer beside its tombstone is the stub a
    /// replay made before this guard, and goes.
    fn tombstone_blocks(&mut self, resolved: &ChatId, activity: Option<i64>) -> bool {
        let Some(deleted_at) = self.deleted.get(resolved).copied() else {
            return false;
        };
        let row_activity = self.chats.get(resolved).map(Chat::activity);
        if activity.is_some_and(|at| at > deleted_at)
            || row_activity.is_some_and(|at| at > deleted_at)
        {
            self.deleted.remove(resolved);
            self.dirty.deleted_chats.insert(resolved.clone());
            return false;
        }
        if self.chats.remove(resolved).is_some() {
            self.dirty.chats.insert(resolved.clone());
            if self.open.as_ref() == Some(resolved) {
                self.open = None;
            }
        }
        true
    }

    /// Moves every tombstone onto the address its chat now
    /// resolves to — a delete filed under the LID, the row
    /// healed onto the number, or the other way round — and
    /// reconciles each with the row standing there, as
    /// `tombstone_blocks` does for one change. Whole-map: for
    /// restore and the startup heal, once a start. A merge
    /// during the run sweeps only the addresses it touched
    /// (`sweep_deleted_for`), so a message arriving under a
    /// known pairing never walks every deleted chat.
    fn sweep_deleted(&mut self) {
        let ids: Vec<ChatId> = self.deleted.keys().cloned().collect();
        self.sweep_deleted_for(&ids);
    }

    /// `sweep_deleted` for the tombstones filed under `ids`,
    /// and any row standing where they resolve to. A
    /// tombstone for a status, channel or call pseudo-address
    /// is dropped outright: it was never a chat.
    fn sweep_deleted_for(&mut self, ids: &[ChatId]) {
        let mut resolved_ids: Vec<ChatId> = Vec::new();
        for id in ids {
            let Some(deleted_at) = self.deleted.remove(id) else {
                continue;
            };
            let resolved = final_chat(&self.aliases, id);
            if !resolved.is_conversation() {
                self.dirty.deleted_chats.insert(id.clone());
                continue;
            }
            if resolved != *id {
                self.dirty.deleted_chats.insert(id.clone());
                self.dirty.deleted_chats.insert(resolved.clone());
            }
            let standing = self.deleted.entry(resolved.clone()).or_insert(deleted_at);
            if deleted_at > *standing {
                *standing = deleted_at;
                self.dirty.deleted_chats.insert(resolved.clone());
            }
            if !resolved_ids.contains(&resolved) {
                resolved_ids.push(resolved);
            }
        }
        for resolved in resolved_ids {
            // Reconcile with the row there, if any: newer
            // activity clears the tombstone, older drops
            // the row. No row is the ordinary deleted chat.
            self.tombstone_blocks(&resolved, None);
        }
    }

    /// Applies a setting `f` to the chat, creating it on
    /// first sight. A setting
    /// for a deleted chat never lands and makes no row: the
    /// connect-time replay of its mute, pin, lock, read,
    /// unarchive, disappearing, snooze, download, blur,
    /// clear or accepted indexes is what used to resurrect
    /// it as an empty stub at every start (fix444). Changes
    /// for chats that do not belong in the list are dropped.
    fn update(&mut self, id: &ChatId, f: impl FnOnce(&mut Chat)) {
        self.update_gated(id, None, f);
    }

    /// `update`, answering whether the setting landed: for
    /// the pin and archive paths, which log and note their
    /// decision only when it did.
    fn update_landed(&mut self, id: &ChatId, f: impl FnOnce(&mut Chat)) -> bool {
        self.update_gated(id, None, f)
    }

    /// Applies activity at Unix time `activity` — a message,
    /// a call, a history snapshot, a subject — creating the
    /// chat on first sight, and answers whether it landed.
    /// Activity no newer than the chat's deletion is the
    /// deleted chat's own past arriving late and lands
    /// nowhere; newer activity is the chat come back, clears
    /// its tombstone, and lands as it always did.
    fn update_activity(&mut self, id: &ChatId, activity: i64, f: impl FnOnce(&mut Chat)) -> bool {
        self.update_gated(id, Some(activity), f)
    }

    fn update_gated(
        &mut self,
        id: &ChatId,
        activity: Option<i64>,
        f: impl FnOnce(&mut Chat),
    ) -> bool {
        let id = self.resolve(id).clone();
        if !id.is_conversation() || self.tombstone_blocks(&id, activity) {
            return false;
        }
        f(self
            .chats
            .entry(id.clone())
            .or_insert_with(|| Chat::new(id.clone())));
        self.dirty.chats.insert(id);
        true
    }

    /// Records that `a` and `b` are the same chat, keeping whichever already
    /// exists and merging the two when both do.
    fn link(&mut self, a: &ChatId, b: &ChatId) {
        // Never a broadcast or a channel: linking a person to
        // `status@broadcast` makes their address resolve there,
        // where no chat can be created for it.
        if !a.is_conversation() || !b.is_conversation() {
            return;
        }
        let a = self.resolve(a).clone();
        let b = self.resolve(b).clone();
        if a == b {
            // Already one chat; a tombstone filed under it
            // still reconciles with the row standing there.
            self.sweep_deleted_for(std::slice::from_ref(&a));
            return;
        }
        // The row that survives is the one a phone number can name: the
        // list titles it, search matches it by its digits, and the
        // messages and the saved name are filed under it. A LID that
        // survived instead left a row titled "Unknown contact" that
        // neither the name nor the number found, while message search
        // still named it from the people map.
        // A bot is the exception: its phone number is only an
        // alias, and a message sent to that number is not
        // received by the bot (Meta AI under its saved number
        // neither received nor answered, and its echo under
        // `@bot` stood beside the sent bubble as a duplicate).
        // The `@bot` address survives, the number follows it.
        let (keep, alias) = match (a.is_bot(), b.is_bot()) {
            (true, false) => (a, b),
            (false, true) => (b, a),
            _ => match (a.phone_number().is_some(), b.phone_number().is_some()) {
                (true, false) => (a, b),
                (false, true) => (b, a),
                _ if self.chats.contains_key(&b) && !self.chats.contains_key(&a) => (b, a),
                _ => (a, b),
            },
        };
        if let Some(merged) = self.chats.remove(&alias) {
            self.chats
                .entry(keep.clone())
                .or_insert_with(|| Chat::new(keep.clone()))
                .absorb(merged);
            self.dirty.chats.insert(alias.clone());
            self.dirty.chats.insert(keep.clone());
        }
        // Phone-read ids kept under the alias follow the chat
        // (fix591), or the message they cover files unread
        // under the surviving address.
        if let Some(ids) = self.read_elsewhere_ids.remove(&alias) {
            let kept = self.read_elsewhere_ids.entry(keep.clone()).or_default();
            for message_id in ids {
                if !kept.contains(&message_id) {
                    kept.push(message_id);
                }
            }
        }
        // Every address that led to the alias leads to the kept
        // chat now, and each such pair is what persistence has
        // to write: naming the alias instead left the other
        // addresses pointing at it on disk, a chain the next
        // start had to follow to find the chat at all. The
        // whole chain, not only direct pointers: a two-hop
        // address repointed only at its middle hop stayed a
        // chain readings keyed by the middle address missed.
        let leading: Vec<ChatId> = self
            .aliases
            .iter()
            .filter(|(address, target)| {
                **address != alias && final_chat(&self.aliases, target) == alias
            })
            .map(|(address, _)| address.clone())
            .collect();
        let mut sweep: Vec<ChatId> = leading.clone();
        sweep.push(alias.clone());
        sweep.push(keep.clone());
        for address in leading {
            if address == keep {
                if self.aliases.remove(&address).is_some()
                    && !self.dirty.removed_aliases.contains(&address)
                {
                    self.dirty.removed_aliases.push(address);
                }
                continue;
            }
            self.aliases.insert(address.clone(), keep.clone());
            self.dirty.aliases.push((address, keep.clone()));
        }
        self.aliases.insert(alias.clone(), keep.clone());
        self.dirty.aliases.push((alias.clone(), keep.clone()));
        // The newest archive decision follows the merge too:
        // noted under the alias, a stale archive replayed for
        // the kept address would not be known stale.
        if let Some(at) = self.archive_action_at.remove(&alias) {
            self.note_archive_action(&keep, at);
        }
        // A tombstone filed under either address, or one
        // that led to the alias, now names the kept chat:
        // left under the alias, a setting replay addressed
        // to the kept address would miss it and make the
        // stub again, and a row merged in from the alias
        // evidencing nothing after the deletion would stand
        // as the deleted chat come back. Newer activity in
        // the merged row clears the tombstone instead.
        self.sweep_deleted_for(&sweep);
        // The chat on screen follows the merge: left naming
        // the alias, it matched nothing that arrives under
        // the kept address, and the open chat counted its
        // arrivals unread (or, once left, kept a stale name
        // the next open had to undo). A merge the tombstone
        // sweep just dropped leaves nothing open.
        if self.open.as_ref() == Some(&alias) {
            self.open = self.chats.contains_key(&keep).then_some(keep);
        }
    }
}

/// How many addresses a chain is followed through before it is taken as
/// it stands. A chain is a merge that ran before a later one re-pointed
/// it; a cycle is broken by the same count rather than followed forever.
const ALIAS_HOPS: usize = 4;

/// Where `from` leads once the alias map is followed, at most
/// [`ALIAS_HOPS`] times: an older merge that ran the other way can leave
/// a chain, and a cycle stops at the bound instead of hanging.
fn final_chat(aliases: &HashMap<ChatId, ChatId>, from: &ChatId) -> ChatId {
    let mut at = from.clone();
    for _ in 0..ALIAS_HOPS {
        match aliases.get(&at).filter(|next| **next != at) {
            Some(next) => at = next.clone(),
            None => break,
        }
    }
    at
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(jid: &str) -> ChatId {
        ChatId::new(jid)
    }

    fn message(text: &str, sent_at: i64, from_me: bool) -> Preview {
        Preview {
            kind: ContentKind::Text,
            text: text.into(),
            sent_at,
            from_me,
            author: None,
            author_id: None,
            id: None,
            delivery: from_me.then_some(PreviewDelivery::Sent),
            deleted: false,
        }
    }

    fn order(book: &ChatBook) -> Vec<&str> {
        book.listed(0).iter().map(|chat| chat.id.as_str()).collect()
    }

    /// A book with `chats` filed under their own ids and `aliases`
    /// pointing where they point, as an older merge left it.
    fn book_with(chats: &[&str], aliases: &[(&str, &str)]) -> ChatBook {
        let mut book = ChatBook::default();
        for chat in chats {
            book.chats.insert(id(chat), Chat::new(id(chat)));
        }
        for (alias, chat) in aliases {
            book.aliases.insert(id(alias), id(chat));
        }
        book
    }

    #[test]
    fn a_deleted_heading_message_previews_as_deleted() {
        let mut book = ChatBook::default();
        let chat = id("1@s.whatsapp.net");
        let mut own = message("Tax Amount 22438", 10, true);
        own.id = Some("M1".into());
        book.apply(ChatChange::Message(chat.clone(), own));
        // Deleting an older message leaves the preview alone.
        book.apply(ChatChange::MessageDeleted(chat.clone(), "OLD".into()));
        assert_eq!(
            book.get(&chat)
                .and_then(|chat| chat.preview.as_ref())
                .map(|p| (p.deleted, p.text.as_str())),
            Some((false, "Tax Amount 22438"))
        );
        // Deleting the heading one clears its text (fix535).
        book.apply(ChatChange::MessageDeleted(chat.clone(), "M1".into()));
        assert_eq!(
            book.get(&chat)
                .and_then(|chat| chat.preview.as_ref())
                .map(|p| (p.deleted, p.text.as_str(), p.delivery)),
            Some((true, "", None))
        );
    }

    #[test]
    fn preview_ticks_only_move_forward() {
        let mut book = ChatBook::default();
        let chat = id("1@s.whatsapp.net");
        let mut own = message("hi", 10, true);
        own.id = Some("M1".into());
        book.apply(ChatChange::Message(chat.clone(), own));
        book.apply(ChatChange::PreviewDelivery(
            chat.clone(),
            vec!["M1".into()],
            PreviewDelivery::Read,
        ));
        book.apply(ChatChange::PreviewDelivery(
            chat.clone(),
            vec!["M1".into()],
            PreviewDelivery::Delivered,
        ));
        assert_eq!(
            book.get(&chat)
                .and_then(|chat| chat.preview.as_ref())
                .and_then(|p| p.delivery),
            Some(PreviewDelivery::Read)
        );
        // An incoming latest message carries no ticks.
        book.apply(ChatChange::Message(chat.clone(), message("yo", 11, false)));
        assert_eq!(
            book.get(&chat)
                .and_then(|chat| chat.preview.as_ref())
                .and_then(|p| p.delivery),
            None
        );
    }

    #[test]
    fn two_phone_numbers_for_one_lid_end_on_one_chat() {
        let mut book = book_with(
            &["111@lid"],
            &[
                ("a@s.whatsapp.net", "111@lid"),
                ("b@s.whatsapp.net", "111@lid"),
            ],
        );
        let moved = book.heal_lid_rows();
        assert_eq!(moved.len(), 1);
        assert_eq!(moved[0], (id("111@lid"), id("a@s.whatsapp.net")));
        assert!(book.chats.contains_key(&id("a@s.whatsapp.net")));
        assert!(!book.chats.contains_key(&id("111@lid")));
        // The second number follows the survivor, and nothing is left
        // pointing at the LID that was moved away.
        assert_eq!(
            book.resolve(&id("b@s.whatsapp.net")),
            &id("a@s.whatsapp.net")
        );
        assert_eq!(book.resolve(&id("111@lid")), &id("a@s.whatsapp.net"));
        assert!(book.aliases.values().all(|target| *target != id("111@lid")));
    }
    #[test]
    fn a_two_hop_chain_files_the_chat_where_it_ends() {
        let mut book = book_with(
            &[],
            &[
                ("a@s.whatsapp.net", "b@s.whatsapp.net"),
                ("b@s.whatsapp.net", "c@s.whatsapp.net"),
            ],
        );
        book.apply(ChatChange::Read(id("a@s.whatsapp.net"), true, None));
        assert!(book.chats.contains_key(&id("c@s.whatsapp.net")));
        assert!(!book.chats.contains_key(&id("b@s.whatsapp.net")));
        assert!(!book.chats.contains_key(&id("a@s.whatsapp.net")));
    }

    #[test]
    fn a_cycle_of_aliases_stops_at_the_bound() {
        let mut book = book_with(
            &[],
            &[
                ("a@s.whatsapp.net", "b@s.whatsapp.net"),
                ("b@s.whatsapp.net", "a@s.whatsapp.net"),
            ],
        );
        // Follows at most ALIAS_HOPS addresses and answers one of them
        // rather than looping for ever.
        let resolved = book.resolve(&id("a@s.whatsapp.net")).clone();
        assert!(resolved == id("a@s.whatsapp.net") || resolved == id("b@s.whatsapp.net"));
    }

    #[test]
    fn a_bot_chat_survives_under_its_bot_address_not_its_number() {
        // Meta AI: the saved number is only an alias. Merged
        // under it, sent messages were not received by the bot
        // and its echo under `@bot` duplicated the sent bubble;
        // the no-number `@bot` chat sent and received fine.
        let mut book = ChatBook::default();
        book.apply(ChatChange::Message(
            id("13135550002@s.whatsapp.net"),
            message("old", 10, true),
        ));
        book.apply(ChatChange::SameChat(
            id("123@bot"),
            id("13135550002@s.whatsapp.net"),
        ));
        assert!(book.chats.contains_key(&id("123@bot")));
        assert!(!book.chats.contains_key(&id("13135550002@s.whatsapp.net")));
        assert_eq!(
            book.resolve(&id("13135550002@s.whatsapp.net")),
            &id("123@bot")
        );
        // And a row an earlier run already merged under the
        // number heals back onto `@bot` at start.
        let mut book = book_with(
            &["13135550002@s.whatsapp.net"],
            &[("123@bot", "13135550002@s.whatsapp.net")],
        );
        let moved = book.heal_lid_rows();
        assert_eq!(moved, [(id("13135550002@s.whatsapp.net"), id("123@bot"))]);
        assert!(book.chats.contains_key(&id("123@bot")));
        assert_eq!(
            book.resolve(&id("13135550002@s.whatsapp.net")),
            &id("123@bot")
        );
        assert!(book.heal_lid_rows().is_empty());
        // The number stays an alias (old messages filed under it
        // still read); the bot address has no alias row at all,
        // so backup/restore/relink cannot carry a self-alias.
        assert!(!book.aliases.contains_key(&id("123@bot")));
        assert!(book.take_dirty().removed_aliases.contains(&id("123@bot")));
        let addresses = book.addresses();
        let aliases = addresses.get(&id("123@bot")).expect("bot aliases");
        assert!(aliases.contains(&&id("13135550002@s.whatsapp.net")));
        assert!(!aliases.contains(&&id("123@bot")));
    }

    #[test]
    fn restore_drops_a_self_alias_from_an_old_backup() {
        let book = ChatBook::restore(
            [Chat::new(id("123@bot"))],
            [
                (id("123@bot"), id("123@bot")),
                (id("13135550002@s.whatsapp.net"), id("123@bot")),
            ],
            [],
            [],
        );
        assert!(!book.aliases.contains_key(&id("123@bot")));
        assert_eq!(
            book.resolve(&id("13135550002@s.whatsapp.net")),
            &id("123@bot")
        );
        let addresses = book.addresses();
        assert_eq!(
            addresses.get(&id("123@bot")).map(Vec::len),
            Some(1),
            "only the number is an alias"
        );
    }

    #[test]
    fn a_two_hop_alias_reads_under_the_survivor_and_link_flattens_it() {
        // An older merge left 444@lid -> 333@lid -> 222@lid, and
        // the survivor is the phone number: both hops are the
        // survivor's addresses, or messages filed under 444@lid
        // never read.
        let mut book = book_with(
            &["111@s.whatsapp.net", "222@lid"],
            &[("444@lid", "333@lid"), ("333@lid", "222@lid")],
        );
        // Before the link, the chain ends at 222@lid and both
        // hops key under it, not under the middle address.
        let addresses = book.addresses();
        let aliases = addresses.get(&id("222@lid")).expect("chain aliases");
        assert!(aliases.contains(&&id("444@lid")));
        assert!(aliases.contains(&&id("333@lid")));
        assert!(!addresses.contains_key(&id("333@lid")));
        // Linking flattens the whole chain onto the survivor,
        // persisted pair by pair, not only the direct hop.
        book.link(&id("222@lid"), &id("111@s.whatsapp.net"));
        assert_eq!(
            book.aliases.get(&id("444@lid")),
            Some(&id("111@s.whatsapp.net"))
        );
        assert_eq!(
            book.aliases.get(&id("333@lid")),
            Some(&id("111@s.whatsapp.net"))
        );
        assert_eq!(
            book.aliases.get(&id("222@lid")),
            Some(&id("111@s.whatsapp.net"))
        );
        let addresses = book.addresses();
        let aliases = addresses
            .get(&id("111@s.whatsapp.net"))
            .expect("survivor aliases");
        assert_eq!(aliases.len(), 3);
    }

    #[test]
    fn a_chat_already_on_its_phone_number_is_left_alone() {
        let mut book = book_with(&["a@s.whatsapp.net"], &[("111@lid", "a@s.whatsapp.net")]);
        assert!(book.heal_lid_rows().is_empty());
        assert!(book.chats.contains_key(&id("a@s.whatsapp.net")));
        assert_eq!(book.resolve(&id("111@lid")), &id("a@s.whatsapp.net"));
    }

    #[test]
    fn lists_pinned_chats_first_then_by_latest_activity() {
        let mut book = ChatBook::default();
        book.apply(ChatChange::Message(
            id("a@s.whatsapp.net"),
            message("old", 10, false),
        ));
        book.apply(ChatChange::Message(
            id("b@s.whatsapp.net"),
            message("new", 20, false),
        ));
        book.apply(ChatChange::Message(
            id("c@s.whatsapp.net"),
            message("older", 5, false),
        ));
        book.apply(ChatChange::Pinned(
            id("c@s.whatsapp.net"),
            PinChange::local(Some(100), 100),
        ));

        assert_eq!(
            order(&book),
            ["c@s.whatsapp.net", "b@s.whatsapp.net", "a@s.whatsapp.net"]
        );
    }

    #[test]
    #[test]
    fn current_history_snapshot_unpins_but_alias_stub_does_not() {
        let mut book = ChatBook::default();
        let chat = id("1@s.whatsapp.net");
        book.apply(ChatChange::Message(chat.clone(), message("hi", 10, false)));
        book.apply(ChatChange::Pinned(
            chat.clone(),
            PinChange::local(Some(5), 5),
        ));
        // Alias stub saying unpinned must not clear the live pin.
        book.apply(ChatChange::SameChat(chat.clone(), id("9@lid")));
        book.apply(ChatChange::History(
            id("9@lid"),
            HistoryChat {
                preview: Some(message("hi", 10, false)),
                active_at: 10,
                pinned_known: true,
                ..HistoryChat::default()
            },
        ));
        assert_eq!(book.get(&chat).and_then(|c| c.pinned_at), Some(5));
        // Current snapshot from the chat's own address settles it.
        book.apply(ChatChange::History(
            chat.clone(),
            HistoryChat {
                preview: Some(message("hi", 10, false)),
                active_at: 10,
                pinned_known: true,
                ..HistoryChat::default()
            },
        ));
        assert_eq!(book.get(&chat).and_then(|c| c.pinned_at), None);
    }

    #[test]
    fn alias_unpin_replay_does_not_unpin_the_live_chat() {
        let mut book = ChatBook::default();
        let chat = id("1@s.whatsapp.net");
        book.apply(ChatChange::Message(chat.clone(), message("hi", 10, false)));
        book.apply(ChatChange::SameChat(chat.clone(), id("9@lid")));
        // The phone's pin, then the stale duplicate index under
        // the LID replayed after it at connect.
        book.apply(ChatChange::Pinned(
            chat.clone(),
            PinChange {
                pinned_at: Some(100),
                action_at: 100,
                full_sync: true,
            },
        ));
        book.apply(ChatChange::Pinned(
            id("9@lid"),
            PinChange {
                pinned_at: None,
                action_at: 90,
                full_sync: true,
            },
        ));
        assert_eq!(book.get(&chat).and_then(|c| c.pinned_at), Some(100));
        // A genuine unpin under the chat's own address lands.
        book.apply(ChatChange::Pinned(
            chat.clone(),
            PinChange {
                pinned_at: None,
                action_at: 110,
                full_sync: false,
            },
        ));
        assert_eq!(book.get(&chat).and_then(|c| c.pinned_at), None);
        // And the older pin replayed after it does not resurrect.
        book.apply(ChatChange::Pinned(
            chat.clone(),
            PinChange {
                pinned_at: Some(100),
                action_at: 100,
                full_sync: true,
            },
        ));
        assert_eq!(book.get(&chat).and_then(|c| c.pinned_at), None);
    }

    #[test]
    fn pin_makes_a_row_and_unarchives_but_unknown_unpin_makes_none() {
        let mut book = ChatBook::default();
        let chat = id("1@s.whatsapp.net");
        book.apply(ChatChange::Pinned(chat.clone(), PinChange::local(None, 10)));
        assert!(book.get(&chat).is_none());
        book.apply(ChatChange::Pinned(
            chat.clone(),
            PinChange::local(Some(10), 10),
        ));
        assert_eq!(order(&book), ["1@s.whatsapp.net"]);
        book.apply(ChatChange::Archived(
            chat.clone(),
            true,
            CoveredAction::local(100),
        ));
        assert!(book.listed(0).is_empty());
        book.apply(ChatChange::Pinned(
            chat.clone(),
            PinChange::local(Some(20), 20),
        ));
        assert_eq!(order(&book), ["1@s.whatsapp.net"]);
        assert!(!book.get(&chat).is_some_and(|c| c.archived));
    }

    fn pinned_chats_keep_their_places_when_messages_arrive() {
        let mut book = ChatBook::default();
        for chat in ["a@s.whatsapp.net", "b@s.whatsapp.net"] {
            book.apply(ChatChange::Pinned(
                id(chat),
                PinChange::local(Some(100), 100),
            ));
        }
        book.apply(ChatChange::Message(
            id("a@s.whatsapp.net"),
            message("hi", 10, false),
        ));
        let before: Vec<String> = order(&book).into_iter().map(str::to_owned).collect();
        book.apply(ChatChange::Message(
            id("b@s.whatsapp.net"),
            message("hi", 20, false),
        ));
        assert_eq!(
            order(&book),
            before.iter().map(String::as_str).collect::<Vec<_>>()
        );
    }

    #[test]
    fn the_favorites_list_replaces_the_one_before() {
        let mut book = ChatBook::default();
        for chat in ["a@s.whatsapp.net", "b@s.whatsapp.net", "c@s.whatsapp.net"] {
            book.apply(ChatChange::Archived(
                id(chat),
                false,
                CoveredAction::local(100),
            ));
        }
        book.apply(ChatChange::Favorites(vec![
            id("a@s.whatsapp.net"),
            id("b@s.whatsapp.net"),
        ]));
        // The whole list is kept as sent, in the phone's order,
        // a favorite with no known chat included: a change
        // here sends it back whole, and rebuilding it from the
        // known chats would drop that one from the phone.
        book.apply(ChatChange::Favorites(vec![
            id("b@s.whatsapp.net"),
            id("unknown@s.whatsapp.net"),
            id("b@s.whatsapp.net"),
        ]));
        assert_eq!(
            book.favorites(),
            [id("b@s.whatsapp.net"), id("unknown@s.whatsapp.net")]
        );
        book.apply(ChatChange::Favorites(vec![id("b@s.whatsapp.net")]));
        let favorites: Vec<&str> = book
            .listed(0)
            .into_iter()
            .filter(|chat| chat.favorite)
            .map(|chat| chat.id.as_str())
            .collect();
        assert_eq!(favorites, ["b@s.whatsapp.net"]);
    }

    #[test]
    fn archived_chats_leave_the_list_and_are_counted() {
        let mut book = ChatBook::default();
        book.apply(ChatChange::Message(
            id("a@s.whatsapp.net"),
            message("hi", 1, false),
        ));
        book.apply(ChatChange::Archived(
            id("a@s.whatsapp.net"),
            true,
            CoveredAction::local(100),
        ));

        assert_eq!(book.listed(0).len(), 0);
        assert_eq!(book.archived().len(), 1);
    }

    #[test]
    fn archive_applies_once_and_replays_change_nothing() {
        let mut book = ChatBook::default();
        let chat = id("a@g.us");
        book.apply(ChatChange::Message(chat.clone(), message("hi", 50, false)));
        book.take_dirty();
        // Archived on the phone, then the same index replayed
        // at every reconnect, under the chat's own address and
        // again by hand: only the first lands. A repeat marks
        // nothing dirty, so nothing is rewritten or logged.
        let phone_archive = CoveredAction {
            covered_until: Some(50),
            action_at: 60,
            full_sync: true,
        };
        book.apply(ChatChange::Archived(chat.clone(), true, phone_archive));
        assert_eq!(book.archived().len(), 1);
        assert!(book.take_dirty().chats.contains(&chat));
        for action in [
            phone_archive,
            CoveredAction {
                action_at: 0,
                ..phone_archive
            },
            CoveredAction::local(100),
        ] {
            book.apply(ChatChange::Archived(chat.clone(), true, action));
            assert_eq!(book.archived().len(), 1);
            assert!(book.take_dirty().chats.is_empty());
        }
        // An unarchive replayed from before the manual archive
        // above does not undo it; a newer one from the phone
        // still restores the chat, and its repeat is likewise
        // a no-op.
        book.apply(ChatChange::Archived(
            chat.clone(),
            false,
            CoveredAction {
                covered_until: Some(50),
                action_at: 90,
                full_sync: true,
            },
        ));
        assert_eq!(book.archived().len(), 1);
        assert!(book.take_dirty().chats.is_empty());
        let phone_unarchive = CoveredAction {
            covered_until: Some(50),
            action_at: 110,
            full_sync: true,
        };
        book.apply(ChatChange::Archived(chat.clone(), false, phone_unarchive));
        assert_eq!(book.listed(0).len(), 1);
        book.take_dirty();
        book.apply(ChatChange::Archived(chat.clone(), false, phone_unarchive));
        assert_eq!(book.listed(0).len(), 1);
        assert!(book.take_dirty().chats.is_empty());
        // And the archive replayed from before that unarchive
        // does not re-archive it at the next reconnect.
        book.apply(ChatChange::Archived(chat, true, phone_archive));
        assert_eq!(book.listed(0).len(), 1);
        assert!(book.take_dirty().chats.is_empty());
    }

    #[test]
    fn locked_chats_leave_the_list_and_the_archive_until_unlocked() {
        let mut book = ChatBook::default();
        for (chat, at) in [("a@s.whatsapp.net", 1), ("b@s.whatsapp.net", 2)] {
            book.apply(ChatChange::Message(id(chat), message("hi", at, false)));
        }
        book.apply(ChatChange::Archived(
            id("b@s.whatsapp.net"),
            true,
            CoveredAction::local(100),
        ));
        book.apply(ChatChange::Locked(id("a@s.whatsapp.net"), true));
        book.apply(ChatChange::Locked(id("b@s.whatsapp.net"), true));

        assert_eq!(book.listed(0).len(), 0);
        assert_eq!(book.archived().len(), 0);
        assert_eq!(book.locked().len(), 2);

        book.apply(ChatChange::Locked(id("b@s.whatsapp.net"), false));
        assert_eq!(book.archived().len(), 1);
        assert_eq!(book.locked().len(), 1);
    }

    #[test]
    fn snoozed_chats_leave_the_list_until_they_wake() {
        let mut book = ChatBook::default();
        for chat in ["a@s.whatsapp.net", "b@s.whatsapp.net", "c@s.whatsapp.net"] {
            book.apply(ChatChange::Message(id(chat), message("hi", 1, false)));
            book.apply(ChatChange::Snoozed(id(chat), Some(1_000)));
        }
        // The archive and the lock outrank a snooze.
        book.apply(ChatChange::Archived(
            id("b@s.whatsapp.net"),
            true,
            CoveredAction::local(100),
        ));
        book.apply(ChatChange::Locked(id("c@s.whatsapp.net"), true));

        assert_eq!(book.listed(500).len(), 0);
        assert_eq!(book.snoozed(500).len(), 1);
        assert_eq!(book.archived().len(), 1);
        assert_eq!(book.locked().len(), 1);
        // Woken by the clock, and by hand.
        assert_eq!(book.listed(1_000).len(), 1);
        book.apply(ChatChange::Snoozed(id("a@s.whatsapp.net"), None));
        assert_eq!(book.snoozed(500).len(), 0);
    }

    #[test]
    fn a_timed_mute_is_cleared_when_its_time_runs_out() {
        let mut book = book_with(
            &[
                "a@s.whatsapp.net",
                "b@s.whatsapp.net",
                "c@s.whatsapp.net",
                "d@s.whatsapp.net",
            ],
            &[],
        );
        let now = 1_800_000_000;
        // Ran out, still standing, forever, and a millisecond
        // stamp whose seconds have also passed.
        book.chats.get_mut(&id("a@s.whatsapp.net")).unwrap().mute = Some(Mute::Until(now - 1));
        book.chats.get_mut(&id("b@s.whatsapp.net")).unwrap().mute = Some(Mute::Until(now + 3_600));
        book.chats.get_mut(&id("c@s.whatsapp.net")).unwrap().mute = Some(Mute::Forever);
        book.chats.get_mut(&id("d@s.whatsapp.net")).unwrap().mute =
            Some(Mute::Until((now - 60) * 1000));
        let mut unmuted = book.expire_mutes(now);
        unmuted.sort();
        assert_eq!(
            unmuted,
            vec![id("a@s.whatsapp.net"), id("d@s.whatsapp.net")]
        );
        assert_eq!(book.get(&id("a@s.whatsapp.net")).unwrap().mute, None);
        assert_eq!(
            book.get(&id("b@s.whatsapp.net")).unwrap().mute,
            Some(Mute::Until(now + 3_600))
        );
        assert_eq!(
            book.get(&id("c@s.whatsapp.net")).unwrap().mute,
            Some(Mute::Forever)
        );
        // Cleared once: the next tick has nothing to unmute,
        // and a replayed expired mute does not stand again.
        assert!(book.expire_mutes(now + 60).is_empty());
        book.apply(ChatChange::Muted(
            id("a@s.whatsapp.net"),
            Some(Mute::Until(1_000)),
        ));
        assert_eq!(book.get(&id("a@s.whatsapp.net")).unwrap().mute, None);
    }

    #[test]
    fn incoming_messages_count_as_unread_until_a_reply() {
        let mut book = ChatBook::default();
        let chat = id("a@s.whatsapp.net");
        book.apply(ChatChange::Message(chat.clone(), message("one", 1, false)));
        book.apply(ChatChange::Message(chat.clone(), message("two", 2, false)));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(2));

        book.apply(ChatChange::Message(chat.clone(), message("reply", 3, true)));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(0));
    }

    #[test]
    fn a_call_never_counts_the_chat_unread() {
        let mut book = ChatBook::default();
        let chat = id("a@s.whatsapp.net");
        let missed = |call: &str, at: i64| Preview {
            kind: ContentKind::MissedVoiceCall,
            text: String::new(),
            sent_at: at,
            from_me: false,
            author: None,
            author_id: None,
            id: Some(call.into()),
            delivery: None,
            deleted: false,
        };
        // No answer: previews as missed, counts nothing (fix522).
        book.apply(ChatChange::Call(chat.clone(), missed("C1", 10)));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(0));
        assert_eq!(
            book.get(&chat)
                .and_then(|c| c.preview.as_ref().map(|p| p.kind)),
            Some(ContentKind::MissedVoiceCall)
        );
        // The call history re-files kept calls at startup: the
        // same call, an older one, and a second missed call
        // still count nothing.
        book.apply(ChatChange::Call(chat.clone(), missed("C1", 10)));
        book.apply(ChatChange::Call(chat.clone(), missed("C0", 5)));
        book.apply(ChatChange::Call(chat.clone(), missed("C2", 20)));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(0));
        // A message still counts, and the later word on a call
        // done on the phone — answered after previewing missed,
        // with that message in between — neither adds nor takes
        // the message's unread away.
        book.apply(ChatChange::Message(chat.clone(), message("hi", 22, false)));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(1));
        book.apply(ChatChange::Call(chat.clone(), missed("C9", 25)));
        let mut corrected = missed("C9", 25);
        corrected.kind = ContentKind::VoiceCall;
        book.apply(ChatChange::Call(chat.clone(), corrected));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(1));
        assert_eq!(
            book.get(&chat)
                .and_then(|c| c.preview.as_ref().map(|p| p.kind)),
            Some(ContentKind::VoiceCall)
        );
        // An answered or outgoing call is news, not unread.
        let mut answered = missed("C3", 30);
        answered.kind = ContentKind::VoiceCall;
        answered.from_me = true;
        book.apply(ChatChange::Call(chat.clone(), answered));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(1));
    }

    #[test]
    fn a_call_stub_message_never_counts_unread() {
        // fix536: a call also arrives as a stub message, and
        // that path counted answered-elsewhere calls unread
        // after fix522 closed the call-record path.
        let mut book = ChatBook::default();
        let chat = id("a@s.whatsapp.net");
        let call = |at: i64, from_me: bool| Preview {
            kind: ContentKind::VoiceCall,
            text: String::new(),
            sent_at: at,
            from_me,
            author: None,
            author_id: None,
            id: Some(format!("C{at}")),
            delivery: None,
            deleted: false,
        };
        book.apply(ChatChange::Message(chat.clone(), call(10, false)));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(0));
        // A genuine message counts, and an outgoing call after
        // it does not read it away.
        book.apply(ChatChange::Message(chat.clone(), message("hi", 20, false)));
        book.apply(ChatChange::Message(chat.clone(), call(30, true)));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(1));
        // History whose lone unread is the incoming call
        // itself does not resurrect the badge.
        let mut fresh = ChatBook::default();
        fresh.apply(ChatChange::History(
            chat.clone(),
            HistoryChat {
                preview: Some(call(40, false)),
                active_at: 40,
                unread: Some(1),
                ..HistoryChat::default()
            },
        ));
        assert_eq!(fresh.get(&chat).map(|c| c.unread), Some(0));
    }

    #[test]
    fn a_replayed_receipt_for_an_older_message_keeps_newer_unread() {
        let mut book = ChatBook::default();
        let chat = id("a@s.whatsapp.net");
        let mut first = message("one", 1, false);
        first.id = Some("M1".into());
        let mut second = message("two", 2, false);
        second.id = Some("M2".into());
        book.apply(ChatChange::Message(chat.clone(), first));
        book.apply(ChatChange::Message(chat.clone(), second));
        book.apply(ChatChange::ReadMessages(chat.clone(), vec!["M1".into()]));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(2));
        book.apply(ChatChange::ReadMessages(chat.clone(), vec!["M2".into()]));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(0));
    }

    #[test]
    fn a_replayed_mark_read_keeps_newer_unread() {
        let mut book = ChatBook::default();
        let chat = id("a@s.whatsapp.net");
        book.apply(ChatChange::Message(chat.clone(), message("one", 10, false)));
        book.apply(ChatChange::Message(chat.clone(), message("two", 20, false)));
        // The phone marked the chat read covering only the first
        // message; app-state replay delivers that action again at
        // connect, after both arrived. The second stands unread.
        book.apply(ChatChange::Read(chat.clone(), true, Some(10)));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(2));
        assert_eq!(book.get(&chat).map(|c| c.marked_unread), Some(false));
        // A stale mark-unread likewise leaves a read chat read.
        book.apply(ChatChange::Read(chat.clone(), true, Some(20)));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(0));
        book.apply(ChatChange::Message(
            chat.clone(),
            message("three", 30, false),
        ));
        book.apply(ChatChange::Read(chat.clone(), false, Some(20)));
        assert_eq!(book.get(&chat).map(|c| c.marked_unread), Some(false));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(1));
        // A deliberate action here covers everything.
        book.apply(ChatChange::Read(chat.clone(), true, None));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(0));
    }

    #[test]
    fn a_stale_mark_read_recovers_a_zeroed_counter() {
        let mut book = ChatBook::default();
        let chat = id("a@s.whatsapp.net");
        book.apply(ChatChange::Message(chat.clone(), message("one", 10, false)));
        book.apply(ChatChange::Message(chat.clone(), message("two", 20, false)));
        // An older build let the replay zero the counter.
        book.apply(ChatChange::Read(chat.clone(), true, Some(20)));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(0));
        // The phone's action in fact covers only the first
        // message: the second stands unread there, so the badge
        // comes back, and a recount raises it to the exact count.
        assert!(book.unread_recovery(&chat, 10).is_none());
        let mut zeroed = ChatBook::default();
        zeroed.apply(ChatChange::History(
            chat.clone(),
            HistoryChat {
                preview: Some(message("two", 20, false)),
                active_at: 20,
                unread: Some(0),
                ..HistoryChat::default()
            },
        ));
        assert_eq!(zeroed.get(&chat).map(|c| c.unread), Some(0));
        assert!(zeroed.unread_recovery(&chat, 10).is_some());
        zeroed.apply(ChatChange::Read(chat.clone(), true, Some(10)));
        assert_eq!(zeroed.get(&chat).map(|c| c.unread), Some(1));
        zeroed.apply(ChatChange::RecoverUnread(chat.clone(), 2));
        assert_eq!(zeroed.get(&chat).map(|c| c.unread), Some(2));
        // Read here: the marker stops the next replay
        // resurrecting the badge.
        zeroed.apply(ChatChange::Read(chat.clone(), true, None));
        assert_eq!(zeroed.get(&chat).map(|c| c.unread), Some(0));
        assert!(zeroed.unread_recovery(&chat, 10).is_none());
        zeroed.apply(ChatChange::Read(chat.clone(), true, Some(10)));
        assert_eq!(zeroed.get(&chat).map(|c| c.unread), Some(0));
    }

    #[test]
    fn recovery_never_fires_for_own_or_marked_latest() {
        let mut book = ChatBook::default();
        let chat = id("a@g.us");
        book.apply(ChatChange::Message(chat.clone(), message("hi", 10, false)));
        book.apply(ChatChange::Message(chat.clone(), message("mine", 20, true)));
        assert!(book.unread_recovery(&chat, 10).is_none());
        book.apply(ChatChange::Read(chat.clone(), true, Some(10)));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(0));
    }

    #[test]
    fn messages_arriving_in_the_open_chat_are_read() {
        let mut book = ChatBook::default();
        let chat = id("a@s.whatsapp.net");
        book.set_open(Some(&chat));
        book.apply(ChatChange::Message(chat.clone(), message("hi", 1, false)));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(0));

        book.set_open(None);
        book.apply(ChatChange::Message(
            chat.clone(),
            message("again", 2, false),
        ));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(1));
    }

    #[test]
    fn late_history_does_not_replace_a_newer_preview() {
        let mut book = ChatBook::default();
        let chat = id("a@s.whatsapp.net");
        book.apply(ChatChange::Message(
            chat.clone(),
            message("live", 50, false),
        ));
        book.apply(ChatChange::History(
            chat.clone(),
            HistoryChat {
                preview: Some(message("history", 10, false)),
                ..Default::default()
            },
        ));

        let preview = book
            .get(&chat)
            .and_then(|c| c.preview.as_ref())
            .map(|p| p.text.as_str());
        assert_eq!(preview, Some("live"));
    }

    #[test]
    fn current_history_count_recovers_despite_a_truncated_tail() {
        let mut book = ChatBook::default();
        let chat = id("a@s.whatsapp.net");
        book.apply(ChatChange::Message(
            chat.clone(),
            message("live", 50, false),
        ));
        book.apply(ChatChange::Read(chat.clone(), true, Some(50)));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(0));
        // Included messages end at 10, but the conversation was
        // active at 50 and the phone counts 3 unread: raise.
        book.apply(ChatChange::History(
            chat.clone(),
            HistoryChat {
                preview: Some(message("history", 10, false)),
                active_at: 50,
                unread: Some(3),
                ..Default::default()
            },
        ));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(3));
        // The same current evidence counting none clears
        // (fix591): the snapshot is generated at connect, its
        // activity evidences the latest message, and a zero is
        // the phone saying it was read there while the app was
        // away. Raise-only kept that badge forever.
        book.apply(ChatChange::History(
            chat.clone(),
            HistoryChat {
                preview: Some(message("history", 10, false)),
                active_at: 50,
                unread: Some(0),
                ..Default::default()
            },
        ));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(0));
    }

    #[test]
    fn history_does_not_resurrect_a_chat_read_here() {
        let mut book = ChatBook::default();
        let chat = id("a@s.whatsapp.net");
        book.apply(ChatChange::Message(
            chat.clone(),
            message("live", 50, false),
        ));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(1));
        // Read here: opened or marked read in this app.
        book.apply(ChatChange::Read(chat.clone(), true, None));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(0));
        // A later snapshot of the same latest message, taken
        // before that reading, still counts 3 unread and marked.
        book.apply(ChatChange::History(
            chat.clone(),
            HistoryChat {
                preview: Some(message("live", 50, false)),
                active_at: 50,
                unread: Some(3),
                marked_unread: Some(true),
                ..Default::default()
            },
        ));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(0));
        assert_eq!(book.get(&chat).map(|c| c.marked_unread), Some(false));
        // The truncated-tail shape likewise: included messages
        // end at 10, activity at the read message's time.
        book.apply(ChatChange::History(
            chat.clone(),
            HistoryChat {
                preview: Some(message("history", 10, false)),
                active_at: 50,
                unread: Some(3),
                marked_unread: Some(true),
                ..Default::default()
            },
        ));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(0));
        assert_eq!(book.get(&chat).map(|c| c.marked_unread), Some(false));
        // A snapshot evidencing a newer message still counts:
        // that message arrived after the reading.
        book.apply(ChatChange::History(
            chat.clone(),
            HistoryChat {
                preview: Some(message("newer", 60, false)),
                active_at: 60,
                unread: Some(2),
                ..Default::default()
            },
        ));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(2));
    }

    #[test]
    fn phone_read_same_latest_message_clears_unread_sign() {
        let mut book = ChatBook::default();
        let chat = id("a@s.whatsapp.net");
        book.apply(ChatChange::Message(
            chat.clone(),
            message("live", 50, false),
        ));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(1));
        // Read on the phone: its snapshot of the same latest
        // message counts none unread and not marked.
        book.apply(ChatChange::History(
            chat.clone(),
            HistoryChat {
                preview: Some(message("live", 50, false)),
                active_at: 50,
                unread: Some(0),
                marked_unread: Some(false),
                ..Default::default()
            },
        ));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(0));
        assert_eq!(book.get(&chat).map(|c| c.marked_unread), Some(false));
    }

    #[test]
    fn phone_read_while_away_clears_on_the_next_snapshot() {
        // fix591: read on the phone while the app was closed;
        // the snapshot at connect counts none unread, but its
        // included tail stops short of the latest message, and
        // a stub snapshot carries no preview at all. Both are
        // current by activity and both clear.
        for preview in [Some(message("older", 40, false)), None] {
            let mut book = ChatBook::default();
            let chat = id("a@s.whatsapp.net");
            book.apply(ChatChange::Message(
                chat.clone(),
                message("live", 50, false),
            ));
            assert_eq!(book.get(&chat).map(|c| c.unread), Some(1));
            book.apply(ChatChange::History(
                chat.clone(),
                HistoryChat {
                    preview,
                    active_at: 50,
                    unread: Some(0),
                    marked_unread: Some(false),
                    ..Default::default()
                },
            ));
            assert_eq!(book.get(&chat).map(|c| c.unread), Some(0));
            assert_eq!(book.get(&chat).map(|c| c.marked_unread), Some(false));
        }
    }

    #[test]
    fn a_phone_read_receipt_before_the_message_still_reads_it() {
        // fix591: at connect the read-elsewhere receipt can
        // land ahead of the offline message it covers.
        let mut book = ChatBook::default();
        let chat = id("a@s.whatsapp.net");
        let mut first = message("one", 10, false);
        first.id = Some("M1".into());
        let mut second = message("two", 20, false);
        second.id = Some("M2".into());
        book.apply(ChatChange::ReadMessages(
            chat.clone(),
            vec!["M2".into(), "M1".into()],
        ));
        book.apply(ChatChange::Message(chat.clone(), first));
        book.apply(ChatChange::Message(chat.clone(), second));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(0));
    }

    #[test]
    fn a_phone_read_under_the_other_address_survives_the_merge() {
        // fix591: the mark-read landed under the number, the
        // message under the LID; linking them must not bring
        // the badge back.
        let mut book = ChatBook::default();
        let lid = id("100000000000001@lid");
        let number = id("260961717804@s.whatsapp.net");
        book.apply(ChatChange::Message(lid.clone(), message("hi", 50, false)));
        assert_eq!(book.get(&lid).map(|c| c.unread), Some(1));
        book.apply(ChatChange::Read(number.clone(), true, Some(50)));
        book.apply(ChatChange::SameChat(lid.clone(), number.clone()));
        assert_eq!(book.get(&number).map(|c| c.unread), Some(0));
    }

    #[test]
    fn a_replayed_seen_message_does_not_count_again() {
        let mut book = ChatBook::default();
        let chat = id("a@s.whatsapp.net");
        let mut seen = message("hi", 50, false);
        seen.id = Some("M1".into());
        book.apply(ChatChange::Message(chat.clone(), seen.clone()));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(1));
        // Delivered again before being read: still one message.
        book.apply(ChatChange::Message(chat.clone(), seen.clone()));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(1));
        book.apply(ChatChange::Read(chat.clone(), true, None));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(0));
        // Delivered again after being read: no badge returns.
        book.apply(ChatChange::Message(chat.clone(), seen));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(0));
        // A genuinely newer message still counts.
        book.apply(ChatChange::Message(chat.clone(), message("new", 60, false)));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(1));
    }

    #[test]
    fn late_history_stub_does_not_archive_a_known_chat() {
        let mut book = ChatBook::default();
        let chat = id("5511999@s.whatsapp.net");
        book.apply(ChatChange::Message(
            chat.clone(),
            message("live", 50, false),
        ));
        // The relink stub for the address the chat moved away
        // from, folded into the same row, saying archived.
        book.apply(ChatChange::History(
            chat.clone(),
            HistoryChat {
                preview: Some(message("live", 50, false)),
                active_at: 50,
                archived: true,
                ..Default::default()
            },
        ));
        assert_eq!(book.listed(0).len(), 1);
        assert_eq!(book.archived().len(), 0);

        // A chat first seen in a snapshot keeps the archive
        // the snapshot says, and a live archive update still
        // archives a known chat.
        let other = id("5522888@s.whatsapp.net");
        book.apply(ChatChange::History(
            other.clone(),
            HistoryChat {
                preview: Some(message("old", 10, false)),
                active_at: 10,
                archived: true,
                ..Default::default()
            },
        ));
        assert_eq!(book.archived().len(), 1);
        book.apply(ChatChange::Archived(chat, true, CoveredAction::local(100)));
        assert_eq!(book.listed(0).len(), 0);
    }

    #[test]
    fn alias_delete_and_archive_do_not_hide_the_kept_chat() {
        let mut book = ChatBook::default();
        let phone = id("5511999@s.whatsapp.net");
        let lid = id("123456@lid");
        book.apply(ChatChange::Message(
            phone.clone(),
            message("live", 50, false),
        ));
        book.apply(ChatChange::SameChat(lid.clone(), phone.clone()));

        // The connect replay for the moved-away address: its
        // range ends at the stub's last message, before the live
        // chat's latest at 50.
        let stale = CoveredAction {
            covered_until: Some(10),
            action_at: 10,
            full_sync: true,
        };
        book.apply(ChatChange::Archived(lid.clone(), true, stale));
        assert_eq!(book.listed(0).len(), 1);
        book.apply(ChatChange::Deleted(lid.clone(), stale));
        assert_eq!(book.listed(0).len(), 1);
        // A replay with no range said proves nothing either.
        book.apply(ChatChange::Deleted(
            lid,
            CoveredAction {
                covered_until: None,
                action_at: 0,
                full_sync: true,
            },
        ));
        assert_eq!(book.listed(0).len(), 1);

        // An archive for an address with no chat creates no
        // empty Unknown stub in the archive.
        book.apply(ChatChange::Archived(
            id("999@lid"),
            true,
            CoveredAction::local(100),
        ));
        assert_eq!(book.archived().len(), 0);

        // Addressed to the row itself, both still work.
        book.apply(ChatChange::Archived(
            phone.clone(),
            true,
            CoveredAction::local(100),
        ));
        assert_eq!(book.archived().len(), 1);
        book.apply(ChatChange::Deleted(phone, CoveredAction::local(100)));
        assert_eq!(book.archived().len(), 0);
    }

    #[test]
    fn phone_archive_and_delete_through_the_lid_follow() {
        let mut book = ChatBook::default();
        let phone = id("5511999@s.whatsapp.net");
        let lid = id("123456@lid");
        book.apply(ChatChange::Message(
            phone.clone(),
            message("live", 50, false),
        ));
        book.apply(ChatChange::SameChat(lid.clone(), phone.clone()));

        // Archived on the phone: WhatsApp addresses it to the
        // LID, its range covers the latest message at 50, and it
        // was made after it. Live, and replayed at the next
        // connect after being made offline, both follow.
        let phone_action = CoveredAction {
            covered_until: Some(50),
            action_at: 60,
            full_sync: false,
        };
        book.apply(ChatChange::Archived(lid.clone(), true, phone_action));
        assert_eq!(book.listed(0).len(), 0);
        assert_eq!(book.archived().len(), 1);
        book.apply(ChatChange::Archived(
            lid.clone(),
            false,
            CoveredAction::local(70),
        ));
        assert_eq!(book.listed(0).len(), 1);
        // The same phone archive replayed at the next connect
        // is older than that unarchive: it must not take the
        // chat out of the list again.
        book.apply(ChatChange::Archived(
            lid.clone(),
            true,
            CoveredAction {
                full_sync: true,
                ..phone_action
            },
        ));
        assert_eq!(book.listed(0).len(), 1);
        assert_eq!(book.archived().len(), 0);
        // An archive made on the phone after it, replayed at a
        // connect after being made offline, still follows.
        book.apply(ChatChange::Archived(
            lid.clone(),
            true,
            CoveredAction {
                covered_until: Some(50),
                action_at: 80,
                full_sync: true,
            },
        ));
        assert_eq!(book.archived().len(), 1);

        // Deleted on the phone through the LID: the row goes.
        book.apply(ChatChange::Deleted(lid, phone_action));
        assert_eq!(book.archived().len(), 0);
        assert!(book.get(&phone).is_none());
    }

    #[test]
    fn phone_number_and_lid_merge_into_one_chat() {
        let mut book = ChatBook::default();
        let phone = id("5511999@s.whatsapp.net");
        let lid = id("123456@lid");
        book.apply(ChatChange::Message(
            phone.clone(),
            message("by phone", 1, false),
        ));
        book.apply(ChatChange::Message(
            lid.clone(),
            message("by lid", 2, false),
        ));
        book.apply(ChatChange::SameChat(lid.clone(), phone.clone()));

        assert_eq!(book.listed(0).len(), 1);
        let merged = book
            .get(&phone)
            .map(|c| (c.preview.clone().map(|p| p.text), c.unread));
        // One arrival under each address: the merged chat
        // holds both, not the larger count alone.
        assert_eq!(merged, Some((Some("by lid".into()), 2)));
        assert_eq!(
            book.get(&lid).map(|c| &c.id),
            book.get(&phone).map(|c| &c.id)
        );

        book.apply(ChatChange::Message(lid, message("later", 3, false)));
        assert_eq!(book.listed(0).len(), 1);
    }

    #[test]
    fn status_updates_and_channels_stay_out_of_the_list() {
        let mut book = ChatBook::default();
        book.apply(ChatChange::Message(
            id("status@broadcast"),
            message("story", 1, false),
        ));
        book.apply(ChatChange::Message(
            id("1@newsletter"),
            message("post", 1, false),
        ));

        assert_eq!(book.listed(0).len(), 0);
    }

    fn title(book: &ChatBook, chat: &ChatId) -> Option<String> {
        let addresses = book.addresses();
        let chat = book.get(chat)?;
        let aliases = addresses.get(&chat.id).map_or(&[][..], Vec::as_slice);
        Some(book.title(chat, aliases))
    }

    #[test]
    fn title_prefers_the_address_book_then_falls_back_to_the_number() {
        let mut book = ChatBook::default();
        let chat = id("5511999@s.whatsapp.net");
        book.apply(ChatChange::Message(chat.clone(), message("hi", 1, false)));
        assert_eq!(title(&book, &chat).as_deref(), Some("+5511999"));

        book.apply(ChatChange::PushName(chat.clone(), "Ana".into()));
        assert_eq!(title(&book, &chat).as_deref(), Some("~ Ana"));

        book.apply(ChatChange::ContactName(chat.clone(), "Ana Souza".into()));
        assert_eq!(title(&book, &chat).as_deref(), Some("Ana Souza"));
    }

    #[test]
    fn a_lid_chat_finds_names_saved_under_the_phone_number() {
        let mut book = ChatBook::default();
        let lid = id("123@lid");
        book.apply(ChatChange::Message(lid.clone(), message("hi", 1, false)));
        assert_eq!(title(&book, &lid).as_deref(), Some("Unknown contact"));

        book.apply(ChatChange::ContactName(
            id("5511999@s.whatsapp.net"),
            "Ana".into(),
        ));
        book.apply(ChatChange::SameChat(
            lid.clone(),
            id("5511999@s.whatsapp.net"),
        ));
        assert_eq!(title(&book, &lid).as_deref(), Some("Ana"));
    }

    #[test]
    fn a_name_reaches_every_address_of_the_person() {
        let mut book = ChatBook::default();
        book.apply(ChatChange::ContactName(
            id("5@s.whatsapp.net"),
            "Ana".into(),
        ));
        book.apply(ChatChange::SameChat(id("5@lid"), id("5@s.whatsapp.net")));
        let names = book.names();
        assert_eq!(
            names
                .get(&id("5@lid"))
                .and_then(|name| name.saved.as_deref()),
            Some("Ana")
        );
    }

    #[test]
    fn a_name_reaches_every_address_however_many_there_are() {
        // Saved under the phone number, chosen under one LID, and a
        // second LID besides: every address ends with both names,
        // whichever order the aliases are visited in. A blank name
        // under one address wins over nothing.
        let mut book = ChatBook::default();
        book.apply(ChatChange::ContactName(
            id("5@s.whatsapp.net"),
            "Ana".into(),
        ));
        book.apply(ChatChange::PushName(id("5@lid"), "aninha".into()));
        book.apply(ChatChange::PushName(id("6@lid"), "  ".into()));
        book.apply(ChatChange::SameChat(id("5@lid"), id("5@s.whatsapp.net")));
        book.apply(ChatChange::SameChat(id("6@lid"), id("5@lid")));
        let names = book.names();
        for address in ["5@s.whatsapp.net", "5@lid", "6@lid"] {
            assert_eq!(
                names.get(&id(address)),
                Some(&PersonName {
                    saved: Some("Ana".into()),
                    chosen: Some("aninha".into()),
                    business: None,
                    username: None,
                }),
                "{address}"
            );
        }
    }

    #[test]
    fn names_alone_do_not_create_chats() {
        let mut book = ChatBook::default();
        book.apply(ChatChange::PushName(id("1@lid"), "Ana".into()));
        book.apply(ChatChange::ContactName(
            id("2@s.whatsapp.net"),
            "Bruno".into(),
        ));

        assert_eq!(book.listed(0).len(), 0);
        assert_eq!(book.take_dirty().people.len(), 2);
    }

    #[test]
    fn reports_merged_and_deleted_chats_as_dirty() {
        let mut book = ChatBook::default();
        book.apply(ChatChange::Message(id("a@lid"), message("x", 1, false)));
        book.apply(ChatChange::Message(
            id("a@s.whatsapp.net"),
            message("y", 2, false),
        ));
        book.take_dirty();

        book.apply(ChatChange::SameChat(id("a@lid"), id("a@s.whatsapp.net")));
        let dirty = book.take_dirty();
        assert!(
            dirty.chats.contains(&id("a@lid")) && dirty.chats.contains(&id("a@s.whatsapp.net"))
        );
        // The phone address survives the merge; the LID is
        // the alias pointing at it.
        assert_eq!(dirty.aliases, [(id("a@lid"), id("a@s.whatsapp.net"))]);

        book.apply(ChatChange::Deleted(
            id("a@s.whatsapp.net"),
            CoveredAction::local(100),
        ));
        assert!(book.take_dirty().chats.contains(&id("a@s.whatsapp.net")));
        assert_eq!(book.listed(0).len(), 0);
    }

    #[test]
    fn the_open_chat_follows_a_merge() {
        let mut book = ChatBook::default();
        let phone = id("5511999@s.whatsapp.net");
        let lid = id("123456@lid");
        book.apply(ChatChange::Message(
            phone.clone(),
            message("by phone", 1, false),
        ));
        book.apply(ChatChange::Message(
            lid.clone(),
            message("by lid", 2, false),
        ));
        book.set_open(Some(&phone));
        book.apply(ChatChange::SameChat(lid.clone(), phone.clone()));
        // Arrivals under either address are read as they come:
        // left naming the merged-away phone address, the open
        // chat would have counted this arrival unread.
        book.apply(ChatChange::Message(
            phone.clone(),
            message("later", 3, false),
        ));
        assert_eq!(book.get(&lid).map(|c| c.unread), Some(0));
    }

    #[test]
    fn a_late_own_message_keeps_newer_unread() {
        let mut book = ChatBook::default();
        let chat = id("a@s.whatsapp.net");
        book.apply(ChatChange::Message(chat.clone(), message("new", 20, false)));
        // Sent before the unread message, delivered after it.
        book.apply(ChatChange::Message(
            chat.clone(),
            message("old reply", 10, true),
        ));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(1));
        // A reply newer than everything known still reads it.
        book.apply(ChatChange::Message(
            chat.clone(),
            message("reply", 30, true),
        ));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(0));
    }

    #[test]
    fn stale_history_neither_resurrects_nor_clears_unread() {
        let mut book = ChatBook::default();
        let chat = id("a@s.whatsapp.net");
        book.apply(ChatChange::Message(
            chat.clone(),
            message("live", 50, false),
        ));
        book.apply(ChatChange::Read(chat.clone(), true, None));
        book.apply(ChatChange::History(
            chat.clone(),
            HistoryChat {
                preview: Some(message("history", 10, false)),
                unread: Some(3),
                ..Default::default()
            },
        ));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(0));

        // A snapshot newer than everything known is the
        // phone's own count, clearing included.
        book.apply(ChatChange::Message(
            chat.clone(),
            message("again", 60, false),
        ));
        book.apply(ChatChange::History(
            chat.clone(),
            HistoryChat {
                preview: Some(message("read on the phone", 70, true)),
                unread: Some(0),
                ..Default::default()
            },
        ));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(0));

        // A newer stub carrying no count at all is silence, not
        // zero: the counter the chat holds stays.
        book.apply(ChatChange::Message(
            chat.clone(),
            message("newer still", 80, false),
        ));
        book.apply(ChatChange::History(
            chat.clone(),
            HistoryChat {
                preview: Some(message("stub", 90, false)),
                ..Default::default()
            },
        ));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(1));
    }

    #[test]
    fn a_receipt_reads_a_chat_whose_latest_is_our_own_without_an_id() {
        let mut book = ChatBook::default();
        let chat = id("a@s.whatsapp.net");
        book.apply(ChatChange::Message(chat.clone(), message("hi", 1, false)));
        book.apply(ChatChange::History(
            chat.clone(),
            HistoryChat {
                preview: Some(message("reply", 2, true)),
                unread: Some(1),
                ..Default::default()
            },
        ));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(1));
        book.apply(ChatChange::ReadMessages(chat.clone(), vec!["M1".into()]));
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(0));

        // An incoming latest message without an id keeps its
        // badge: the receipt may name an older message.
        let other = id("b@s.whatsapp.net");
        book.apply(ChatChange::Message(other.clone(), message("hi", 1, false)));
        book.apply(ChatChange::ReadMessages(other.clone(), vec!["M0".into()]));
        assert_eq!(book.get(&other).map(|c| c.unread), Some(1));
    }

    #[test]
    fn gives_everyones_saved_and_chosen_names() {
        let mut book = ChatBook::default();
        let ana = ChatId::new("1@lid");
        book.apply(ChatChange::ContactName(ana.clone(), "Ana Souza".into()));
        book.apply(ChatChange::PushName(ana.clone(), "aninha".into()));
        book.apply(ChatChange::BusinessName(
            ChatId::new("2@lid"),
            "Loja".into(),
            None,
        ));
        let names = book.names();
        assert_eq!(
            names.get(&ana),
            Some(&PersonName {
                saved: Some("Ana Souza".into()),
                chosen: Some("aninha".into()),
                business: None,
                username: None,
            })
        );
        // A business name alone is a name too: it stands in
        // the map beside saved/chosen (naming order uses it).
        assert_eq!(
            names.get(&ChatId::new("2@lid")),
            Some(&PersonName {
                saved: None,
                chosen: None,
                business: Some("Loja".into()),
                username: None,
            })
        );
        assert_eq!(names.len(), 2);
    }
    #[test]
    fn a_deleted_chats_setting_replays_make_no_stub() {
        let mut book = ChatBook::default();
        let chat = id("a@s.whatsapp.net");
        book.apply(ChatChange::Message(chat.clone(), message("hi", 50, false)));
        book.apply(ChatChange::Deleted(chat.clone(), CoveredAction::local(100)));
        assert!(book.get(&chat).is_none());
        assert_eq!(book.deleted_at(&chat), Some(100));
        book.take_dirty();

        // Every setting index app-state full sync replays at
        // connect, and every local-only setting besides: none
        // recreates the row, however new it claims to be.
        for change in [
            ChatChange::Muted(chat.clone(), Some(Mute::Forever)),
            ChatChange::Muted(chat.clone(), None),
            ChatChange::Locked(chat.clone(), true),
            ChatChange::Read(chat.clone(), true, None),
            ChatChange::Read(chat.clone(), false, Some(50)),
            ChatChange::Pinned(chat.clone(), PinChange::local(Some(110), 110)),
            ChatChange::Pinned(chat.clone(), PinChange::local(None, 110)),
            ChatChange::Archived(chat.clone(), false, CoveredAction::local(110)),
            ChatChange::Archived(chat.clone(), true, CoveredAction::local(110)),
            ChatChange::Disappearing(chat.clone(), Some(60)),
            ChatChange::Snoozed(chat.clone(), Some(9_999)),
            ChatChange::AutoDownload(chat.clone(), Some(true)),
            ChatChange::Blurred(chat.clone(), true),
            ChatChange::ReadMessages(chat.clone(), vec!["M1".into()]),
            ChatChange::RecoverUnread(chat.clone(), 3),
            ChatChange::Cleared(chat.clone(), CoveredAction::local(110)),
            ChatChange::Accepted(chat.clone(), "local".into(), "real".into()),
            ChatChange::Renamed(chat.clone(), "New name".into()),
            ChatChange::PreviewDelivery(chat.clone(), vec!["M1".into()], PreviewDelivery::Read),
        ] {
            book.apply(change);
            assert!(book.get(&chat).is_none(), "setting replay made a stub");
        }
        assert!(book.listed(0).is_empty());
        assert!(book.archived().is_empty());
        assert!(book.locked().is_empty());
        assert!(book.snoozed(0).is_empty());
        assert_eq!(book.deleted_at(&chat), Some(100));
        assert!(book.take_dirty().chats.is_empty());
    }

    #[test]
    fn a_delete_for_a_chat_with_no_row_still_tombstones_it() {
        let mut book = ChatBook::default();
        let chat = id("a@s.whatsapp.net");
        // Deleted on the phone before this run listed it; the
        // setting replays that follow at connect make no stub.
        book.apply(ChatChange::Deleted(
            chat.clone(),
            CoveredAction {
                covered_until: Some(50),
                action_at: 100,
                full_sync: true,
            },
        ));
        assert_eq!(book.deleted_at(&chat), Some(100));
        assert!(book.take_dirty().deleted_chats.contains(&chat));
        book.apply(ChatChange::Muted(chat.clone(), Some(Mute::Forever)));
        assert!(book.get(&chat).is_none());
        // The same deletion replayed at the next connect
        // changes nothing and dirties nothing.
        book.apply(ChatChange::Deleted(
            chat.clone(),
            CoveredAction {
                covered_until: Some(50),
                action_at: 100,
                full_sync: true,
            },
        ));
        assert!(book.take_dirty().deleted_chats.is_empty());
    }

    #[test]
    fn activity_newer_than_the_delete_resurrects_and_clears_the_tombstone() {
        // A message: no newer than the deletion is its past
        // arriving late; newer is the chat come back, and
        // settings land on it again.
        let mut book = ChatBook::default();
        let chat = id("a@s.whatsapp.net");
        book.apply(ChatChange::Deleted(chat.clone(), CoveredAction::local(100)));
        book.apply(ChatChange::Message(
            chat.clone(),
            message("old", 100, false),
        ));
        assert!(book.get(&chat).is_none());
        book.apply(ChatChange::Message(
            chat.clone(),
            message("new", 101, false),
        ));
        assert_eq!(
            book.get(&chat)
                .and_then(|c| c.preview.as_ref())
                .map(|p| p.text.as_str()),
            Some("new")
        );
        assert_eq!(book.deleted_at(&chat), None);
        book.apply(ChatChange::Muted(chat.clone(), Some(Mute::Forever)));
        assert_eq!(book.get(&chat).and_then(|c| c.mute), Some(Mute::Forever));

        // A call: the call history re-files every kept call at
        // startup, so an old one must not resurrect the chat.
        let mut book = ChatBook::default();
        book.apply(ChatChange::Deleted(chat.clone(), CoveredAction::local(100)));
        let mut call = message("", 90, false);
        call.kind = ContentKind::MissedVoiceCall;
        call.id = Some("C1".into());
        book.apply(ChatChange::Call(chat.clone(), call.clone()));
        assert!(book.get(&chat).is_none());
        call.sent_at = 101;
        call.id = Some("C2".into());
        book.apply(ChatChange::Call(chat.clone(), call));
        // Resurrected, but a call never counts unread
        // (fix522/fix536), answered elsewhere or not.
        assert_eq!(book.get(&chat).map(|c| c.unread), Some(0));
        assert_eq!(book.deleted_at(&chat), None);

        // A history snapshot: the deleted chat's own history
        // replayed folds nowhere; one evidencing activity
        // after the deletion brings the chat back.
        let mut book = ChatBook::default();
        book.apply(ChatChange::Deleted(chat.clone(), CoveredAction::local(100)));
        book.apply(ChatChange::History(
            chat.clone(),
            HistoryChat {
                preview: Some(message("old", 90, false)),
                active_at: 90,
                pinned_at: Some(90),
                pinned_known: true,
                archived: true,
                ..HistoryChat::default()
            },
        ));
        assert!(book.get(&chat).is_none());
        book.apply(ChatChange::History(
            chat.clone(),
            HistoryChat {
                preview: Some(message("new", 101, false)),
                active_at: 101,
                ..HistoryChat::default()
            },
        ));
        assert!(book.get(&chat).is_some());
        assert_eq!(book.deleted_at(&chat), None);

        // A subject: a group made or remade after the
        // deletion stands; one learned no later does not.
        let mut book = ChatBook::default();
        let group = id("1@g.us");
        book.apply(ChatChange::Deleted(
            group.clone(),
            CoveredAction::local(100),
        ));
        book.apply(ChatChange::Subject(group.clone(), "Old".into(), 100));
        assert!(book.get(&group).is_none());
        book.apply(ChatChange::Subject(group.clone(), "New".into(), 101));
        assert_eq!(
            book.get(&group).and_then(|c| c.subject.as_deref()),
            Some("New")
        );
        assert_eq!(book.deleted_at(&group), None);
    }

    #[test]
    fn a_stale_delete_replay_does_not_redelete_a_resurrected_chat() {
        let mut book = ChatBook::default();
        let chat = id("a@s.whatsapp.net");
        book.apply(ChatChange::Message(chat.clone(), message("hi", 50, false)));
        book.apply(ChatChange::Deleted(chat.clone(), CoveredAction::local(100)));
        book.apply(ChatChange::Message(
            chat.clone(),
            message("back", 110, false),
        ));
        assert!(book.get(&chat).is_some());

        // The original deletion replayed at connect, and a
        // replay saying no time at all: neither deletes the
        // resurrected chat nor tombstones it again.
        for action in [
            CoveredAction {
                covered_until: Some(50),
                action_at: 100,
                full_sync: true,
            },
            CoveredAction {
                covered_until: None,
                action_at: 0,
                full_sync: true,
            },
        ] {
            book.apply(ChatChange::Deleted(chat.clone(), action));
            assert!(book.get(&chat).is_some());
            assert_eq!(book.deleted_at(&chat), None);
        }

        // A genuine delete after the resurrection still
        // deletes, and an older replay after it must not
        // lower the tombstone.
        book.apply(ChatChange::Deleted(chat.clone(), CoveredAction::local(120)));
        assert!(book.get(&chat).is_none());
        book.apply(ChatChange::Deleted(
            chat.clone(),
            CoveredAction {
                covered_until: Some(50),
                action_at: 100,
                full_sync: true,
            },
        ));
        assert_eq!(book.deleted_at(&chat), Some(120));
        book.apply(ChatChange::Message(
            chat.clone(),
            message("between", 115, false),
        ));
        assert!(book.get(&chat).is_none());
        book.apply(ChatChange::Message(
            chat.clone(),
            message("back again", 121, false),
        ));
        assert!(book.get(&chat).is_some());

        // A live delete over a future-dated latest message
        // still deletes, and the tombstone covers that
        // message: replayed, it does not resurrect the chat.
        let mut book = ChatBook::default();
        book.apply(ChatChange::Message(
            chat.clone(),
            message("future", 200, false),
        ));
        book.apply(ChatChange::Deleted(chat.clone(), CoveredAction::local(150)));
        assert!(book.get(&chat).is_none());
        assert_eq!(book.deleted_at(&chat), Some(200));
        book.apply(ChatChange::Message(
            chat.clone(),
            message("future", 200, false),
        ));
        assert!(book.get(&chat).is_none());
        book.apply(ChatChange::Message(
            chat.clone(),
            message("after", 201, false),
        ));
        assert!(book.get(&chat).is_some());
    }

    #[test]
    fn the_tombstone_sweeps_across_the_lid_phone_link() {
        let phone = id("5511999@s.whatsapp.net");
        let lid = id("123456@lid");

        // Deleted under the LID before the pairing was known:
        // linking sweeps the tombstone onto the number, so a
        // setting replay or old message under either address
        // is blocked, and newer activity under either brings
        // the chat back under the number.
        let mut book = ChatBook::default();
        book.apply(ChatChange::Deleted(lid.clone(), CoveredAction::local(100)));
        book.apply(ChatChange::SameChat(lid.clone(), phone.clone()));
        assert_eq!(book.deleted_at(&phone), Some(100));
        assert_eq!(book.deleted_at(&lid), None);
        book.apply(ChatChange::Muted(phone.clone(), Some(Mute::Forever)));
        book.apply(ChatChange::Message(lid.clone(), message("old", 90, false)));
        assert!(book.get(&phone).is_none());
        book.apply(ChatChange::Message(
            phone.clone(),
            message("new", 101, false),
        ));
        assert_eq!(book.get(&lid).map(|c| &c.id), Some(&phone));
        assert_eq!(book.deleted_at(&phone), None);

        // An old row filed under the number before the link
        // is judged against the LID's tombstone when they
        // merge, and goes; the tombstone stands on the number.
        let mut book = ChatBook::default();
        book.apply(ChatChange::Deleted(lid.clone(), CoveredAction::local(100)));
        book.apply(ChatChange::Message(
            phone.clone(),
            message("old", 90, false),
        ));
        assert!(book.get(&phone).is_some());
        book.apply(ChatChange::SameChat(lid.clone(), phone.clone()));
        assert!(book.get(&phone).is_none());
        assert_eq!(book.deleted_at(&phone), Some(100));

        // A row with activity newer than the deletion is the
        // chat come back under its other address: the merge
        // keeps it and clears the tombstone.
        let mut book = ChatBook::default();
        book.apply(ChatChange::Deleted(lid.clone(), CoveredAction::local(100)));
        book.apply(ChatChange::Message(
            phone.clone(),
            message("new", 110, false),
        ));
        book.apply(ChatChange::SameChat(lid, phone.clone()));
        assert!(book.get(&phone).is_some());
        assert_eq!(book.deleted_at(&phone), None);
    }

    #[test]
    fn heal_sweeps_the_tombstone_onto_the_survivor() {
        let phone = id("5511999@s.whatsapp.net");
        let lid = id("123456@lid");

        // The row heals from the LID onto the number, where a
        // tombstone newer than its activity stands: the row
        // goes and the tombstone stays on the survivor.
        let mut book = book_with(&[], &[("5511999@s.whatsapp.net", "123456@lid")]);
        let mut row = Chat::new(lid.clone());
        row.preview = Some(message("old", 50, false));
        row.active_at = 50;
        book.chats.insert(lid.clone(), row);
        book.deleted.insert(phone.clone(), 100);
        assert_eq!(book.heal_lid_rows(), [(lid.clone(), phone.clone())]);
        assert!(book.get(&phone).is_none());
        assert_eq!(book.deleted_at(&phone), Some(100));

        // Activity newer than the tombstone: the healed row
        // stands and the tombstone clears.
        let mut book = book_with(&[], &[("5511999@s.whatsapp.net", "123456@lid")]);
        let mut row = Chat::new(lid.clone());
        row.preview = Some(message("new", 110, false));
        row.active_at = 110;
        book.chats.insert(lid.clone(), row);
        book.deleted.insert(phone.clone(), 100);
        book.heal_lid_rows();
        assert!(book.get(&phone).is_some());
        assert_eq!(book.deleted_at(&phone), None);

        // No row at all: a tombstone under the LID moves onto
        // the number the alias resolves to, so a setting
        // replay addressed to the number is blocked.
        let mut book = book_with(&[], &[("123456@lid", "5511999@s.whatsapp.net")]);
        book.deleted.insert(lid.clone(), 100);
        book.heal_lid_rows();
        assert_eq!(book.deleted_at(&phone), Some(100));
        assert_eq!(book.deleted_at(&lid), None);
        book.apply(ChatChange::Muted(phone.clone(), Some(Mute::Forever)));
        assert!(book.get(&phone).is_none());
    }

    #[test]
    fn restore_drops_empty_stubs_and_reconciles_tombstones() {
        let stub_muted = {
            let mut chat = Chat::new(id("a@s.whatsapp.net"));
            chat.mute = Some(Mute::Forever);
            chat
        };
        let stub_pinned = {
            let mut chat = Chat::new(id("b@s.whatsapp.net"));
            chat.pinned_at = Some(90);
            chat
        };
        // Local-only state no replay can restore keeps its row.
        let locked = {
            let mut chat = Chat::new(id("c@s.whatsapp.net"));
            chat.locked = true;
            chat
        };
        // A row older than its tombstone goes; one newer
        // stands and clears it. A tombstone under the LID
        // answers the row under the number.
        let deleted_row = {
            let mut chat = Chat::new(id("d@s.whatsapp.net"));
            chat.preview = Some(message("old", 50, false));
            chat.active_at = 50;
            chat
        };
        let resurrected_row = {
            let mut chat = Chat::new(id("e@s.whatsapp.net"));
            chat.preview = Some(message("new", 110, false));
            chat.active_at = 110;
            chat
        };
        let aliased_row = {
            let mut chat = Chat::new(id("5511999@s.whatsapp.net"));
            chat.preview = Some(message("old", 50, false));
            chat.active_at = 50;
            chat
        };
        let mut book = ChatBook::restore(
            [
                stub_muted,
                stub_pinned,
                locked,
                deleted_row,
                resurrected_row,
                aliased_row,
            ],
            [(id("123456@lid"), id("5511999@s.whatsapp.net"))],
            [],
            [
                (id("d@s.whatsapp.net"), 100),
                (id("e@s.whatsapp.net"), 100),
                (id("123456@lid"), 100),
            ],
        );
        assert!(book.get(&id("a@s.whatsapp.net")).is_none());
        assert!(book.get(&id("b@s.whatsapp.net")).is_none());
        assert!(book.get(&id("c@s.whatsapp.net")).is_some());
        assert!(book.get(&id("d@s.whatsapp.net")).is_none());
        assert_eq!(book.deleted_at(&id("d@s.whatsapp.net")), Some(100));
        assert!(book.get(&id("e@s.whatsapp.net")).is_some());
        assert_eq!(book.deleted_at(&id("e@s.whatsapp.net")), None);
        assert!(book.get(&id("5511999@s.whatsapp.net")).is_none());
        assert_eq!(book.deleted_at(&id("5511999@s.whatsapp.net")), Some(100));
        assert_eq!(book.deleted_at(&id("123456@lid")), None);
        // Persistence is told to drop the stubs and the
        // deleted rows, clear the resurrected tombstone, and
        // move the aliased one onto the number.
        let dirty = book.take_dirty();
        for gone in [
            "a@s.whatsapp.net",
            "b@s.whatsapp.net",
            "d@s.whatsapp.net",
            "5511999@s.whatsapp.net",
        ] {
            assert!(dirty.chats.contains(&id(gone)), "{gone}");
        }
        assert!(dirty.deleted_chats.contains(&id("e@s.whatsapp.net")));
        assert!(dirty.deleted_chats.contains(&id("123456@lid")));
        assert!(dirty.deleted_chats.contains(&id("5511999@s.whatsapp.net")));
    }
}
