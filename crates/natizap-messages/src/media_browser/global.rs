//! The all-chats media browser: every account's media, docs, links
//! and starred messages in one window, searchable by chat, account,
//! sender, file name and caption, with the channels' kept posts
//! behind a switch.

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{App, Entity, Pixels, Point, SharedString};
use natizap_protocol::{ChatId, ContentKind, Forward, Media};

use super::MediaBrowser;
use crate::items::{MediaView, channel_media_view};
use crate::library::{Library, Origin, Shelved};
use crate::log::MessageLog;
use crate::thumbs;

/// How many messages each account's first read takes, newest first:
/// enough for years of media, capped so a long history does not hold
/// the window.
pub(super) const CAP: usize = 6_000;

/// A chat as the all-chats browser names and filters it.
#[derive(Debug, Clone)]
pub struct GlobalMediaChat {
    /// Its address.
    pub id: ChatId,
    /// Every address it goes by.
    pub addresses: Vec<ChatId>,
    /// What it is called.
    pub title: SharedString,
    /// Whether it is archived: shown with a badge, never hidden.
    pub archived: bool,
    /// Whether it is blurred on this computer.
    pub blurred: bool,
    /// Whether it is a group, shown with the group icon.
    pub group: bool,
    /// Latest activity, in Unix seconds; orders the picker.
    pub active_at: i64,
}

/// What to do with a channel post's file from the all-chats browser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GlobalChannelAction {
    /// Just download it where channel downloads live.
    Download,
    /// Open it with the system's app for it.
    Open,
    /// Show it in the file manager.
    ShowInFolder,
    /// Copy it to this path.
    SaveAs(PathBuf),
    /// Put the picture itself on the clipboard.
    CopyImage,
}

/// A kept channel post, as the all-chats browser shows it.
#[derive(Clone)]
pub struct GlobalMediaChannel {
    /// The channel it was posted in.
    pub channel: ChatId,
    /// The channel's name.
    pub name: SharedString,
    /// The post's number in its channel.
    pub server_id: u64,
    /// When it was posted, in Unix seconds.
    pub sent_at: i64,
    /// What it carries.
    pub kind: ContentKind,
    /// Its caption or text.
    pub text: Option<String>,
    /// Its attachment, with the tiny preview inside it.
    pub media: Media,
    /// Its downloaded file, when it is already here.
    pub file: Option<PathBuf>,
    /// Does something with its file, downloading it first if needed:
    /// the app hands this over, as the channels live outside the
    /// messages.
    pub act: Rc<dyn Fn(GlobalChannelAction, &mut App)>,
}

impl std::fmt::Debug for GlobalMediaChannel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GlobalMediaChannel")
            .field("channel", &self.channel)
            .field("server_id", &self.server_id)
            .finish_non_exhaustive()
    }
}

/// One account's part of the all-chats browser.
#[derive(Clone)]
pub struct GlobalMediaAccount {
    /// The account, as the app numbers it.
    pub id: u32,
    /// What the account is called.
    pub name: SharedString,
    /// Its phone number.
    pub number: SharedString,
    /// Its messages, to read and to download through.
    pub log: Entity<MessageLog>,
    /// Its chats, archived ones included; locked ones left out, so
    /// nothing of theirs shows here.
    pub chats: Vec<GlobalMediaChat>,
    /// Every address its locked chats go by: their messages are left
    /// out of the read altogether.
    pub excluded: Vec<ChatId>,
    /// Its channels' kept posts, shown while the channels switch is on.
    pub channels: Vec<GlobalMediaChannel>,
}

impl std::fmt::Debug for GlobalMediaAccount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GlobalMediaAccount")
            .field("id", &self.id)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// An attachment of the all-chats browser, handed to the app to open
/// in the conversation's viewer.
#[derive(Debug, Clone)]
pub struct GlobalMedia(pub(crate) MediaView);

/// What the user wants done with something in the all-chats browser
/// that only the app can do: it may belong to another account than
/// the one shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlobalMediaKind {
    /// Open it in the viewer (a channel post in the channel's).
    Open,
    /// Go to the message it came in.
    GoTo,
    /// Forward it: the app asks which chats.
    Forward,
}

/// The user chose something in the all-chats browser.
#[derive(Debug, Clone)]
pub struct GlobalMediaWanted {
    /// The account it belongs to.
    pub account: u32,
    /// Its chat, or its channel.
    pub chat: ChatId,
    /// The message it came in.
    pub message_id: SharedString,
    /// When it was sent, in Unix seconds.
    pub sent_at: i64,
    /// What to do with it.
    pub kind: GlobalMediaKind,
    /// The attachment, for opening; `None` for a link or a starred
    /// text.
    pub media: Option<GlobalMedia>,
    /// Its channel post's number, when it came from a channel.
    pub channel_post: Option<u64>,
    /// What to forward, and its downloaded file, for forwarding.
    pub forward: Option<(Forward, Option<PathBuf>)>,
}

/// Which filter's list is open, and where.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Filter {
    Account,
    Chat,
}

/// The all-chats browser's own state, over the window a chat's
/// browser already is.
#[derive(Clone)]
pub(super) struct Global {
    pub(super) accounts: Vec<GlobalMediaAccount>,
    /// The account filtered to, by its number; `None` for all.
    pub(super) account: Option<u32>,
    /// The chats filtered to, by account number and chat address;
    /// empty shows every chat.
    pub(super) chats: Vec<(u32, ChatId)>,
    /// The picker's working selection, applied on Apply.
    pub(super) pending_chats: Vec<(u32, ChatId)>,
    /// Whether the channels' kept posts show among the chats' media.
    pub(super) channels: bool,
    /// Whether chat names are blurred until hovered, as the privacy
    /// blur asks.
    pub(super) blur_names: bool,
    /// The filter list open, where it was asked for.
    pub(super) filter: Option<(Point<Pixels>, Filter)>,
    /// How a channel post's file is acted on, by account index,
    /// channel and post.
    pub(super) channel_acts:
        HashMap<(usize, ChatId, u64), Rc<dyn Fn(GlobalChannelAction, &mut App)>>,
}

impl Global {
    /// The account at `index`, as items name it.
    pub(super) fn account_at(&self, index: usize) -> Option<&GlobalMediaAccount> {
        self.accounts.get(index)
    }

    /// The chat `origin` came from, when the account knows it.
    pub(super) fn chat_of(&self, origin: &Origin) -> Option<&GlobalMediaChat> {
        let account = self.account_at(origin.account)?;
        let chat = origin.chat.as_ref()?;
        account
            .chats
            .iter()
            .find(|known| known.id == *chat || known.addresses.contains(chat))
    }

    /// Whether an item of `origin` passes the account, chat and
    /// channels filters (the search is the caller's).
    pub(super) fn passes(&self, origin: &Origin) -> bool {
        if origin.channel_post.is_some() && !self.channels {
            return false;
        }
        let Some(account) = self.account_at(origin.account) else {
            return false;
        };
        if self.account.is_some_and(|wanted| wanted != account.id) {
            return false;
        }
        if !self.chats.is_empty() {
            let Some(chat) = origin.chat.as_ref() else {
                return false;
            };
            let matches = self.chats.iter().any(|(wanted_account, wanted_chat)| {
                *wanted_account == account.id
                    && (chat == wanted_chat
                        || account
                            .chats
                            .iter()
                            .find(|known| known.id == *wanted_chat)
                            .is_some_and(|known| known.addresses.contains(chat)))
            });
            if !matches {
                return false;
            }
        }
        true
    }

    /// The words an item of `origin` is searched by besides its own:
    /// its chat's name and number, its account's name and number, and
    /// its sender's name and number.
    pub(super) fn words(&self, origin: &Origin) -> String {
        let mut words = String::new();
        if let Some(account) = self.account_at(origin.account) {
            words.push_str(&account.name);
            words.push(' ');
            words.push_str(&account.number);
            words.push(' ');
        }
        if let Some(chat) = self.chat_of(origin) {
            words.push_str(&chat.title);
            words.push(' ');
            words.push_str(chat.id.as_str());
            words.push(' ');
        } else if let Some(chat) = &origin.chat {
            words.push_str(chat.as_str());
            words.push(' ');
        }
        if let Some(author) = &origin.author {
            words.push_str(author);
            words.push(' ');
        }
        if let Some(sender) = &origin.sender {
            words.push_str(sender.as_str());
        }
        if origin.from_me {
            words.push_str(" You");
        }
        words
    }

    /// What an item's origin line says: its chat (or channel), and
    /// its account when there is more than one. `None` while the
    /// privacy blur hides names and the chat is blurred.
    pub(super) fn origin_line(&self, origin: &Origin) -> Option<SharedString> {
        let chat = self.chat_of(origin);
        if self.blur_names && chat.is_some_and(|chat| chat.blurred) {
            return None;
        }
        let mut parts: Vec<String> = Vec::new();
        if let Some(chat) = chat {
            parts.push(chat.title.to_string());
            if chat.archived {
                parts.push("Archived".to_owned());
            }
        }
        if origin.channel_post.is_some() {
            parts.push("Channel".to_owned());
        }
        if self.accounts.len() > 1 {
            if let Some(account) = self.account_at(origin.account) {
                parts.push(account.name.to_string());
            }
        }
        (!parts.is_empty()).then(|| parts.join(" · ").into())
    }
}

/// Reads every account's library and folds them, with the channels'
/// kept posts, into the one library the window shows. Each item
/// remembers its account by index.
pub(super) fn shelve(accounts: &[GlobalMediaAccount], libraries: Vec<Library>) -> Library {
    let mut merged = Library::default();
    for (index, (account, mut library)) in accounts.iter().zip(libraries).enumerate() {
        for item in library.media.iter_mut().chain(library.docs.iter_mut()) {
            item.origin.account = index;
        }
        for link in &mut library.links {
            link.origin.account = index;
        }
        for starred in &mut library.starred {
            starred.origin.account = index;
        }
        for post in &account.channels {
            let Some(media) = channel_media_view(
                &post.channel,
                post.server_id,
                post.sent_at,
                post.kind,
                post.media.clone(),
                post.file.clone(),
            ) else {
                continue;
            };
            let words = [media.name.as_deref(), post.text.as_deref()]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" ");
            let item = Shelved {
                origin: Origin {
                    account: index,
                    chat: Some(post.channel.clone()),
                    author: Some(post.name.to_string()),
                    sender: None,
                    from_me: false,
                    channel_post: Some(post.server_id),
                },
                caption: post.text.clone(),
                media,
                small: None,
                // The preview that came with the post shows as its
                // tile; no small copy is made outside the media folder.
                original: None,
                small_path: thumbs::path_in(
                    &std::env::temp_dir(),
                    &format!("channel-{}-{}", post.channel.as_str(), post.server_id),
                ),
                sent_at: post.sent_at,
                words,
            };
            match post.kind {
                ContentKind::Photo | ContentKind::Video => library.media.push(item),
                _ => library.docs.push(item),
            }
        }
        merged.merge(library);
    }
    merged
}

impl MediaBrowser {
    /// Whether this is the all-chats browser.
    pub(super) fn is_global(&self) -> bool {
        self.global.is_some()
    }
}

impl MediaBrowser {
    /// The wanted event for `pick`, of `kind`, when this is the
    /// all-chats browser and the item is still there.
    pub(super) fn wanted(
        &self,
        pick: super::Pick,
        kind: GlobalMediaKind,
    ) -> Option<GlobalMediaWanted> {
        let global = self.global.as_ref()?;
        let library = self.library.as_ref()?;
        let (origin, message_id, sent_at, media, forward) = match pick {
            super::Pick::Media(index) => {
                let item = library.media.get(index)?;
                (
                    &item.origin,
                    item.media.fetch.message_id.clone(),
                    item.sent_at,
                    Some(GlobalMedia(item.media.clone())),
                    Some((
                        Forward {
                            kind: item.media.fetch.kind,
                            text: item.caption.clone(),
                            media: Some(item.media.fetch.media.clone()),
                        },
                        item.media.file.clone(),
                    )),
                )
            }
            super::Pick::Doc(index) => {
                let item = library.docs.get(index)?;
                (
                    &item.origin,
                    item.media.fetch.message_id.clone(),
                    item.sent_at,
                    Some(GlobalMedia(item.media.clone())),
                    Some((
                        Forward {
                            kind: item.media.fetch.kind,
                            text: item.caption.clone(),
                            media: Some(item.media.fetch.media.clone()),
                        },
                        item.media.file.clone(),
                    )),
                )
            }
            super::Pick::Link(index) => {
                let link = library.links.get(index)?;
                (
                    &link.origin,
                    link.message_id.to_string(),
                    link.sent_at,
                    None,
                    Some((
                        Forward {
                            kind: ContentKind::Text,
                            text: Some(link.message.to_string()),
                            media: None,
                        },
                        None,
                    )),
                )
            }
        };
        let account = global.account_at(origin.account)?;
        Some(GlobalMediaWanted {
            account: account.id,
            chat: origin.chat.clone()?,
            message_id: message_id.into(),
            sent_at,
            kind,
            media,
            channel_post: origin.channel_post,
            forward,
        })
    }

    /// Opens `pick` as the app answers: in its chat's viewer, or its
    /// channel's.
    pub(super) fn open_global(&mut self, pick: super::Pick, cx: &mut gpui::Context<Self>) {
        if let Some(wanted) = self.wanted(pick, GlobalMediaKind::Open) {
            cx.emit(wanted);
        }
    }
}
