//! The features that keep an account linked and its local stores filling,
//! window or not, and the agents' server reading them: what `natizap
//! headless` runs alone, and what the window's features build on.

use std::path::{Path, PathBuf};

use gpui::{App, AppContext as _, Entity};
use natizap_calendar::Calendar;
use natizap_calls::{CallLog, CallsFiled};
use natizap_chats::ChatList;
use natizap_mcp::{AgentAsked, McpServer};
use natizap_messages::{
    ArchivedHold, DownloadFolderChanged, MessageLog, MessageSent, StoredStatus,
};
use natizap_protocol::Protocol;
use natizap_session::Session;
use natizap_status::{Post, StatusBook};
use natizap_stickers::StickerShelf;

use crate::agents;

/// How long a status lasts, in seconds.
const DAY: i64 = 24 * 60 * 60;

/// One account's link to the phone and the stores it fills, connected to
/// one another.
pub(crate) struct Stores {
    pub(crate) protocol: Entity<Protocol>,
    pub(crate) session: Entity<Session>,
    pub(crate) chats: Entity<ChatList>,
    pub(crate) messages: Entity<MessageLog>,
    pub(crate) stickers: Entity<StickerShelf>,
    pub(crate) status: Entity<StatusBook>,
    pub(crate) calls: Entity<CallLog>,
    pub(crate) calendar: Entity<Calendar>,
}

impl Stores {
    /// Opens the stores in the account's folder `data_dir` and links to the
    /// phone; voice notes are transcribed with the model kept in `models`.
    pub(crate) fn new(
        data_dir: &Path,
        models: &Path,
        archived_hold: Entity<ArchivedHold>,
        own_name: Option<String>,
        own_phone: Option<String>,
        cx: &mut App,
    ) -> Self {
        let protocol = cx.new(|cx| Protocol::new(data_dir.join("session.db"), cx));
        let chats = cx.new(|cx| ChatList::new(&protocol, data_dir.join("chats.db"), cx));
        let messages = cx.new(|cx| {
            MessageLog::new(
                protocol.clone(),
                data_dir.join("messages.db"),
                data_dir.join("media"),
                data_dir.join("conversation.conf"),
                models,
                archived_hold,
                own_name,
                own_phone,
                cx,
            )
        });
        let session = cx.new(|cx| Session::new(protocol.clone(), cx));
        // Favorite stickers live in the account's Stickers folder
        // inside the download folder, like every other file; the
        // media folder only while no root or account can be named.
        let fallback_dir = data_dir.join("media").join("stickers");
        let stickers_dir =
            move |root: Option<PathBuf>, account: Option<String>| match (root, account) {
                (Some(root), Some(account)) => root.join(account).join("Stickers"),
                _ => fallback_dir.clone(),
            };
        let stickers = cx.new(|cx| {
            StickerShelf::new(
                &protocol,
                data_dir.join("stickers.db"),
                stickers_dir(
                    messages.read(cx).download_root(),
                    messages
                        .read(cx)
                        .account_download_folders()
                        .into_iter()
                        .next(),
                ),
                cx,
            )
        });
        // And follow it when the folder is chosen, moved, or the
        // account's number becomes known.
        cx.subscribe(&messages, {
            let stickers = stickers.clone();
            move |_, changed: &DownloadFolderChanged, cx| {
                let dir = stickers_dir(changed.root.clone(), changed.account.clone());
                stickers.update(cx, |shelf, cx| shelf.set_dir(dir, cx));
            }
        })
        .detach();
        let status = cx.new(|cx| {
            StatusBook::new(
                &protocol,
                data_dir.join("status.db"),
                data_dir.join("media").join("status"),
                cx,
            )
        });
        let calls = cx.new(|cx| CallLog::new(&protocol, data_dir.join("calls.db"), cx));
        let calendar = cx.new(|cx| Calendar::new(&protocol, data_dir.join("calendar.db"), cx));
        let stores = Self {
            protocol,
            session,
            chats,
            messages,
            stickers,
            status,
            calls,
            calendar,
        };
        stores.connect(cx);
        stores.hand_over_backlog(cx);
        stores
    }

    fn connect(&self, cx: &mut App) {
        // Each call the history files shows in its chat, as on the
        // phone, and heads its chat in the list: a missed call
        // previews as missed and counts unread until opened.
        let (messages, chats) = (self.messages.clone(), self.chats.clone());
        cx.subscribe(&self.calls, move |_, CallsFiled(calls), cx| {
            messages.read(cx).file_calls(calls);
            chats.read(cx).record_calls(calls);
        })
        .detach();
        // A message sent from this computer, on screen or by an agent with
        // the window closed, heads its chat in the list.
        let (chats, calendar) = (self.chats.clone(), self.calendar.clone());
        cx.subscribe(&self.messages, move |_, sent: &MessageSent, cx| {
            // WhatsApp does not echo what this computer sends, so a plan
            // proposed or agreed here reaches the calendar this way.
            calendar
                .read(cx)
                .heard_sent(sent.chat.clone(), sent.text.clone(), sent.sent_at);
            chats.read(cx).record_sent(
                sent.chat.clone(),
                sent.kind,
                sent.text.clone(),
                sent.sent_at,
            );
        })
        .detach();
    }

    /// Gives the status and the call history what the message store kept
    /// for them from before they had stores of their own: the last day's
    /// status updates and missed calls.
    fn hand_over_backlog(&self, cx: &mut App) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| {
                i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
            });
        let messages = self.messages.read(cx);
        let statuses = messages.stored_statuses(now - DAY, cx);
        let calls = messages.stored_missed_calls(cx);
        let (status, log) = (self.status.clone(), self.calls.clone());
        cx.spawn(async move |cx| {
            let posts: Vec<Post> = statuses.await.into_iter().map(post).collect();
            status.update(cx, |status, _| status.import(posts));
            let calls = calls.await;
            log.update(cx, |log, _| log.import(calls));
        })
        .detach();
    }
}

/// Lets agents read and write, through `mcp`, the account whose chats and
/// messages these are.
pub(crate) fn serve_agents(
    chats: &Entity<ChatList>,
    messages: &Entity<MessageLog>,
    mcp: &Entity<McpServer>,
    cx: &mut App,
) {
    let (chats, messages) = (chats.clone(), messages.clone());
    cx.subscribe(mcp, move |_, AgentAsked(ask), cx| {
        agents::answer(ask, &chats, &messages, cx);
    })
    .detach();
}

/// The agents' server for natizap's data folder `data_dir`; agents are told
/// to start `executable` to reach natizap.
pub(crate) fn agents_server(data_dir: &Path, executable: &Path, cx: &mut App) -> Entity<McpServer> {
    // An AppImage runs from a mount that goes when natizap ends; agents
    // start the image itself.
    let reachable =
        std::env::var_os("APPIMAGE").map_or_else(|| executable.to_owned(), PathBuf::from);
    cx.new(|_| McpServer::new(data_dir.join("mcp.conf"), reachable))
}

/// A status update the message store kept, as the status shows it.
fn post(stored: StoredStatus) -> Post {
    Post {
        poster: stored.poster,
        id: stored.id,
        sent_at: stored.sent_at,
        kind: stored.kind,
        text: stored.text,
        background: None,
        author: stored.author,
        media: stored.media,
        file: None,
        seen: stored.mine,
        mine: stored.mine,
        link: None,
    }
}
