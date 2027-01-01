use std::path::PathBuf;
use std::sync::Arc;

use gpui::{App, Context, EventEmitter, Task};
use gpui_tokio::{JoinError, Tokio};
use whatsapp_rust::prelude::wa;
use whatsapp_rust::prelude::*;
use whatsapp_rust::wacore::store::DevicePropsOverride;

use whatsapp_rust::sync_task::MajorSyncTask;
use whatsapp_rust::wacore::appstate::patch_decode::WAPatchName;

use crate::ChatId;
use crate::ContentKind;
use crate::actions::{
    self, ActionError, Anchor, Connection, Disappearing, PinFor, Reply, Sent, Unread,
};
use whatsapp_rust::wacore::appstate::hash::HashState;

use crate::answer::{self, Answer};
use crate::content::Extra;
use crate::fanout::Fanout;
use crate::group::{self, GroupInfo, JoinOutcome};
use crate::live_call::AnsweredHere;
use crate::media::{self, Media, MediaOrigin, Received};
use crate::outgoing::{self, Forward, Outgoing, SentMedia};
use crate::profile::{self, Profile};
use crate::stickers::{self, Sticker};

/// Name shown on the phone under "Linked devices". Sent in the
/// device props at pairing, so a link made before the rename
/// keeps showing the old name until the account is relinked.
const DEVICE_NAME: &str = "YAYAChats";

/// Why the protocol client could not start.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    /// The local key store could not be opened.
    #[error("could not open the local store at {path}")]
    Store {
        /// Location of the store on disk.
        path: PathBuf,
        /// Underlying storage error.
        #[source]
        source: whatsapp_rust::store::error::StoreError,
    },
    /// The protocol client could not be built.
    #[error("could not start the WhatsApp client")]
    Client(#[source] whatsapp_rust::bot::BotBuilderError),
}

/// The WhatsApp client, running as a linked device.
///
/// Create it with [`Protocol::new`] inside `cx.new`. Features receive protocol
/// events through [`Protocol::subscribe`] and learn about start failures by
/// subscribing to the entity's [`StartError`] events. Dropping it stops the
/// client.
pub struct Protocol {
    store_path: PathBuf,
    fanout: Fanout,
    pub(crate) connection: Connection,
    /// Calls answered on this device, for the followers of calls to know.
    pub(crate) answered: AnsweredHere,
    client: Task<()>,
    /// The phone unlinked this device, so the stored keys are dead.
    unlinked: bool,
    _tasks: [Task<()>; 2],
}

impl EventEmitter<Arc<StartError>> for Protocol {}

impl std::fmt::Debug for Protocol {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Protocol")
            .field("store_path", &self.store_path)
            .finish_non_exhaustive()
    }
}

impl Protocol {
    /// Starts a client whose keys live in the SQLite database at
    /// `store_path`.
    ///
    /// The client connects once the current app update finishes, so features
    /// set up alongside it receive every event from the first one.
    /// Requires `gpui_tokio::init` to have been called.
    pub fn new(store_path: PathBuf, cx: &mut Context<Self>) -> Self {
        let fanout = Fanout::default();
        let connection = Connection::default();
        let client = start(
            store_path.clone(),
            fanout.clone(),
            connection.clone(),
            Keys::Keep,
            cx,
        );
        let unlinks = fanout.subscribe(EventInterest::of(&[EventKind::LoggedOut]));
        let unlinks = cx.spawn(async move |this, cx| {
            while unlinks.recv().await.is_ok() {
                if this
                    .update(cx, |protocol, _| protocol.unlinked = true)
                    .is_err()
                {
                    break;
                }
            }
        });
        let connects = fanout.subscribe(EventInterest::of(&[EventKind::Connected]));
        let catch_up = cx.spawn(async move |this, cx| {
            // Once per launch: what arrived while natizap could not keep it,
            // e.g. stars from before it read them, is otherwise never sent
            // again.
            if connects.recv().await.is_ok() {
                let refreshing = this.update(cx, |protocol, cx| {
                    protocol.connection.run(cx, |client| async move {
                        refresh_account_state(&client).await;
                        Ok(())
                    })
                });
                if let Ok(refreshing) = refreshing
                    && let Err(error) = refreshing.await
                {
                    tracing::debug!(%error, "account state not refreshed");
                }
            }
        });
        Self {
            store_path,
            fanout,
            connection,
            answered: AnsweredHere::default(),
            client,
            unlinked: false,
            _tasks: [unlinks, catch_up],
        }
    }

    /// Delivers every future event of the given kinds, in order, until the
    /// receiver is dropped. Subscriptions survive [`Protocol::restart`].
    #[must_use]
    pub fn subscribe(&self, kinds: &[EventKind]) -> async_channel::Receiver<Arc<Event>> {
        self.fanout.subscribe(EventInterest::of(kinds))
    }

    /// Stops the client and connects again from scratch, e.g. to get fresh
    /// pairing QR codes after the previous ones expired. After the phone
    /// unlinked this device, the old keys are discarded so a new link starts.
    pub fn restart(&mut self, cx: &mut Context<Self>) {
        let keys = if std::mem::take(&mut self.unlinked) {
            Keys::Discard
        } else {
            Keys::Keep
        };
        // Replacing the task drops, and so stops, the running client.
        self.client = start(
            self.store_path.clone(),
            self.fanout.clone(),
            self.connection.clone(),
            keys,
            cx,
        );
    }

    /// Whether a client is connected right now, for send diagnostics:
    /// a send started while this is false fails offline at once.
    #[must_use]
    pub fn connected(&self) -> bool {
        self.connection.is_set()
    }

    /// Asks WhatsApp for an eight-character pairing code for
    /// `phone_number` (country code and digits, no plus sign), as
    /// "Link with phone number instead" does on WhatsApp Web. The
    /// code also arrives as an `Event::PairingCode`; a failure as
    /// `Event::PairingCodeError`. QR pairing keeps running beside
    /// it, and whichever the phone completes first links.
    pub fn pair_with_phone_number(
        &self,
        phone_number: String,
        cx: &App,
    ) -> Task<Result<String, ActionError>> {
        self.connection.run(cx, move |client| async move {
            // A standing code would strand the phone between two
            // codes, and WhatsApp refuses a second while one
            // stands; withdraw any before asking for the next.
            client.cancel_pair_code().await;
            client
                .pair_with_code(whatsapp_rust::pair_code::PairCodeOptions {
                    phone_number,
                    ..Default::default()
                })
                .await
                .map_err(|error| ActionError::refused(&error))
        })
    }

    /// Withdraws a pairing code asked for with
    /// [`Self::pair_with_phone_number`], so a new one may be asked
    /// for at once instead of waiting out the old code.
    pub fn cancel_phone_pairing(&self, cx: &App) -> Task<Result<(), ActionError>> {
        self.connection.run(cx, |client| async move {
            client.cancel_pair_code().await;
            Ok(())
        })
    }

    /// Sends a text message to `chat`, optionally replying to another.
    /// `mentions` are the people its `@` and digits name, so their phones
    /// show their names and tell them.
    pub fn send_text(
        &self,
        chat: &ChatId,
        text: String,
        reply: Option<Reply>,
        mentions: &[ChatId],
        mention_all: bool,
        cx: &App,
    ) -> Task<Result<Sent, ActionError>> {
        let to = match actions::jid(chat) {
            Ok(to) => to,
            Err(error) => return Task::ready(Err(error)),
        };
        let mentions = mentions
            .iter()
            .map(|chat| chat.as_str().to_owned())
            .collect();
        self.connection.run(cx, move |client| {
            actions::send_text(client, to, text, reply, mentions, mention_all)
        })
    }

    /// Taps `answer`, a quick-reply button labelled `label` on `offered`,
    /// a business's message in `chat`.
    pub fn send_answer(
        &self,
        chat: &ChatId,
        label: String,
        answer: Answer,
        offered: Reply,
        cx: &App,
    ) -> Task<Result<Sent, ActionError>> {
        let to = match actions::jid(chat) {
            Ok(to) => to,
            Err(error) => return Task::ready(Err(error)),
        };
        self.connection.run(cx, move |client| {
            answer::send(client, to, label, answer, offered)
        })
    }

    /// Sends shared contacts or a poll to `chat`.
    pub fn send_extra(
        &self,
        chat: &ChatId,
        extra: Extra,
        cx: &App,
    ) -> Task<Result<Sent, ActionError>> {
        let to = match actions::jid(chat) {
            Ok(to) => to,
            Err(error) => return Task::ready(Err(error)),
        };
        self.connection
            .run(cx, move |client| actions::send_extra(client, to, extra))
    }

    /// Uploads `outgoing` and sends it to `chat`, optionally replying to
    /// another message.
    pub fn send_media(
        &self,
        chat: &ChatId,
        outgoing: Outgoing,
        reply: Option<Reply>,
        cx: &App,
    ) -> Task<Result<SentMedia, ActionError>> {
        let to = match actions::jid(chat) {
            Ok(to) => to,
            Err(error) => return Task::ready(Err(error)),
        };
        self.connection.run(cx, move |client| {
            outgoing::send(client, to, outgoing, reply)
        })
    }

    /// Deletes a message in `chat` for everyone: this account's own, or
    /// another member's where this account is a group admin (fix353b).
    /// `from_me` says this account wrote it; `sender` wrote it otherwise,
    /// in groups (`None` in one-to-one chats).
    pub fn delete_for_everyone(
        &self,
        chat: &ChatId,
        message_id: String,
        from_me: bool,
        sender: Option<&ChatId>,
        cx: &App,
    ) -> Task<Result<(), ActionError>> {
        let (chat, sender) = match (actions::jid(chat), sender.map(actions::jid).transpose()) {
            (Ok(chat), Ok(sender)) => (chat, sender),
            (Err(error), _) | (_, Err(error)) => return Task::ready(Err(error)),
        };
        self.connection.run(cx, move |client| {
            actions::delete_for_everyone(client, chat, message_id, sender, from_me)
        })
    }

    /// Deletes a message in `chat` from this account's devices only, as the
    /// phone's "delete for me". `from_me` says this account wrote it;
    /// `sender` wrote it otherwise, in groups (`None` in one-to-one chats).
    pub fn delete_for_me(
        &self,
        chat: &ChatId,
        message_id: String,
        from_me: bool,
        sender: Option<&ChatId>,
        cx: &App,
    ) -> Task<Result<(), ActionError>> {
        let (chat, sender) = match (actions::jid(chat), sender.map(actions::jid).transpose()) {
            (Ok(chat), Ok(sender)) => (chat, sender),
            (Err(error), _) | (_, Err(error)) => return Task::ready(Err(error)),
        };
        self.connection.run(cx, move |client| {
            actions::delete_for_me(client, chat, message_id, sender, from_me)
        })
    }

    /// Sends `forward` to `chat`, marked as forwarded. `file` is
    /// this computer's copy of its media, when it is here; the
    /// file goes up again from it (see `outgoing::forward`).
    pub fn forward(
        &self,
        chat: &ChatId,
        forward: Forward,
        file: Option<PathBuf>,
        cx: &App,
    ) -> Task<Result<Sent, ActionError>> {
        let to = match actions::jid(chat) {
            Ok(to) => to,
            Err(error) => return Task::ready(Err(error)),
        };
        self.connection.run(cx, move |client| async move {
            let id = outgoing::forward(client, to, forward, file).await?;
            Ok(Sent {
                id,
                secret: None,
                note: None,
            })
        })
    }

    /// The account's favorite stickers, as its other devices keep them.
    pub fn favorite_stickers(&self, cx: &App) -> Task<Result<Vec<Sticker>, ActionError>> {
        self.connection.run(cx, stickers::favorites)
    }

    /// Keeps `sticker` among the favorites, or takes it out, on all of
    /// this account's devices.
    pub fn set_favorite_sticker(
        &self,
        sticker: Sticker,
        favorite: bool,
        cx: &App,
    ) -> Task<Result<(), ActionError>> {
        self.connection.run(cx, move |client| {
            stickers::set_favorite(client, sticker, favorite)
        })
    }

    /// Sends `sticker` to `chat`. A sticker whose link expired goes up
    /// again from `file`, so the answer says where it now lives.
    pub fn send_sticker(
        &self,
        chat: &ChatId,
        sticker: Sticker,
        file: Option<PathBuf>,
        cx: &App,
    ) -> Task<Result<SentMedia, ActionError>> {
        let to = match actions::jid(chat) {
            Ok(to) => to,
            Err(error) => return Task::ready(Err(error)),
        };
        self.connection
            .run(cx, move |client| stickers::send(client, to, sticker, file))
    }

    /// Sends the GIF `media` to `chat`. One whose link expired goes up
    /// again from `file`, so the answer says where it now lives.
    pub fn send_gif(
        &self,
        chat: &ChatId,
        media: Media,
        file: Option<PathBuf>,
        cx: &App,
    ) -> Task<Result<SentMedia, ActionError>> {
        let to = match actions::jid(chat) {
            Ok(to) => to,
            Err(error) => return Task::ready(Err(error)),
        };
        let media = Media { gif: true, ..media };
        self.connection.run(cx, move |client| {
            outgoing::send_again(client, to, ContentKind::Video, media, file)
        })
    }

    /// Mutes `chat` for as long as `mute` says, or unmutes it with
    /// `None`, on all of this account's devices.
    pub fn mute(
        &self,
        chat: &ChatId,
        mute: Option<actions::MuteFor>,
        cx: &App,
    ) -> Task<Result<(), ActionError>> {
        let jid = match actions::jid(chat) {
            Ok(jid) => jid,
            Err(error) => return Task::ready(Err(error)),
        };
        self.connection
            .run(cx, move |client| actions::mute(client, jid, mute))
    }

    /// Makes new messages in `chat` disappear after `timer`, or stops it.
    pub fn set_disappearing(
        &self,
        chat: &ChatId,
        timer: Option<Disappearing>,
        cx: &App,
    ) -> Task<Result<(), ActionError>> {
        let jid = match actions::jid(chat) {
            Ok(jid) => jid,
            Err(error) => return Task::ready(Err(error)),
        };
        self.connection.run(cx, move |client| {
            actions::set_disappearing(client, jid, timer)
        })
    }

    /// Pins a message in `chat` for everyone for `pin`, or unpins it when
    /// `pin` is `None`. `from_me` says this account wrote it; `sender` wrote
    /// it otherwise, in groups (`None` in one-to-one chats).
    pub fn pin(
        &self,
        chat: &ChatId,
        message_id: String,
        from_me: bool,
        sender: Option<&ChatId>,
        pin: Option<PinFor>,
        cx: &App,
    ) -> Task<Result<(), ActionError>> {
        let (chat, sender) = match (actions::jid(chat), sender.map(actions::jid).transpose()) {
            (Ok(chat), Ok(sender)) => (chat, sender),
            (Err(error), _) | (_, Err(error)) => return Task::ready(Err(error)),
        };
        self.connection.run(cx, move |client| {
            actions::pin(client, chat, message_id, sender, from_me, pin)
        })
    }

    /// Stars or unstars a message in `chat` on all of this account's
    /// devices. `from_me` says this account wrote it; `sender` wrote it
    /// otherwise, in groups (`None` in one-to-one chats).
    pub fn star(
        &self,
        chat: &ChatId,
        message_id: String,
        from_me: bool,
        sender: Option<&ChatId>,
        starred: bool,
        cx: &App,
    ) -> Task<Result<(), ActionError>> {
        let (chat, sender) = match (actions::jid(chat), sender.map(actions::jid).transpose()) {
            (Ok(chat), Ok(sender)) => (chat, sender),
            (Err(error), _) | (_, Err(error)) => return Task::ready(Err(error)),
        };
        self.connection.run(cx, move |client| {
            actions::star(client, chat, message_id, sender, from_me, starred)
        })
    }

    /// Reacts to a message in `chat` with `emoji`, or removes this account's
    /// reaction when `emoji` is `None`. `sender` is who wrote the message;
    /// `None` for this account's own.
    pub fn react(
        &self,
        chat: &ChatId,
        message_id: String,
        sender: Option<ChatId>,
        emoji: Option<String>,
        cx: &App,
    ) -> Task<Result<(), ActionError>> {
        let chat = match actions::jid(chat) {
            Ok(chat) => chat,
            Err(error) => return Task::ready(Err(error)),
        };
        self.connection.run(cx, move |client| {
            actions::react(client, chat, message_id, sender, emoji)
        })
    }

    /// Who runs group `chat` and who may write in it.
    pub fn group_info(&self, chat: &ChatId, cx: &App) -> Task<Result<GroupInfo, ActionError>> {
        let jid = match actions::jid(chat) {
            Ok(jid) => jid,
            Err(error) => return Task::ready(Err(error)),
        };
        self.connection
            .run(cx, move |client| group::info(client, jid))
    }

    /// Joins the group a private invitation names (fix445): WhatsApp's
    /// V4 invite, which the inviter's own address joins with, or a plain
    /// invite code when the invitation names no group. Not
    /// `join_group_by_invite`: fix441's link join took that name.
    pub fn join_group_by_private_invite(
        &self,
        group: Option<&ChatId>,
        code: String,
        expiration: Option<i64>,
        inviter: &ChatId,
        cx: &App,
    ) -> Task<Result<JoinOutcome, ActionError>> {
        let group = match group.map(actions::jid).transpose() {
            Ok(group) => group,
            Err(error) => return Task::ready(Err(error)),
        };
        let inviter = match actions::jid(inviter) {
            Ok(inviter) => inviter,
            Err(error) => return Task::ready(Err(error)),
        };
        self.connection.run(cx, move |client| {
            group::join_by_invite(client, group, code, expiration, inviter)
        })
    }

    /// Downloads the profile picture of `chat`, a person or a group, small
    /// for avatars or `full` size: `None` when it has none or hides it from
    /// this account.
    pub fn profile_picture(
        &self,
        chat: &ChatId,
        full: bool,
        cx: &App,
    ) -> Task<Result<Option<Vec<u8>>, ActionError>> {
        let jid = match actions::jid(chat) {
            Ok(jid) => jid,
            Err(error) => return Task::ready(Err(error)),
        };
        self.connection
            .run(cx, move |client| profile::picture(client, jid, full))
    }

    /// Asks to hear when `chat`'s person comes online, leaves, types or
    /// records, as presence and chat presence events. WhatsApp only tells
    /// devices that are online themselves, so this one says it is.
    pub fn watch_presence(&self, chat: &ChatId, cx: &App) -> Task<Result<(), ActionError>> {
        let jid = match actions::jid(chat) {
            Ok(jid) => jid,
            Err(error) => return Task::ready(Err(error)),
        };
        self.connection.run(cx, move |client| async move {
            let rejected = |error: &dyn std::fmt::Display| ActionError::Rejected(error.to_string());
            client
                .presence()
                .set_available()
                .await
                .map_err(|error| rejected(&error))?;
            client
                .presence()
                .subscribe(jid)
                .await
                .map_err(|error| rejected(&error))
        })
    }

    /// Whether `chat` is this account's own, where people message
    /// themselves. Unknown, so `false`, until the device is linked.
    #[must_use]
    pub fn is_own(&self, chat: &ChatId) -> bool {
        self.connection
            .client()
            .is_ok_and(|client| actions::own_addresses(&client).contains(chat))
    }

    /// What `chat`'s profile shows: their about line, and a business's
    /// public details.
    pub fn profile(&self, chat: &ChatId, cx: &App) -> Task<Result<Profile, ActionError>> {
        let jid = match actions::jid(chat) {
            Ok(jid) => jid,
            Err(error) => return Task::ready(Err(error)),
        };
        self.connection
            .run(cx, move |client| profile::profile(client, jid))
    }

    /// The LID/phone-number pair behind each of `chats`, where
    /// WhatsApp discloses one: the pairing a saved contact's name
    /// and chat need to meet when they arrived under different
    /// addresses.
    pub fn lid_pairs(
        &self,
        chats: &[ChatId],
        cx: &App,
    ) -> Task<Result<crate::LidPairs, ActionError>> {
        let mut jids = Vec::with_capacity(chats.len());
        for chat in chats {
            match actions::jid(chat) {
                Ok(jid) => jids.push(jid),
                Err(error) => return Task::ready(Err(error)),
            }
        }
        self.connection
            .run(cx, move |client| profile::lid_pairs(client, jids))
    }

    /// Asks the phone to send again the `count` messages of `chat` sent
    /// before `before`. They arrive as an on-demand history sync
    /// chunk carrying this ask's session id; the fanout admits
    /// that chunk and drops any on-demand chunk no ask here
    /// stands behind, before anyone decodes it.
    pub fn resend_history(
        &self,
        chat: &ChatId,
        before: &Anchor,
        count: u8,
        cx: &App,
    ) -> Task<Result<(), ActionError>> {
        let jid = match actions::jid(chat) {
            Ok(jid) => jid,
            Err(error) => return Task::ready(Err(error)),
        };
        let before = before.clone();
        let fanout = self.fanout.clone();
        self.connection.run(cx, move |client| async move {
            // The session id is chosen and registered before
            // the ask goes out, so its answer is expected from
            // the moment it could arrive.
            let session = client.generate_message_id();
            fanout.expect_history(session.as_str().to_owned());
            let asked = client
                .fetch_message_history_with_id(
                    &jid,
                    &before.id,
                    before.from_me,
                    before.sent_at.saturating_mul(1000),
                    i32::from(count),
                    &session,
                )
                .await;
            if asked.is_err() {
                fanout.forget_history(session.as_str());
            }
            asked.map_err(|error| ActionError::Rejected(error.to_string()))
        })
    }

    /// Asks the phone for a full history sync starting at
    /// `from` (Unix seconds) covering `days` days
    /// (fix567b: today sync passes local midnight and 1).
    /// The shared history arrives as ordinary history-sync
    /// chunks; the session id is registered with the fanout
    /// first, as for a page ask, so an on-demand chunk
    /// answering it is admitted and any other is dropped.
    pub fn full_history_sync(
        &self,
        from: i64,
        days: u32,
        cx: &App,
    ) -> Task<Result<(), ActionError>> {
        let fanout = self.fanout.clone();
        self.connection.run(cx, move |client| async move {
            let session = client.generate_message_id();
            // fix568: multi-chunk session, not a one-chunk
            // page ask.
            fanout.expect_full_history(session.as_str().to_owned());
            let asked = client
                .request_full_history_sync_with_id(
                    Some(from.max(0) as u64),
                    Some(days),
                    &session,
                )
                .await;
            if asked.is_err() {
                fanout.forget_history(session.as_str());
            }
            asked.map_err(|error| ActionError::Rejected(error.to_string()))
        })
    }

    /// Downloads `media` after its link expired, asking the phone that
    /// sent `origin` to upload it again. Returns the file and where it now
    /// lives on WhatsApp's servers.
    pub fn recover(
        &self,
        kind: ContentKind,
        media: Media,
        origin: MediaOrigin,
        cx: &App,
    ) -> Task<Result<(Vec<u8>, Media), ActionError>> {
        self.connection.run(cx, move |client| {
            media::recover(client, kind, media, origin)
        })
    }

    /// Downloads and decrypts `media`, which a message of `kind` carried.
    pub fn download(
        &self,
        kind: ContentKind,
        media: Media,
        cx: &App,
    ) -> Task<Result<Vec<u8>, ActionError>> {
        self.connection
            .run(cx, move |client| media::download(client, kind, media))
    }

    /// Downloads `media` as [`Protocol::download`] does, telling
    /// `received` how much arrived as it comes, for a progress bar.
    pub fn download_tracked(
        &self,
        kind: ContentKind,
        media: Media,
        received: Received,
        cx: &App,
    ) -> Task<Result<Vec<u8>, ActionError>> {
        self.connection.run(cx, move |client| {
            media::download_tracked(client, kind, media, received)
        })
    }

    /// Tells WhatsApp, and so the user's other devices, that `messages` in
    /// `chat` were read.
    pub fn mark_read(
        &self,
        chat: &ChatId,
        messages: Vec<Unread>,
        cx: &App,
    ) -> Task<Result<(), ActionError>> {
        let chat = match actions::jid(chat) {
            Ok(chat) => chat,
            Err(error) => return Task::ready(Err(error)),
        };
        self.connection
            .run(cx, move |client| actions::mark_read(client, chat, messages))
    }

    /// Asks the account's phone to resend the content of the message
    /// `id` in `chat` (written by `sender` in a group, at `sent_at`),
    /// for a view-once message WhatsApp fanned out to this device as
    /// a bare stub. The phone may still refuse view-once content;
    /// when it answers, the content arrives as an ordinary message
    /// event and overwrites the stub.
    pub fn request_placeholder(
        &self,
        chat: &ChatId,
        id: String,
        sender: Option<ChatId>,
        sent_at: i64,
        kind: ContentKind,
        cx: &App,
    ) -> Task<Result<(), ActionError>> {
        let chat = match actions::jid(chat) {
            Ok(chat) => chat,
            Err(error) => return Task::ready(Err(error)),
        };
        let sender = match sender.as_ref().map(actions::jid).transpose() {
            Ok(sender) => sender,
            Err(error) => return Task::ready(Err(error)),
        };
        self.connection.run(cx, move |client| {
            actions::request_placeholder(client, chat, id, sender, sent_at, kind)
        })
    }
}

/// What to do with the stored keys when starting a client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Keys {
    Keep,
    /// WhatsApp revoked them; reusing them would fail every connection.
    Discard,
}

/// Runs the client on Tokio, starting on the next app tick; start failures
/// are emitted on the entity.
fn start(
    store_path: PathBuf,
    fanout: Fanout,
    connection: Connection,
    keys: Keys,
    cx: &mut Context<Protocol>,
) -> Task<()> {
    cx.spawn(async move |this, cx| {
        let client: Task<Result<Result<(), StartError>, JoinError>> =
            Tokio::spawn(cx, run(store_path, fanout, connection, keys));
        let error = match client.await {
            Ok(Ok(())) => return,
            Ok(Err(error)) => error,
            Err(join_error) => {
                // Only a panic in the client ends up here; cancellation drops
                // this task along with the client.
                tracing::error!(%join_error, "protocol client crashed");
                return;
            }
        };
        tracing::error!(%error, "protocol client failed to start");
        let _ = this.update(cx, |_, cx| cx.emit(Arc::new(error)));
    })
}

/// This build's version as device props, from the workspace
/// version (1.0.5 -> primary 1, secondary 0, tertiary 5).
fn app_version() -> wa::device_props::AppVersion {
    let mut parts = env!("CARGO_PKG_VERSION")
        .split('.')
        .map(|part| part.parse::<u32>().unwrap_or(0));
    let mut version = wa::device_props::AppVersion::default();
    version.primary = Some(parts.next().unwrap_or(0));
    version.secondary = Some(parts.next().unwrap_or(0));
    version.tertiary = Some(parts.next().unwrap_or(0));
    version
}

async fn run(
    store_path: PathBuf,
    fanout: Fanout,
    connection: Connection,
    keys: Keys,
) -> Result<(), StartError> {
    if keys == Keys::Discard {
        discard_store(&store_path).await;
    }
    let store = SqliteStore::open(&store_path.to_string_lossy())
        .await
        .map_err(|source| StartError::Store {
            path: store_path,
            source,
        })?;

    // Device props like zapfast (fix350): OS name, app version,
    // platform DESKTOP. Until now only the OS was overridden and
    // platform stood UNKNOWN with no version, which zapfast --
    // whose adds work -- never sends; if the add unlinks were
    // the server weighing device class, this is the difference.
    // DESKTOP is web-class, not the Android-class pairing this
    // fork once added for view-once, which made WhatsApp answer
    // the channels MEX queries in Argo binary nothing here can
    // decode. Whether DESKTOP also flips Channels to Argo is
    // unproven: after the relink this needs, check Channels
    // first; if they empty, drop with_platform_type and relink
    // again. Props travel at pairing only: unlink + relink,
    // media folder preselected as usual, nothing deleted.
    let bot = Bot::builder()
        .with_backend(store)
        .with_device_props(
            DevicePropsOverride::new()
                .with_os(DEVICE_NAME)
                .with_version(app_version())
                .with_platform_type(wa::device_props::PlatformType::DESKTOP),
        )
        .with_event_handler(fanout)
        .build()
        .await
        .map_err(StartError::Client)?;

    connection.set(Some(bot.client()));
    // Raw stanzas are what tells which chat the account read on its other
    // devices (see `read_elsewhere`); the client forwards them while held.
    let _raw_nodes = bot.client().acquire_raw_node_forwarding();
    bot.run().await;
    connection.set(None);
    Ok(())
}

/// Asks WhatsApp again for the whole account state the phone keeps in
/// sync, such as stars, mutes, pins and saved names, rather than only what
/// changed. Each arrives as the usual events.
///
/// The client skips a snapshot older than the version it already went
/// through, and WhatsApp's latest snapshot always is: so the version is
/// forgotten first, or the snapshot is dropped and state that arrived
/// before natizap could keep it (stars sent before their messages, for
/// one) never comes again.
async fn refresh_account_state(client: &Arc<Client>) {
    let store = client.persistence_manager().backend();
    for name in [
        WAPatchName::CriticalUnblockLow,
        WAPatchName::RegularLow,
        WAPatchName::RegularHigh,
        WAPatchName::Regular,
    ] {
        if let Err(error) = store.set_version(name.as_str(), HashState::default()).await {
            tracing::warn!(%error, collection = name.as_str(), "could not forget a state version");
            continue;
        }
        client
            .process_sync_task(MajorSyncTask::AppStateSync {
                name,
                full_sync: true,
            })
            .await;
    }
}

/// Deletes the SQLite store and its write-ahead log.
async fn discard_store(path: &std::path::Path) {
    for suffix in ["", "-wal", "-shm"] {
        let mut file = path.as_os_str().to_owned();
        file.push(suffix);
        match tokio::fs::remove_file(&file).await {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                tracing::error!(%error, file = %file.display(), "could not delete old keys");
            }
        }
    }
}
