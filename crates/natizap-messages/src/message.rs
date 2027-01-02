use std::path::PathBuf;

use natizap_protocol::{
    ChatId, ContentKind, Extra, Forwarding, LinkPreview, Media, Quote, SealedVote,
};

/// How far a message this account sent has gone. Received messages are
/// always [`Delivery::Sent`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Delivery {
    /// WhatsApp did not accept it.
    Failed,
    /// Handed to WhatsApp from this computer, not yet accepted.
    Sending,
    /// Accepted by WhatsApp.
    Sent,
    /// Reached the recipient's phone.
    Delivered,
    /// Read (or played) by the recipient.
    Read,
}

impl Delivery {
    /// Every state, in order.
    pub(crate) const ALL: [Self; 5] = [
        Self::Failed,
        Self::Sending,
        Self::Sent,
        Self::Delivered,
        Self::Read,
    ];

    /// Stable name for storage.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Failed => "failed",
            Self::Sending => "sending",
            Self::Sent => "sent",
            Self::Delivered => "delivered",
            Self::Read => "read",
        }
    }

    /// The state stored as `name`.
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|delivery| delivery.name() == name)
    }
}

/// Where a photo, video or voice message that opens only once stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ViewOnce {
    /// Received and not opened yet: a click opens it, once.
    Sealed,
    /// Received and opened: its file is gone.
    Opened,
    /// Received as a bare stub: WhatsApp withheld the content from
    /// this device (web/UWP-class companions get no view-once
    /// ciphertext), so there is nothing here to open yet. A click
    /// asks the phone to resend it.
    OnPhone,
    /// Sent by this account; it never opens here, as on the phone.
    Sent,
}

impl ViewOnce {
    /// Every state.
    const ALL: [Self; 4] = [Self::Sealed, Self::Opened, Self::OnPhone, Self::Sent];

    /// Stable number for storage.
    pub(crate) fn code(self) -> u8 {
        match self {
            Self::Sealed => 1,
            Self::Opened => 2,
            Self::OnPhone => 3,
            Self::Sent => 4,
        }
    }

    /// The state stored as `code`.
    pub(crate) fn from_code(code: u8) -> Option<Self> {
        Self::ALL.into_iter().find(|state| state.code() == code)
    }
}

/// One message in a chat.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "sent from here, edited, deleted and starred are independent facts \
              WhatsApp keeps per message"
)]
pub(crate) struct Message {
    /// The chat address it was filed under.
    pub(crate) chat: ChatId,
    /// WhatsApp's id, or a local one while sending.
    pub(crate) id: String,
    /// Whether this account sent it.
    pub(crate) from_me: bool,
    /// Who sent it, in groups.
    pub(crate) sender: Option<ChatId>,
    /// The sender's self-chosen name, in groups.
    pub(crate) author: Option<String>,
    /// When it was sent, in Unix seconds.
    pub(crate) sent_at: i64,
    /// What it carries.
    pub(crate) kind: ContentKind,
    /// Text or caption.
    pub(crate) text: Option<String>,
    /// Changed after sending.
    pub(crate) edited: bool,
    /// Deleted for everyone.
    pub(crate) deleted: bool,
    /// Delivery state of messages sent from here.
    pub(crate) delivery: Delivery,
    /// The message this one replies to.
    pub(crate) quote: Option<Quote>,
    /// The attachment, if any.
    pub(crate) media: Option<Media>,
    /// Where the attachment was saved once downloaded.
    pub(crate) media_file: Option<PathBuf>,
    /// A still taken from a downloaded video, shown until it plays.
    pub(crate) media_poster: Option<PathBuf>,
    /// Starred by this account.
    pub(crate) starred: bool,
    /// Pinned for everyone until this Unix second, when pinned.
    pub(crate) pinned_until: Option<i64>,
    /// The sender's phone-number address, in groups where `sender` is a
    /// privacy-preserving LID that shows no number.
    pub(crate) sender_phone: Option<ChatId>,
    /// Shared contacts, or a poll.
    pub(crate) extra: Option<Extra>,
    /// Forwarded, and how often.
    pub(crate) forwarding: Option<Forwarding>,
    /// The preview of a link in the text, as the sender's phone made it.
    pub(crate) link: Option<LinkPreview>,
    /// The secret votes on a poll are sealed with.
    pub(crate) secret: Option<Vec<u8>>,
    /// The photo, video or voice message opens only once, and where it
    /// stands.
    pub(crate) view_once: Option<ViewOnce>,
    /// A note only this computer shows beside the bubble (fix263);
    /// never sent to WhatsApp or the other side.
    pub(crate) local_note: Option<String>,
    /// Sent on its own by choice (fix607): never folded into an
    /// album bubble here, however close the next picture stands.
    /// Only this computer knows; WhatsApp carries no such mark.
    pub(crate) separate: bool,
}

impl Message {
    /// Whether it stands pinned at Unix second `now`.
    pub(crate) fn is_pinned(&self, now: i64) -> bool {
        self.pinned_until.is_some_and(|until| until > now)
    }
}

/// A pin or unpin as the chat itself records it: the system entry
/// standing in the conversation where it happened, naming who did it
/// and the message it was done to, which a click goes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PinNotice {
    /// The message pinned or unpinned.
    pub(crate) message_id: String,
    /// When, in Unix seconds.
    pub(crate) at: i64,
    /// It was pinned (`true`) or unpinned.
    pub(crate) pinned: bool,
    /// This account did it.
    pub(crate) by_me: bool,
    /// Who did it, when their name is known and it was not this
    /// account.
    pub(crate) actor: Option<String>,
    /// When the message it names was sent, when that message is
    /// here: a click on the entry shows the chat back to it.
    pub(crate) target_sent_at: Option<i64>,
}

/// What a group change did, as the timeline says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NoteKind {
    /// The group was renamed.
    Subject,
    /// Its description was set, changed, or cleared.
    Description,
    /// A setting changed: who may edit, who may write, disappearing
    /// messages.
    Settings,
    /// People were added.
    Add,
    /// People were removed.
    Remove,
    /// People left of their own accord.
    Leave,
    /// People became admins.
    Promote,
    /// People stopped being admins.
    Demote,
    /// Someone joined through an invite link.
    Join,
    /// The group was made.
    Created,
    /// The group was deleted.
    Deleted,
}

impl NoteKind {
    /// Every kind, to read a stored one back.
    pub(crate) const ALL: [Self; 11] = [
        Self::Subject,
        Self::Description,
        Self::Settings,
        Self::Add,
        Self::Remove,
        Self::Leave,
        Self::Promote,
        Self::Demote,
        Self::Join,
        Self::Created,
        Self::Deleted,
    ];

    /// Stable name for storage.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Subject => "subject",
            Self::Description => "description",
            Self::Settings => "settings",
            Self::Add => "add",
            Self::Remove => "remove",
            Self::Leave => "leave",
            Self::Promote => "promote",
            Self::Demote => "demote",
            Self::Join => "join",
            Self::Created => "created",
            Self::Deleted => "deleted",
        }
    }

    /// The kind stored as `name`.
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }
}

/// A group change standing in its chat's timeline: who did what, when,
/// with the names already worked out, so it reads the same after a
/// contact is renamed as it did when it happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SystemNote {
    /// The chat it stands in.
    pub(crate) chat: ChatId,
    /// WhatsApp's id for the notification, so it is written once.
    pub(crate) id: String,
    /// When it happened, in Unix seconds.
    pub(crate) at: i64,
    /// What happened.
    pub(crate) kind: NoteKind,
    /// What the one who did it is called; `None` when the notification
    /// did not say.
    pub(crate) actor: Option<String>,
    /// This account did it.
    pub(crate) actor_is_me: bool,
    /// What the people it happened to are called, in the order
    /// WhatsApp named them.
    pub(crate) people: Vec<String>,
    /// This account is among them.
    pub(crate) people_are_me: bool,
    /// What it replaced: the name before a rename, the description
    /// before it was rewritten.
    pub(crate) old: Option<String>,
    /// What it set.
    pub(crate) new: Option<String>,
    /// Which setting changed, for [`NoteKind::Settings`].
    pub(crate) setting: Option<String>,
}

/// One fact learned about the messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MessageChange {
    /// A message arrived, was sent elsewhere, or came with a history sync.
    Received(Message),
    /// A message's text was edited.
    Edited {
        chat: ChatId,
        id: String,
        text: Option<String>,
    },
    /// A message was deleted for everyone.
    Deleted { chat: ChatId, id: String },
    /// A message was deleted from this account's devices only.
    Removed { chat: ChatId, id: String },
    /// This computer started sending a message under a local id.
    Sending(Message),
    /// WhatsApp accepted a message and gave it its real id; for a file,
    /// also where it now lives on WhatsApp's servers.
    Accepted {
        chat: ChatId,
        local_id: String,
        id: String,
        media: Option<Media>,
        /// A poll's secret, chosen as it was sent.
        secret: Option<Vec<u8>>,
    },
    /// WhatsApp did not accept a message.
    Rejected { chat: ChatId, local_id: String },
    /// The server nacked a message stanza it had taken from this
    /// computer: the send itself answered Ok (it returns when the
    /// stanza is written, before the server's ack), so without this
    /// the bubble stood sent and the message simply never arrived,
    /// group stanzas with mixed LID/phone addressing above all.
    /// `id` is the real id; the nack can land before acceptance
    /// renames the local row onto it, so the store remembers it.
    Nacked {
        chat: ChatId,
        id: String,
        code: String,
    },
    /// Messages this account sent got further. Receipts can name the chat by
    /// a different address than the message was filed under, so they match
    /// by id alone; ids are unique.
    Progressed {
        /// The chat the receipt names: filing matches by id
        /// alone, but only this chat's seat refreshes — without
        /// it every group receipt refreshed every open chat.
        chat: ChatId,
        ids: Vec<String>,
        delivery: Delivery,
        /// Whose phone said so.
        by: ChatId,
        /// When, in Unix seconds.
        at: i64,
    },
    /// A message's attachment was downloaded to `file`, from `direct_path`
    /// when its sender's phone had to upload it again. Matched by id.
    MediaSaved {
        message_id: String,
        file: PathBuf,
        direct_path: Option<String>,
    },
    /// A still of a message's video was saved to `file`. Matched by id.
    PosterSaved { message_id: String, file: PathBuf },
    /// A downloaded file was renamed on disk (fix262): every row
    /// pointing at `old_file` — forwards share one file — now
    /// points at `new_file` and shows `name`. In hashed storage
    /// old and new are the same hidden path and only the shown /
    /// exported name changes.
    MediaRenamed {
        old_file: PathBuf,
        new_file: PathBuf,
        name: String,
    },
    /// Someone pinned a message for everyone until `until` (Unix seconds),
    /// or unpinned it (`None`), at `at`. Matched by id; `chat` is where
    /// the system entry for it stands, `actor` who did it when their
    /// name is known and it was not this account.
    Pinned {
        chat: ChatId,
        message_id: String,
        until: Option<i64>,
        at: i64,
        by_me: bool,
        actor: Option<String>,
    },
    /// This account starred or unstarred a message, here or on another
    /// device. Matched by id.
    Starred { message_id: String, starred: bool },
    /// The local note beside a file bubble was added, edited or
    /// deleted (`None`) here (fix263). Matched by id; never sent.
    LocalNote {
        message_id: String,
        note: Option<String>,
    },
    /// Someone reacted to a message, or took their reaction back (`None`).
    /// `reactor` is `None` for this account. Matched by message id alone.
    Reacted {
        chat: ChatId,
        message_id: String,
        reactor: Option<ChatId>,
        emoji: Option<String>,
    },
    /// Someone voted on a poll, replacing their earlier vote; no options
    /// take it back. `voter` is `None` for this account. Matched by poll id
    /// alone; a vote older than the one kept is ignored.
    Voted {
        poll_id: String,
        voter: Option<ChatId>,
        options: Vec<String>,
        /// When it was cast, in Unix milliseconds.
        cast_at: i64,
    },
    /// The user cleared or deleted the chat: its messages go, starred ones
    /// aside when `keep_starred`.
    Forgotten { chat: ChatId, keep_starred: bool },
    /// A vote arrived still sealed; it is opened with its poll's secret
    /// before it is kept.
    VoteArrived(SealedVote),
    /// A view-once message was opened here and closed: it cannot be opened
    /// again. Matched by id.
    OpenedOnce { message_id: String },
    /// A downloaded attachment's file was deleted from this computer
    /// (the storage page): every recorded path to it is cleared, so
    /// its messages show as not downloaded and can be fetched again.
    /// Matched by the file's path, which forwards share.
    MediaForgotten { file: PathBuf },
    /// An attachment is gone for good: the sender's phone no longer
    /// has it, or the hosts refused it after a re-upload ask and
    /// the spaced retries ran out. Remembered in the store, so no
    /// scan, refresh or restart asks again. Matched by id.
    MediaGone { message_id: String },
    /// An attachment rests until `next_at` (Unix seconds) after
    /// `attempts` failed tries: a refusal, a re-upload timeout or
    /// being offline backs off instead of looping, and the rest
    /// survives a restart. Matched by id.
    MediaRest {
        message_id: String,
        attempts: u32,
        next_at: i64,
    },
}

/// One reaction on a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reaction {
    pub(crate) emoji: String,
    /// Whether this account reacted.
    pub(crate) mine: bool,
}

impl MessageChange {
    /// The chat address the change concerns, when it names one.
    pub(crate) fn chat(&self) -> Option<&ChatId> {
        match self {
            Self::Received(message) | Self::Sending(message) => Some(&message.chat),
            Self::Edited { chat, .. }
            | Self::Deleted { chat, .. }
            | Self::Removed { chat, .. }
            | Self::Accepted { chat, .. }
            | Self::Rejected { chat, .. }
            | Self::Nacked { chat, .. }
            | Self::Reacted { chat, .. }
            | Self::Pinned { chat, .. }
            | Self::Forgotten { chat, .. }
            | Self::Progressed { chat, .. } => Some(chat),
            Self::MediaSaved { .. }
            | Self::PosterSaved { .. }
            | Self::MediaRenamed { .. }
            | Self::Starred { .. }
            | Self::LocalNote { .. }
            | Self::Voted { .. }
            | Self::VoteArrived(_)
            | Self::OpenedOnce { .. }
            | Self::MediaForgotten { .. }
            | Self::MediaGone { .. }
            | Self::MediaRest { .. } => None,
        }
    }
}
