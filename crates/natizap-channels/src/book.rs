//! The channels the account follows and the posts of the one open, read
//! from `channels.db` at once and fetched again from WhatsApp, which does
//! not push channel posts the way it pushes chat messages.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use gpui::{AppContext as _, Context, Entity, SharedString, Task};
use natizap_protocol::whatsapp_rust::prelude::{Event, EventKind};
use natizap_protocol::{Channel, ChatId, Protocol, channel_invite};

use crate::media::{AutoRule, Downloads};
use crate::store::{Post, Store};

/// How many posts one fetch asks for.
const PAGE: u32 = 30;

/// Why following a channel did not work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FollowError {
    /// The text is not a channel link.
    NotALink,
    /// WhatsApp refused, or no channel is behind the link.
    Refused,
}

/// The channels followed, and the one open with its posts.
pub struct ChannelBook {
    pub(crate) protocol: Entity<Protocol>,
    /// The account's folder: `channels.db`, the media folder and the
    /// chat settings holding the chosen download folder live in it.
    pub(crate) dir: PathBuf,
    /// The open channel's downloaded attachments.
    pub(crate) downloads: Downloads,
    /// This account's folders in a download root, the one downloads
    /// go into first (its phone number, the canonical folder) and
    /// the ones they may already be in after it (its account name,
    /// looked in only); empty until the number is known.
    pub(crate) account_folders: Vec<String>,
    /// Download every channel's media on sight. Off unless the user
    /// turned it on in the settings; a press always downloads.
    pub(crate) auto_global: bool,
    /// Per-channel rules over the account setting.
    pub(crate) auto_rules: HashMap<ChatId, AutoRule>,
    /// Rules set while the store is still opening (or its replay is
    /// still running), in the order set, `Default` included as a
    /// tombstone: the store's older rule must not resurrect over a
    /// change made before it landed. `None` once the store has
    /// landed and every queued rule has been replayed into it;
    /// until then a set rule queues here instead of writing to a
    /// store that is not here yet and being lost.
    pub(crate) pending_auto_rules: Option<Vec<(ChatId, AutoRule)>>,
    /// `None` only when not even an in-memory store opens.
    pub(crate) store: Option<Arc<Mutex<Store>>>,
    notice: Option<SharedString>,
    channels: Vec<Channel>,
    /// When each channel last posted (fix462), from the posts
    /// kept and the latest post read on refresh: the list stands
    /// in this order, newest first, as chats do. WhatsApp's
    /// subscribed list carries no last-post time, unread count
    /// or pin for a channel, so none is invented: a channel
    /// whose last post is not known yet stands after the known
    /// ones, by name, until its latest post is read.
    last_post_at: HashMap<ChatId, i64>,
    /// Channels whose latest post is being read, so a refresh
    /// and a live update together ask once.
    fetching_last: HashSet<ChatId>,
    pub(crate) open: Option<ChatId>,
    /// The open channel's posts, newest first.
    pub(crate) posts: Vec<Post>,
    /// Fetching the open channel's posts.
    fetching: bool,
    /// A subscribed-list refresh is running; a second ask waits
    /// for the next one instead of stacking hung queries.
    refreshing: bool,
    /// Automatic retries left after a failed or empty listing;
    /// a fresh ask (opening Channels, reconnecting) refills it.
    refresh_retries: u8,
    /// Every earlier post of the open channel is here.
    reached_start: bool,
    _tasks: Vec<Task<()>>,
}

impl std::fmt::Debug for ChannelBook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChannelBook")
            .field("channels", &self.channels.len())
            .field("open", &self.open)
            .finish_non_exhaustive()
    }
}

/// After a failed, empty or timed-out listing: clears the
/// running flag and, while retries remain and the list is
/// still empty, asks again in a minute. Opening
/// Channels while still connecting used to spend the one ask
/// on an Offline error and never ask again until a reconnect
/// event that might not come.
fn retry_later(this: &gpui::WeakEntity<ChannelBook>, cx: &mut gpui::AsyncApp) {
    let retry = this
        .update(cx, |book, _| {
            book.refreshing = false;
            if book.channels.is_empty() && book.refresh_retries > 0 {
                book.refresh_retries -= 1;
                true
            } else {
                false
            }
        })
        .unwrap_or(false);
    if !retry {
        return;
    }
    note("channels refresh will retry in 60s".to_owned());
    let this = this.clone();
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(std::time::Duration::from_secs(60))
            .await;
        let _ = this.update(cx, |book, cx| book.refresh_again(cx));
    })
    .detach();
}

/// Notes one channels line in `yayachats.log` as well as the
/// tracing log: tracing goes to stderr, which a Windows release
/// has no console for, so a tracing-only line never reaches the
/// log a report carries -- every channels diagnostic before this
/// was invisible there, however often Channels was opened.
fn note(message: String) {
    tracing::info!("{message}");
    natizap_ui::log_note(&message);
}

impl ChannelBook {
    /// Follows the account's channels through `protocol`, keeping them
    /// in `channels.db` in the account's folder `dir`. `own_phone` is
    /// what the account was last known as, naming its canonical
    /// download folder before the connection does; `own_name` only
    /// names the legacy folder to keep looking in.
    pub fn new(
        protocol: Entity<Protocol>,
        dir: &Path,
        own_name: Option<String>,
        own_phone: Option<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        // The store opens in the background, never on the UI thread:
        // a leftover copy holding `channels.db` would otherwise
        // freeze startup for SQLite's whole lock wait, per account.
        // Until it lands the book is empty and store writes are
        // skipped, except download rules, which queue in
        // `pending_auto_rules` and replay when it lands; the
        // connection's refresh fills it from WhatsApp meanwhile.
        let path = dir.join("channels.db");
        let loading = cx.spawn(async move |this, cx| {
            let opened = cx
                .background_spawn(async move {
                    let mut notice = None;
                    let store = Store::open(&path).or_else(|error| {
                        tracing::error!(
                            %error,
                            "could not open the channels; keeping them in memory"
                        );
                        notice = Some(SharedString::from(
                            "Channels could not be opened, so they are kept in memory only and will be lost when the app closes.",
                        ));
                        Store::in_memory()
                    });
                    let store = store
                        .map_err(|error| tracing::error!(%error, "no channel store at all"))
                        .ok()
                        .map(|store| Arc::new(Mutex::new(store)));
                    let channels = lock(store.as_ref())
                        .and_then(|store| store.channels().ok())
                        .unwrap_or_default();
                    note(format!(
                        "channels store loaded: {} kept in {}",
                        channels.len(),
                        path.display()
                    ));
                    let last_posts: HashMap<ChatId, i64> = lock(store.as_ref())
                        .and_then(|store| store.last_posts().ok())
                        .unwrap_or_default()
                        .into_iter()
                        .collect();
                    let auto_rules: HashMap<ChatId, AutoRule> = lock(store.as_ref())
                        .and_then(|store| store.auto_rules().ok())
                        .unwrap_or_default()
                        .into_iter()
                        .map(|(id, key)| (id, AutoRule::of(&key)))
                        .collect();
                    (store, notice, channels, auto_rules, last_posts)
                })
                .await;
            let (store, notice, channels, auto_rules, last_posts) = opened;
            let _ = this.update(cx, |book, cx| {
                book.store = store;
                book.notice = notice;
                // A refresh that landed first is fresher than the
                // store; only an untouched book takes its list. A
                // refresh-first list was never kept (there was no
                // store to keep it in), so it is kept now, before
                // queued rules replay onto its rows.
                for (channel, at) in last_posts {
                    let known = book.last_post_at.entry(channel).or_insert(at);
                    *known = (*known).max(at);
                }
                let refreshed_first = !book.channels.is_empty();
                if !refreshed_first {
                    book.channels = channels;
                } else {
                    // A count the refresh could not read stays the
                    // one already kept, not unknown.
                    for channel in &mut book.channels {
                        if channel.followers.is_none() {
                            channel.followers = channels
                                .iter()
                                .find(|kept| kept.id == channel.id)
                                .and_then(|kept| kept.followers);
                        }
                    }
                }
                for (id, rule) in auto_rules {
                    book.auto_rules.entry(id).or_insert(rule);
                }
                // Rules set before the store landed win over the
                // store's, `Default` tombstones included: without
                // this a rule cleared to Default would resurrect
                // from the store's older row.
                let queued = book
                    .pending_auto_rules
                    .as_deref()
                    .unwrap_or_default()
                    .to_vec();
                apply_rules(&mut book.auto_rules, &queued);
                // Replay the queue into the store in the
                // background, draining rules set while the replay
                // runs; only an empty queue ends the queueing, so
                // no set rule is ever written to a missing store
                // or overwritten by an older queued one.
                let mut batch = book
                    .pending_auto_rules
                    .replace(Vec::new())
                    .unwrap_or_default();
                let mut follow = refreshed_first.then(|| book.channels.clone());
                let store = book.store.clone();
                cx.spawn(async move |this, cx| {
                    loop {
                        let store = store.clone();
                        let replay = std::mem::take(&mut batch);
                        let keeping = follow.take();
                        cx.background_spawn(async move {
                            if let Some(mut store) = lock(store.as_ref()) {
                                if let Some(channels) = &keeping
                                    && let Err(error) = store.follow(channels)
                                {
                                    tracing::error!(
                                        %error,
                                        "could not keep the channels followed"
                                    );
                                }
                                for (channel, rule) in &replay {
                                    if let Err(error) =
                                        store.set_auto_rule(channel, rule.key())
                                    {
                                        tracing::error!(
                                            %error,
                                            "could not keep a channel's download rule"
                                        );
                                    }
                                }
                            }
                        })
                        .await;
                        let next = this.update(cx, |book, _| {
                            match book.pending_auto_rules.as_mut() {
                                Some(pending) if !pending.is_empty() => {
                                    Some(std::mem::take(pending))
                                }
                                _ => {
                                    book.pending_auto_rules = None;
                                    None
                                }
                            }
                        });
                        match next {
                            Ok(Some(pending)) => batch = pending,
                            _ => return,
                        }
                    }
                })
                .detach();
                sort_channels(&mut book.channels, &book.last_post_at);
                cx.notify();
            });
        });
        let auto_global = std::fs::read_to_string(dir.join("channels.conf"))
            .is_ok_and(|text| text.lines().any(|line| line.trim() == "autodownload=on"));
        // Each connection may bring channels followed on the phone meanwhile.
        let connected = protocol.read(cx).subscribe(&[EventKind::Connected]);
        let follow = cx.spawn(async move |this, cx| {
            while connected.recv().await.is_ok() {
                if this.update(cx, ChannelBook::refresh).is_err() {
                    break;
                }
            }
        });
        // A channel's live update carries only counters, never a
        // new post's time (fix462): it still names the channel
        // that just moved, so its latest post is read again and
        // the list re-arranges around it without waiting for the
        // next refresh. A reaction on an old post reads the same
        // latest post back and nothing moves.
        let live = protocol
            .read(cx)
            .subscribe(&[EventKind::NewsletterLiveUpdate]);
        let watching = cx.spawn(async move |this, cx| {
            while let Ok(event) = live.recv().await {
                let Event::NewsletterLiveUpdate(update) = &*event else {
                    continue;
                };
                let channel = ChatId::new(&update.newsletter_jid.to_string());
                if this
                    .update(cx, |book, cx| book.fetch_last_posts(vec![channel], cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            protocol,
            dir: dir.to_owned(),
            downloads: Downloads::default(),
            account_folders: crate::folder::account_folders(
                own_name.as_deref(),
                own_phone.as_deref(),
            ),
            auto_global,
            auto_rules: HashMap::new(),
            pending_auto_rules: Some(Vec::new()),
            store: None,
            notice: None,
            channels: Vec::new(),
            last_post_at: HashMap::new(),
            fetching_last: HashSet::new(),
            open: None,
            posts: Vec::new(),
            fetching: false,
            refreshing: false,
            refresh_retries: 0,
            reached_start: false,
            _tasks: vec![follow, loading, watching],
        }
    }

    /// Why channels are not on disk, when they are not.
    #[must_use]
    pub fn store_notice(&self) -> Option<SharedString> {
        self.notice.clone()
    }

    /// The channels followed, newest post first (fix462), as
    /// chats stand; a channel whose last post is not known yet
    /// stands after the known ones, by name.
    #[must_use]
    pub fn channels(&self) -> &[Channel] {
        &self.channels
    }

    /// When `channel` last posted, when that is known.
    #[must_use]
    pub fn last_post_at(&self, channel: &ChatId) -> Option<i64> {
        self.last_post_at.get(channel).copied()
    }

    /// Notes `channel` posted at `at`, re-arranging the list
    /// around it. An older time never moves a channel back: an
    /// earlier page fetched is not the channel going quiet.
    fn note_last_post(&mut self, channel: &ChatId, at: i64) {
        let known = self.last_post_at.entry(channel.clone()).or_insert(at);
        if at > *known {
            *known = at;
        }
        sort_channels(&mut self.channels, &self.last_post_at);
    }

    /// Reads the latest post of each channel in `ids`, one at a
    /// time, keeping it and re-arranging the list as each lands
    /// (fix462): the subscribed list carries no last-post time,
    /// so this is where the order comes from, and a channel
    /// never opened still takes its place. One ask per channel
    /// already being read is skipped, never stacked.
    fn fetch_last_posts(&mut self, ids: Vec<ChatId>, cx: &mut Context<Self>) {
        let ids: Vec<ChatId> = ids
            .into_iter()
            .filter(|id| self.fetching_last.insert(id.clone()))
            .collect();
        if ids.is_empty() {
            return;
        }
        let protocol = self.protocol.clone();
        cx.spawn(async move |this, cx| {
            for id in ids {
                let reading = cx.update(|cx| {
                    protocol.read(cx).channel_posts(&id, None, 1, cx)
                });
                let posts = reading.await.ok().map(|posts| {
                    posts.into_iter().map(Post::of).collect::<Vec<Post>>()
                });
                let store = this
                    .update(cx, |book, cx| {
                        book.fetching_last.remove(&id);
                        if let Some(at) = posts
                            .as_ref()
                            .and_then(|posts| posts.iter().map(|post| post.sent_at).max())
                        {
                            book.note_last_post(&id, at);
                            cx.notify();
                        }
                        book.store.clone()
                    })
                    .unwrap_or_default();
                if let Some(posts) = posts.filter(|posts| !posts.is_empty()) {
                    let id = id.clone();
                    cx.background_spawn(async move {
                        if let Some(mut store) = lock(store.as_ref())
                            && let Err(error) = store.keep(&id, &posts)
                        {
                            tracing::error!(
                                %error,
                                "could not keep a channel's latest post"
                            );
                        }
                    })
                    .await;
                }
            }
        })
        .detach();
    }

    /// The channel open, if any.
    #[must_use]
    pub fn open_channel(&self) -> Option<&Channel> {
        let open = self.open.as_ref()?;
        self.channels.iter().find(|channel| channel.id == *open)
    }

    pub(crate) fn posts(&self) -> &[Post] {
        &self.posts
    }

    /// Learns this account's phone number (its canonical download
    /// folder) and name (a legacy folder to look in) from the
    /// connection.
    pub(crate) fn refresh_me(&mut self, cx: &gpui::App) {
        if let Some(me) = self.protocol.read(cx).me() {
            self.account_folders = crate::folder::updated_account_folders(
                &self.account_folders,
                me.name.as_deref(),
                Some(me.phone.as_str()),
            );
        }
    }

    pub(crate) fn fetching(&self) -> bool {
        self.fetching
    }

    pub(crate) fn reached_start(&self) -> bool {
        self.reached_start
    }

    /// Asks WhatsApp again which channels the account follows.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        // A fresh ask earns its retries again.
        self.refresh_retries = 3;
        self.refresh_again(cx);
    }

    fn refresh_again(&mut self, cx: &mut Context<Self>) {
        if self.refreshing {
            note("channels refresh already running; not asking again".to_owned());
            return;
        }
        self.refreshing = true;
        note(format!(
            "channels refresh asking WhatsApp (folder {})",
            self.dir.display()
        ));
        let listing = self.protocol.read(cx).channels(cx);
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            // The subscribed-list MEX query has hung with no answer
            // and no error, leaving Channels empty and the log
            // silent: give it thirty seconds, say so, and let the
            // next ask (reconnect, or opening Channels) try again.
            let (send, recv) = std::sync::mpsc::channel();
            cx.spawn(async move |_| {
                let _ = send.send(listing.await);
            })
            .detach();
            let mut waited = std::time::Duration::ZERO;
            let channels = loop {
                match recv.try_recv() {
                    Ok(Ok(channels)) => break channels,
                    Ok(Err(error)) => {
                        note(format!("could not list the channels followed: {error}"));
                        retry_later(&this, cx);
                        return;
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        note("channel listing stopped before WhatsApp answered".to_owned());
                        retry_later(&this, cx);
                        return;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        if waited >= std::time::Duration::from_secs(30) {
                            note(
                                "channel listing timed out after 30s; keeping the known list"
                                    .to_owned(),
                            );
                            retry_later(&this, cx);
                            return;
                        }
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(500))
                            .await;
                        waited += std::time::Duration::from_millis(500);
                    }
                }
            };
            // An empty answer is a failed read, never proof the
            // account left every channel: keeping it would make
            // `follow` delete every channel and post kept, so
            // the list the guard below saves for this session
            // would still be gone at the next start. Leaving a
            // channel goes through `unfollow`, not this listing.
            if channels.is_empty() {
                note("channel listing came back empty; keeping the known list".to_owned());
                retry_later(&this, cx);
                return;
            }
            note(format!("channels followed listed: {}", channels.len()));
            let kept = channels.clone();
            cx.background_spawn(async move {
                if let Some(mut store) = lock(store.as_ref())
                    && let Err(error) = store.follow(&kept)
                {
                    tracing::error!(%error, "could not keep the channels followed");
                }
            })
            .await;
            let _ = this.update(cx, |book, cx| {
                let mut channels = channels;
                // A count this refresh could not read stays the one
                // already shown, not unknown.
                for channel in &mut channels {
                    if channel.followers.is_none() {
                        channel.followers = book
                            .channels
                            .iter()
                            .find(|known| known.id == channel.id)
                            .and_then(|known| known.followers);
                    }
                }
                book.refreshing = false;
                book.refresh_retries = 0;
                sort_channels(&mut channels, &book.last_post_at);
                let ids: Vec<ChatId> = channels.iter().map(|channel| channel.id.clone()).collect();
                book.channels = channels;
                cx.notify();
                // The list query carries no follower counts:
                // read each one now the list is shown, so the
                // count under each name, and in the open
                // channel's header, fills in as answers land.
                book.fetch_followers(ids.clone(), cx);
                book.fetch_last_posts(ids, cx);
            });
        })
        .detach();
    }

    /// Reads the follower count of each channel in `ids`, one
    /// at a time, showing and keeping each as it lands. A count
    /// WhatsApp does not answer leaves the one already shown.
    fn fetch_followers(&mut self, ids: Vec<ChatId>, cx: &mut Context<Self>) {
        if ids.is_empty() {
            return;
        }
        let protocol = self.protocol.clone();
        cx.spawn(async move |this, cx| {
            for id in ids {
                let reading = cx.update(|cx| protocol.read(cx).channel_followers(&id, cx));
                let Some(count) = reading.await else {
                    continue;
                };
                let store = this
                    .update(cx, |book, cx| {
                        if let Some(channel) =
                            book.channels.iter_mut().find(|channel| channel.id == id)
                        {
                            channel.followers = Some(count);
                            cx.notify();
                        }
                        book.store.clone()
                    })
                    .unwrap_or_default();
                let id = id.clone();
                cx.background_spawn(async move {
                    if let Some(mut store) = lock(store.as_ref())
                        && let Err(error) = store.set_followers(&id, count)
                    {
                        tracing::error!(%error, "could not keep a channel's follower count");
                    }
                })
                .await;
            }
        })
        .detach();
    }

    /// Opens `channel`: its posts kept show at once, then the latest are
    /// fetched.
    pub fn open(&mut self, channel: ChatId, cx: &mut Context<Self>) {
        self.posts = lock(self.store.as_ref())
            .and_then(|store| store.posts(&channel).ok())
            .unwrap_or_default();
        if let Some(at) = self.posts.iter().map(|post| post.sent_at).max() {
            self.note_last_post(&channel, at);
        }
        // Its header names the follower count: read it now,
        // even when the list refresh has not run since linking.
        self.fetch_followers(vec![channel.clone()], cx);
        self.open = Some(channel);
        self.downloads = Downloads::default();
        self.refresh_me(cx);
        self.note_files();
        self.reached_start = false;
        cx.notify();
        self.fetch(None, cx);
    }

    /// Fetches the posts before the earliest one shown.
    pub(crate) fn fetch_earlier(&mut self, cx: &mut Context<Self>) {
        if self.fetching || self.reached_start {
            return;
        }
        let before = self.posts.last().map(|post| post.server_id);
        self.fetch(before, cx);
    }

    fn fetch(&mut self, before: Option<u64>, cx: &mut Context<Self>) {
        let Some(channel) = self.open.clone() else {
            return;
        };
        self.fetching = true;
        let fetching = self
            .protocol
            .read(cx)
            .channel_posts(&channel, before, PAGE, cx);
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let fetched = fetching.await;
            let posts: Option<Vec<Post>> = match fetched {
                Ok(posts) => Some(posts.into_iter().map(Post::of).collect()),
                Err(error) => {
                    tracing::warn!(%error, "could not fetch a channel's posts");
                    None
                }
            };
            let keeping = (channel.clone(), posts.clone());
            cx.background_spawn(async move {
                if let (Some(posts), Some(mut store)) = (&keeping.1, lock(store.as_ref()))
                    && let Err(error) = store.keep(&keeping.0, posts)
                {
                    tracing::error!(%error, "could not keep a channel's posts");
                }
            })
            .await;
            let _ = this.update(cx, |book, cx| {
                book.fetching = false;
                if book.open.as_ref() != Some(&channel) {
                    return;
                }
                if let Some(posts) = posts {
                    // Which shape an album arrived in, in the log
                    // a report carries (fix461): parents and
                    // pictures counted apart, so a channel whose
                    // albums still show single says whether the
                    // marks came at all.
                    let parents = posts
                        .iter()
                        .filter(|post| {
                            post.album
                                .as_ref()
                                .is_some_and(|album| album.index.is_none())
                        })
                        .count();
                    let pictures = posts
                        .iter()
                        .filter(|post| {
                            post.album
                                .as_ref()
                                .is_some_and(|album| album.index.is_some())
                        })
                        .count();
                    if parents > 0 || pictures > 0 {
                        note(format!(
                            "channel posts fetched: {parents} album parents, {pictures} album pictures"
                        ));
                    }
                    if posts.len() < PAGE as usize && before.is_some() {
                        book.reached_start = true;
                    }
                    if let Some(at) = posts.iter().map(|post| post.sent_at).max() {
                        book.note_last_post(&channel, at);
                    }
                    merge(&mut book.posts, posts);
                    book.refresh_me(cx);
                    book.note_files();
                    if before.is_none() {
                        book.download_on_sight(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Reacts to the open channel's post `server_id` with `emoji`,
    /// counting it at once. Choosing the reaction already chosen takes
    /// it back; choosing another moves it.
    pub(crate) fn react(&mut self, server_id: u64, emoji: &str, cx: &mut Context<Self>) {
        let Some(channel) = self.open.clone() else {
            return;
        };
        let mut send = emoji.to_owned();
        if let Some(post) = self
            .posts
            .iter_mut()
            .find(|post| post.server_id == server_id)
        {
            let count = |post: &mut Post, emoji: &str, by: i64| {
                match post.reactions.iter_mut().find(|(shown, _)| shown == emoji) {
                    Some((_, count)) => {
                        *count = count.saturating_add_signed(by);
                    }
                    None if by > 0 => post.reactions.push((emoji.to_owned(), 1)),
                    None => {}
                }
                post.reactions.retain(|(_, count)| *count > 0);
                post.reactions
                    .sort_by_key(|reaction| std::cmp::Reverse(reaction.1));
            };
            if post.own_reaction.as_deref() == Some(emoji) {
                count(post, emoji, -1);
                post.own_reaction = None;
                send = String::new();
            } else {
                if let Some(old) = post.own_reaction.take() {
                    count(post, &old, -1);
                }
                count(post, emoji, 1);
                post.own_reaction = Some(emoji.to_owned());
            }
            let own = post.own_reaction.clone();
            if let Some(mut store) = lock(self.store.as_ref())
                && let Err(error) = store.set_own_reaction(&channel, server_id, own.as_deref())
            {
                tracing::error!(%error, "could not keep the account's reaction");
            }
            cx.notify();
        }
        let reacting = self
            .protocol
            .read(cx)
            .react_to_post(&channel, server_id, send, cx);
        cx.background_spawn(async move {
            if let Err(error) = reacting.await {
                tracing::warn!(%error, "could not react to a channel's post");
            }
        })
        .detach();
    }

    /// Follows the channel `link` leads to, opening it.
    pub(crate) fn follow(
        &mut self,
        link: &str,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), FollowError>> {
        let Some(invite) = channel_invite(link) else {
            return Task::ready(Err(FollowError::NotALink));
        };
        let following = self.protocol.read(cx).follow_channel(invite, cx);
        cx.spawn(async move |this, cx| {
            let channel = following.await.map_err(|error| {
                tracing::warn!(%error, "could not follow a channel");
                FollowError::Refused
            })?;
            let _ = this.update(cx, |book, cx| {
                let id = channel.id.clone();
                if !book.channels.iter().any(|known| known.id == id) {
                    book.channels.push(channel);
                    sort_channels(&mut book.channels, &book.last_post_at);
                }
                book.open(id, cx);
                book.refresh(cx);
            });
            Ok(())
        })
    }

    /// Stops following `channel`.
    pub fn unfollow(&mut self, channel: &ChatId, cx: &mut Context<Self>) {
        self.channels.retain(|known| known.id != *channel);
        if self.open.as_ref() == Some(channel) {
            self.open = None;
            self.posts.clear();
        }
        cx.notify();
        let leaving = self.protocol.read(cx).unfollow_channel(channel, cx);
        cx.spawn(async move |this, cx| {
            if let Err(error) = leaving.await {
                tracing::warn!(%error, "could not unfollow a channel");
            }
            let _ = this.update(cx, ChannelBook::refresh);
        })
        .detach();
    }

    /// Mutes `channel`'s updates, or unmutes them.
    pub fn set_muted(&mut self, channel: &ChatId, muted: bool, cx: &mut Context<Self>) {
        if let Some(known) = self.channels.iter_mut().find(|known| known.id == *channel) {
            known.muted = muted;
        }
        cx.notify();
        let muting = self.protocol.read(cx).mute_channel(channel, muted, cx);
        cx.background_spawn(async move {
            if let Err(error) = muting.await {
                tracing::warn!(%error, "could not mute a channel");
            }
        })
        .detach();
    }
}

/// Arranges `channels` as chats stand (fix462): last post
/// newest first, a channel whose last post is not known yet
/// after the known ones, then by name, then by address so equal
/// times never trade places between refreshes. Channels carry
/// no pin or unread count from WhatsApp, so neither is sorted
/// by; muted channels keep their place and their muted mark.
fn sort_channels(channels: &mut [Channel], last_post_at: &HashMap<ChatId, i64>) {
    channels.sort_by(|a, b| {
        last_post_at
            .get(&b.id)
            .cmp(&last_post_at.get(&a.id))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.id.as_str().cmp(b.id.as_str()))
    });
}

/// Adds `fetched` to `posts`, newest first, a post fetched again taking the
/// place of the one shown.
fn merge(posts: &mut Vec<Post>, fetched: Vec<Post>) {
    for post in fetched {
        match posts
            .iter_mut()
            .find(|shown| shown.server_id == post.server_id)
        {
            Some(shown) => {
                // WhatsApp sends only the totals; ours is remembered.
                let own = shown.own_reaction.take();
                *shown = post;
                shown.own_reaction = own;
            }
            None => posts.push(post),
        }
    }
    posts.sort_by_key(|post| std::cmp::Reverse(post.server_id));
}

/// The store, unless a panic while it was held left it unusable.
pub(crate) fn lock(store: Option<&Arc<Mutex<Store>>>) -> Option<std::sync::MutexGuard<'_, Store>> {
    store?
        .lock()
        .map_err(|_| tracing::error!("the channel store was left unusable"))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn post(server_id: u64, text: &str) -> Post {
        Post {
            server_id,
            sent_at: 0,
            kind: None,
            text: Some(text.into()),
            media: None,
            reactions: Vec::new(),
            own_reaction: None,
            edited: false,
            forwarding: None,
            album: None,
        }
    }

    #[test]
    fn channels_stand_by_last_post_newest_first_unknown_last_by_name() {
        let channel = |id: &str, name: &str| Channel {
            id: ChatId::new(id),
            name: name.into(),
            description: None,
            followers: None,
            verified: false,
            invite: None,
            muted: false,
        };
        let mut channels = vec![
            channel("1@newsletter", "Alpha"),
            channel("2@newsletter", "beta"),
            channel("3@newsletter", "Gamma"),
            channel("4@newsletter", "delta"),
        ];
        let last = HashMap::from([
            (ChatId::new("1@newsletter"), 100),
            (ChatId::new("3@newsletter"), 300),
        ]);
        sort_channels(&mut channels, &last);
        let names: Vec<&str> = channels.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["Gamma", "Alpha", "beta", "delta"]);
    }

    #[test]
    fn posts_fetched_again_replace_those_shown_newest_first() {
        let mut posts = vec![post(5, "old five"), post(3, "three")];
        merge(
            &mut posts,
            vec![post(6, "six"), post(5, "new five"), post(1, "one")],
        );
        let shown: Vec<_> = posts
            .iter()
            .filter_map(|post| post.text.as_deref())
            .collect();
        assert_eq!(shown, ["six", "new five", "three", "one"]);
    }
}

/// Applies `rules` to `auto_rules` in order: `Default` clears a
/// channel's rule back to the account setting, anything else sets it.
pub(crate) fn apply_rules(
    auto_rules: &mut HashMap<ChatId, AutoRule>,
    rules: &[(ChatId, AutoRule)],
) {
    for (channel, rule) in rules {
        match rule {
            AutoRule::Default => {
                auto_rules.remove(channel);
            }
            rule => {
                auto_rules.insert(channel.clone(), *rule);
            }
        }
    }
}

/// Queues a rule set before the store landed, replacing any earlier
/// queued rule for the same channel: only the latest choice replays.
pub(crate) fn queue_rule(pending: &mut Vec<(ChatId, AutoRule)>, channel: &ChatId, rule: AutoRule) {
    pending.retain(|(queued, _)| queued != channel);
    pending.push((channel.clone(), rule));
}

#[cfg(test)]
mod pending_rule_tests {
    use super::*;

    #[test]
    fn a_rule_cleared_before_the_store_lands_does_not_resurrect() {
        let channel = ChatId::new("1@newsletter");
        // The store's older rule merges in first, then the queued
        // Default tombstone clears it again.
        let mut auto_rules = HashMap::from([(channel.clone(), AutoRule::Always)]);
        let mut pending = Vec::new();
        queue_rule(&mut pending, &channel, AutoRule::Never);
        queue_rule(&mut pending, &channel, AutoRule::Default);
        assert_eq!(pending, [(channel.clone(), AutoRule::Default)]);
        apply_rules(&mut auto_rules, &pending);
        assert!(auto_rules.is_empty());
    }

    #[test]
    fn only_the_latest_queued_rule_replays() {
        let channel = ChatId::new("1@newsletter");
        let mut pending = Vec::new();
        queue_rule(&mut pending, &channel, AutoRule::Default);
        queue_rule(&mut pending, &channel, AutoRule::Always);
        assert_eq!(pending, [(channel, AutoRule::Always)]);
    }
}
