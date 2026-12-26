//! Everyone's status updates of the last day, kept in step with WhatsApp:
//! a post's photo or video downloads only when it is opened (or asked
//! to be kept by the saver) — until then its small thumbnail, kept with
//! the post, is all that is held. Files are deleted when the status
//! expires or its poster deletes it. Posts are marked seen on every
//! device as they are watched, and this account posts its own.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::Utc;
use gpui::{AppContext as _, Context, Entity, SharedString, Task};
use natizap_protocol::whatsapp_rust::prelude::Event;
use natizap_protocol::{ActionError, ChatId, ContentKind, Protocol, Unread};

use crate::post::{Post, Poster, gather};
use crate::read::{STATUS_EVENTS, changes};
use crate::saver::SavedStatus;
use crate::store::{Change, StatusStore, Viewer};

/// Requests to the store's worker.
enum Input {
    Event(Arc<Event>),
    Change(Change),
    /// An hour passed: expire what is now older than a day, even
    /// when nothing arrived to wake the worker.
    Tick,
}

/// What the worker read back after a change.
#[derive(Default)]
struct Snapshot {
    posts: Arc<[Post]>,
    viewers: Arc<[Viewer]>,
    favourites: Arc<[(ChatId, bool)]>,
    auto_save: bool,
    saved: Arc<[SavedStatus]>,
    /// Set when the store fell back to memory: shown in the shell.
    notice: Option<SharedString>,
}

/// Why a status could not be posted.
#[derive(Debug, thiserror::Error)]
pub enum PostError {
    /// The file could not be made ready to post.
    #[error(transparent)]
    File(#[from] natizap_outbox::PrepareError),
    /// Only photos and videos post as status updates.
    #[error("only photos and MP4 videos can be posted as a status")]
    NotPhotoOrVideo,
    /// WhatsApp did not take it.
    #[error(transparent)]
    Refused(#[from] ActionError),
    /// Nobody to show it to yet: the contacts are not known.
    #[error("your contacts are not known yet")]
    NoAudience,
}

/// The status updates of the people this account knows, and its own.
pub struct StatusBook {
    pub(crate) protocol: Entity<Protocol>,
    inputs: async_channel::Sender<Input>,
    snapshot: Snapshot,
    media_dir: PathBuf,
    /// The account's data folder, where `conversation.conf` names the
    /// download folder the saver keeps copies in.
    pub(crate) data_dir: PathBuf,
    /// Posts asked to be saved whose file is not here yet, by poster
    /// and id; they save as soon as it downloads.
    pub(crate) pending_saves: HashSet<(ChatId, String)>,
    /// Posts whose copy is being written, by poster and id.
    pub(crate) copying: HashSet<(ChatId, String)>,
    /// Posts whose photo or video is downloading, by id.
    fetching: HashSet<String>,
    /// Posts whose file could not be downloaded this run, by id, so they
    /// do not keep the others waiting.
    failed: HashSet<String>,
    /// The post on screen, downloaded before the others.
    wanted: Option<String>,
    /// What people are called, by every address they go by, and
    /// where that name came from, for the log.
    titles: HashMap<ChatId, (SharedString, &'static str)>,
    /// The name source last logged for each person, so the log
    /// says it once per change instead of once per redraw.
    logged_names: RefCell<HashMap<ChatId, (&'static str, SharedString)>>,
    /// Who this account's own posts go to.
    audience: Vec<ChatId>,
    /// Every address each person goes by, grouped: a status may
    /// arrive under a LID while the contact was chosen by their
    /// phone number, and they are still the same favourite.
    aliases: Vec<Vec<ChatId>>,
    _tasks: [Task<()>; 4],
}

impl std::fmt::Debug for StatusBook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StatusBook")
            .field("posts", &self.snapshot.posts.len())
            .finish_non_exhaustive()
    }
}

impl StatusBook {
    /// Keeps status updates in the store at `path` and their files in
    /// `media_dir`, learning them through `protocol`.
    pub fn new(
        protocol: &Entity<Protocol>,
        path: PathBuf,
        media_dir: PathBuf,
        cx: &mut Context<Self>,
    ) -> Self {
        let (inputs_tx, inputs) = async_channel::unbounded();
        let events = protocol.read(cx).subscribe(STATUS_EVENTS);
        let forward_tx = inputs_tx.clone();
        let forward = cx.background_spawn(async move {
            while let Ok(event) = events.recv().await {
                if forward_tx.send(Input::Event(event)).await.is_err() {
                    break;
                }
            }
        });
        // Watched on the phone.
        let reads = protocol.read(cx).reads_elsewhere(cx);
        let reads_tx = inputs_tx.clone();
        cx.background_spawn(async move {
            while let Ok(read) = reads.recv().await {
                if read.chat.is_conversation() {
                    continue;
                }
                for id in read.ids {
                    let at = chrono::Utc::now().timestamp();
                    let seen = Input::Change(Change::SeenElsewhere { id, at });
                    if reads_tx.send(seen).await.is_err() {
                        return;
                    }
                }
            }
        })
        .detach();
        let data_dir = path
            .parent()
            .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
        let (snapshots_tx, snapshots) = async_channel::unbounded();
        let tick_tx = inputs_tx.clone();
        let executor = cx.background_executor().clone();
        let tick = cx.background_spawn(async move {
            loop {
                executor
                    .timer(std::time::Duration::from_secs(60 * 60))
                    .await;
                if tick_tx.send(Input::Tick).await.is_err() {
                    break;
                }
            }
        });
        let work = cx.background_spawn(work(path, media_dir.clone(), inputs, snapshots_tx));
        let apply = cx.spawn(async move |this, cx| {
            while let Ok(mut snapshot) = snapshots.recv().await {
                while let Ok(newer) = snapshots.try_recv() {
                    snapshot = newer;
                }
                let applied = this.update(cx, |book, cx| {
                    book.snapshot = snapshot;
                    book.fetch_next(cx);
                    book.saver_tick(cx);
                    cx.notify();
                });
                if applied.is_err() {
                    break;
                }
            }
        });
        Self {
            protocol: protocol.clone(),
            inputs: inputs_tx,
            snapshot: Snapshot::default(),
            media_dir,
            data_dir,
            pending_saves: HashSet::new(),
            copying: HashSet::new(),
            fetching: HashSet::new(),
            failed: HashSet::new(),
            wanted: None,
            titles: HashMap::new(),
            logged_names: RefCell::default(),
            audience: Vec::new(),
            aliases: Vec::new(),
            _tasks: [forward, work, apply, tick],
        }
    }

    /// Why status updates are not on disk, when they are not.
    #[must_use]
    pub fn store_notice(&self) -> Option<SharedString> {
        self.snapshot.notice.clone()
    }

    /// This account's own posts of the last day, if any.
    #[must_use]
    pub fn mine(&self) -> Option<Poster> {
        gather(&self.snapshot.posts, Utc::now().timestamp()).0
    }

    /// Everyone else's posts of the last day, by poster, newest first.
    #[must_use]
    pub fn others(&self) -> Vec<Poster> {
        gather(&self.snapshot.posts, Utc::now().timestamp()).1
    }

    /// The people with a status, and whether it holds anything unseen.
    #[must_use]
    pub fn rings(&self) -> HashMap<ChatId, bool> {
        self.others()
            .into_iter()
            .map(|poster| {
                let unseen = poster.unseen();
                (poster.poster, unseen)
            })
            .collect()
    }

    /// Who saw this account's post `id`, earliest first.
    #[must_use]
    pub fn viewers_of(&self, id: &str) -> Vec<Viewer> {
        self.snapshot
            .viewers
            .iter()
            .filter(|viewer| viewer.id == id)
            .cloned()
            .collect()
    }

    /// What `chat` is called: the name it is saved under, else the name
    /// its posts came with, else its number. Where the name came
    /// from is noted to the log once per change, so a poster
    /// still showing as unknown says which sources came up empty.
    #[must_use]
    pub fn title(&self, chat: &ChatId) -> SharedString {
        // The newest post that came with a name: a later post
        // without one must not hide it.
        let author = self
            .snapshot
            .posts
            .iter()
            .rev()
            .filter(|post| post.poster == *chat)
            .find_map(|post| post.author.as_deref());
        self.title_with_author(chat, author)
    }

    /// [`Self::title`] with the post author already found, so a
    /// caller naming many people can find every author in one
    /// pass over the posts instead of scanning them per person.
    fn title_with_author(&self, chat: &ChatId, author: Option<&str>) -> SharedString {
        let (title, source) = resolve_title(
            self.titles
                .get(chat)
                .map(|(title, source)| (title.as_ref(), *source)),
            author,
            chat.phone_number().as_deref(),
        );
        let title = SharedString::from(title);
        let mut logged = self.logged_names.borrow_mut();
        if logged.get(chat) != Some(&(source, title.clone())) {
            logged.insert(chat.clone(), (source, title.clone()));
            natizap_ui::log_note(&format!(
                "status name: {chat} from {source}",
                chat = chat.as_str()
            ));
        }
        title
    }

    /// Names people by every address they go by, each with where
    /// the name came from.
    pub fn set_titles(
        &mut self,
        titles: HashMap<ChatId, (SharedString, &'static str)>,
        cx: &mut Context<Self>,
    ) {
        self.titles = titles;
        // A copy kept from now on lands in the folder named for the
        // poster as they are now known.
        self.saver_tick(cx);
        cx.notify();
    }

    /// Who this account's posts go to: its contacts, as the phone's "My
    /// contacts" status privacy shows them.
    pub fn set_audience(&mut self, audience: Vec<ChatId>) {
        self.audience = audience;
    }

    /// Every address each person goes by, grouped, as the chat
    /// list knows them.
    pub fn set_aliases(&mut self, aliases: Vec<Vec<ChatId>>, cx: &mut Context<Self>) {
        self.aliases = aliases;
        // A favourite chosen by one address may only now match a
        // post that arrived under another.
        self.saver_tick(cx);
        cx.notify();
    }

    /// Whether `a` and `b` are addresses of the same person.
    pub(crate) fn same_person(&self, a: &ChatId, b: &ChatId) -> bool {
        a == b
            || self
                .aliases
                .iter()
                .any(|group| group.contains(a) && group.contains(b))
    }

    /// Takes `posts` kept elsewhere before this store had them, such as the
    /// message store's; posts already here keep what is known of them.
    pub fn import(&self, posts: Vec<Post>) {
        for post in posts {
            self.send(Change::Posted(Box::new(post)));
        }
    }

    /// Marks `post` seen, here and on the poster's phone.
    pub fn mark_seen(&mut self, post: &Post, cx: &mut Context<Self>) {
        if post.seen || post.mine {
            return;
        }
        self.send(Change::Seen {
            poster: post.poster.clone(),
            id: post.id.clone(),
        });
        let seeing = self.protocol.read(cx).mark_read(
            &ChatId::new("status@broadcast"),
            vec![Unread {
                id: post.id.clone(),
                sender: Some(post.poster.clone()),
            }],
            cx,
        );
        cx.background_spawn(async move {
            if let Err(error) = seeing.await {
                tracing::warn!(%error, "could not tell the poster a status was seen");
            }
        })
        .detach();
    }

    /// Posts `text` on a `background` colour (0xAARRGGBB).
    pub fn post_text(
        &mut self,
        text: String,
        background: u32,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), PostError>> {
        if self.audience.is_empty() {
            return Task::ready(Err(PostError::NoAudience));
        }
        let posting =
            self.protocol
                .read(cx)
                .post_status_text(text.clone(), background, &self.audience, cx);
        let me = self.protocol.read(cx).me().map(|me| me.phone);
        cx.spawn(async move |this, cx| {
            let id = posting.await?;
            let _ = this.update(cx, |book, _| {
                book.send(Change::Posted(Box::new(own_post(
                    me,
                    id,
                    ContentKind::Text,
                    Some(text),
                    Some(background),
                    None,
                ))));
            });
            Ok(())
        })
    }

    /// Posts the photo or video at `path` with `caption`.
    pub fn post_file(
        &mut self,
        path: PathBuf,
        caption: Option<String>,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), PostError>> {
        if self.audience.is_empty() {
            return Task::ready(Err(PostError::NoAudience));
        }
        let (audience, protocol) = (self.audience.clone(), self.protocol.clone());
        let me = self.protocol.read(cx).me().map(|me| me.phone);
        cx.spawn(async move |this, cx| {
            let file = path.clone();
            let caption_kept = caption.clone();
            let post = cx
                .background_spawn(async move { natizap_outbox::prepare(&file, caption, false) })
                .await?;
            let kind = post.kind;
            if !matches!(kind, ContentKind::Photo | ContentKind::Video) {
                return Err(PostError::NotPhotoOrVideo);
            }
            let posting = protocol.update(cx, |protocol, cx| {
                protocol.post_status_media(post, &audience, cx)
            });
            let id = posting.await?;
            let _ = this.update(cx, |book, _| {
                book.send(Change::Posted(Box::new(own_post(
                    me,
                    id,
                    kind,
                    caption_kept,
                    None,
                    Some(path),
                ))));
            });
            Ok(())
        })
    }

    pub(crate) fn send(&self, change: Change) {
        // The channel is unbounded and the worker lives as long as `self`.
        if self.inputs.try_send(Input::Change(change)).is_err() {
            tracing::error!("status worker stopped");
        }
    }

    /// The posts of the last day, as kept.
    pub(crate) fn posts(&self) -> &[Post] {
        &self.snapshot.posts
    }

    /// The saver favourites and their auto-save choices, as kept.
    pub(crate) fn favourite_list(&self) -> &[(ChatId, bool)] {
        &self.snapshot.favourites
    }

    /// Everyone a favourite could be chosen from: the account's
    /// contacts, everyone it has a chat or a name for, today's
    /// posters and the favourites themselves, each once. Groups,
    /// channels and status itself are not people to favourite.
    pub(crate) fn known_people(&self) -> Vec<ChatId> {
        // Which alias groups each address belongs to, built once:
        // checking every candidate against every person chosen so
        // far (and every alias group for each pair) made opening
        // the chooser hang with many contacts.
        let mut groups_of: HashMap<&ChatId, Vec<usize>> = HashMap::new();
        for (group, addresses) in self.aliases.iter().enumerate() {
            for chat in addresses {
                groups_of.entry(chat).or_default().push(group);
            }
        }
        let mut people: Vec<ChatId> = Vec::new();
        let mut seen: HashSet<ChatId> = HashSet::new();
        // Alias groups already represented by a chosen person: a
        // candidate in one of them is that same person, exactly
        // as `same_person` against the chosen people would say.
        let mut represented: HashSet<usize> = HashSet::new();
        // A person under two addresses is chosen once, by the
        // address they are already a favourite under, else the
        // one their posts arrive under, else any known address.
        let mut push = |chat: &ChatId| {
            if !chat.is_conversation() || chat.is_group() || seen.contains(chat) {
                return;
            }
            if groups_of
                .get(chat)
                .is_some_and(|groups| groups.iter().any(|group| represented.contains(group)))
            {
                return;
            }
            seen.insert(chat.clone());
            if let Some(groups) = groups_of.get(chat) {
                represented.extend(groups.iter().copied());
            }
            people.push(chat.clone());
        };
        for (chat, _) in self.snapshot.favourites.iter() {
            push(chat);
        }
        for post in self.snapshot.posts.iter().filter(|post| !post.mine) {
            push(&post.poster);
        }
        for chat in &self.audience {
            push(chat);
        }
        for chat in self.titles.keys() {
            push(chat);
        }
        people
    }

    /// [`Self::known_people`] with each person's title, finding
    /// every post author in one pass over the posts: `title`
    /// alone scans the posts again for each person, which made
    /// opening the chooser hang with many contacts.
    pub(crate) fn known_people_titled(&self) -> Vec<(ChatId, SharedString)> {
        // The newest post that came with a name, per poster, as
        // in `title`.
        let mut authors: HashMap<&ChatId, &str> = HashMap::new();
        for post in self.snapshot.posts.iter().rev() {
            if let Some(author) = post.author.as_deref() {
                authors.entry(&post.poster).or_insert(author);
            }
        }
        self.known_people()
            .into_iter()
            .map(|chat| {
                let title = self.title_with_author(&chat, authors.get(&chat).copied());
                (chat, title)
            })
            .collect()
    }

    /// Shows a favourite change at once, before the store's
    /// worker reads it back: a switch flipped in contact info or
    /// the settings must not flip back while the write lands.
    /// The worker's next snapshot says the same thing.
    pub(crate) fn note_favourite(&mut self, chat: &ChatId, on: bool) {
        let mut favourites = self.snapshot.favourites.to_vec();
        if on {
            if !favourites.iter().any(|(known, _)| known == chat) {
                favourites.push((chat.clone(), true));
            }
        } else {
            favourites.retain(|(known, _)| known != chat);
        }
        self.snapshot.favourites = Arc::from(favourites);
    }

    /// Shows one favourite's auto-save choice at once, as
    /// [`Self::note_favourite`] does the favourite itself.
    pub(crate) fn note_favourite_auto_save(&mut self, chat: &ChatId, on: bool) {
        let mut favourites = self.snapshot.favourites.to_vec();
        for (known, auto_save) in &mut favourites {
            if known == chat {
                *auto_save = on;
            }
        }
        self.snapshot.favourites = Arc::from(favourites);
    }

    /// Shows the saver's own switch at once, as
    /// [`Self::note_favourite`] does a favourite.
    pub(crate) fn note_auto_save(&mut self, on: bool) {
        self.snapshot.auto_save = on;
    }

    /// Whether favourite posters' statuses save on their own, as kept.
    pub(crate) fn auto_save_kept(&self) -> bool {
        self.snapshot.auto_save
    }

    /// The kept copies, as kept.
    pub(crate) fn saved_list(&self) -> &[SavedStatus] {
        &self.snapshot.saved
    }

    /// Downloads `post`'s photo or video next, as it is on screen; one
    /// that failed is tried again, as a tap does on the phone.
    pub fn want(&mut self, post: &Post, cx: &mut Context<Self>) {
        if post.file.is_none() && post.media.is_some() {
            self.failed.remove(&post.id);
            self.wanted = Some(post.id.clone());
            self.fetch_next(cx);
        }
    }

    /// Whether `post`'s file is downloading now.
    pub(crate) fn is_downloading(&self, post: &Post) -> bool {
        self.fetching.contains(&post.id)
    }

    /// Whether `post`'s file failed to download this run and is
    /// waiting for a retry.
    pub(crate) fn download_failed(&self, post: &Post) -> bool {
        self.failed.contains(&post.id)
    }

    /// Forgets `post`'s downloaded file — it is missing or empty
    /// on disk, so a player made from it could only fail — and
    /// downloads it again, first in line. A post with nothing to
    /// download from (your own, whose file moved) just loses the
    /// stale path.
    pub fn forget_file(&mut self, post: &Post, cx: &mut Context<Self>) {
        self.failed.remove(&post.id);
        self.wanted = Some(post.id.clone());
        self.send(Change::FileLost {
            poster: post.poster.clone(),
            id: post.id.clone(),
        });
        // The snapshot still names the lost file until the store
        // reads the change back; that snapshot's fetch picks the
        // wanted post up, as its file is gone by then.
        cx.notify();
    }

    /// Whether `post`'s file was asked for without opening it: a
    /// save asked by hand, or a favourite the saver keeps on its
    /// own while the owner's status-download switch allows it.
    /// Everything else waits until it is opened, so statuses
    /// nobody looks at never fill the media folder.
    fn asked(&self, post: &Post) -> bool {
        if self
            .pending_saves
            .contains(&(post.poster.clone(), post.id.clone()))
        {
            return true;
        }
        if !natizap_ui::status_download_enabled()
            || !self.auto_save_kept()
            || post.mine
            || self.is_saved(post)
        {
            return false;
        }
        self.favourite_list()
            .iter()
            .filter(|(_, auto_save)| *auto_save)
            .any(|(favourite, _)| self.same_person(favourite, &post.poster))
    }

    /// Downloads the next asked-for photo or video not downloaded
    /// yet, one at a time, the one on screen first. A status
    /// nobody opened or asked to keep is not downloaded; its
    /// thumbnail stands in the list and the viewer until then.
    pub(crate) fn fetch_next(&mut self, cx: &mut Context<Self>) {
        let missing = |post: &&Post| {
            post.file.is_none()
                && post.media.is_some()
                && !self.failed.contains(&post.id)
                && !self.fetching.contains(&post.id)
        };
        let wanted = self.wanted.as_ref().and_then(|wanted| {
            self.snapshot
                .posts
                .iter()
                .filter(missing)
                .find(|post| post.id == *wanted)
        });
        // Asked-for downloads go one at a time, but the post on
        // screen does not wait behind them: one slow or hung
        // download used to leave its blurred thumbnail up for
        // good, with no player and a bar that never moved.
        let Some(post) = wanted
            .or_else(|| {
                self.fetching
                    .is_empty()
                    .then(|| {
                        self.snapshot
                            .posts
                            .iter()
                            .rev()
                            .filter(missing)
                            .find(|post| self.asked(post))
                    })
                    .flatten()
            })
            .cloned()
        else {
            return;
        };
        let Some(media) = post.media.clone() else {
            return;
        };
        self.fetching.insert(post.id.clone());
        let downloading = self.protocol.read(cx).download(post.kind, media, cx);
        let file = self.media_dir.join(file_name(&post));
        cx.spawn(async move |this, cx| {
            let saved = match downloading.await {
                // An empty answer is no file at all: keeping it
                // would hand the player a path it can only fail
                // on, instead of a download that can be retried.
                Ok(bytes) if bytes.is_empty() => Err("the download was empty".to_owned()),
                Ok(bytes) => {
                    let file = file.clone();
                    cx.background_spawn(async move { save(&file, &bytes) })
                        .await
                }
                Err(error) => Err(error.to_string()),
            };
            let _ = this.update(cx, |book, cx| {
                book.fetching.remove(&post.id);
                match saved {
                    Ok(()) => book.send(Change::Downloaded {
                        poster: post.poster.clone(),
                        id: post.id.clone(),
                        file,
                    }),
                    Err(error) => {
                        tracing::warn!(%error, "could not download a status");
                        book.failed.insert(post.id.clone());
                    }
                }
                book.fetch_next(cx);
            });
        })
        .detach();
    }
}

/// The name to show and where it came from: the title the chat
/// list knows, unless that title is itself the unknown placeholder
/// or blank — a chat known only by LID titles itself "Unknown
/// contact", which must not mask the name the post came with —
/// then the post's author, then the phone number, then unknown.
fn resolve_title<'a>(
    known: Option<(&'a str, &'static str)>,
    author: Option<&'a str>,
    phone: Option<&'a str>,
) -> (String, &'static str) {
    if let Some((title, source)) = known
        && !title.trim().is_empty()
        && title.trim() != "Unknown contact"
    {
        return (title.trim().to_owned(), source);
    }
    if let Some(author) = author.map(str::trim).filter(|name| !name.is_empty()) {
        return (author.to_owned(), "post pushname");
    }
    if let Some(phone) = phone {
        return (phone.to_owned(), "phone number");
    }
    ("Unknown contact".to_owned(), "unknown")
}

/// This account's post `id`, as it is kept until WhatsApp echoes it.
fn own_post(
    me: Option<ChatId>,
    id: String,
    kind: ContentKind,
    text: Option<String>,
    background: Option<u32>,
    file: Option<PathBuf>,
) -> Post {
    Post {
        poster: me.unwrap_or_else(|| ChatId::new("me")),
        id,
        sent_at: Utc::now().timestamp(),
        kind,
        text,
        background,
        author: None,
        media: None,
        file,
        seen: true,
        mine: true,
        link: None,
    }
}

fn file_name(post: &Post) -> String {
    let id: String = post
        .id
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    let extension = match post.kind {
        ContentKind::Video => "mp4",
        _ => "jpg",
    };
    format!("{id}.{extension}")
}

fn save(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    }
    std::fs::write(path, bytes).map_err(|error| error.to_string())
}

/// Applies changes to the store and reads it back, off the UI thread.
async fn work(
    path: PathBuf,
    media_dir: PathBuf,
    inputs: async_channel::Receiver<Input>,
    snapshots: async_channel::Sender<Snapshot>,
) {
    let mut notice = None;
    let opened = StatusStore::open(&path).or_else(|error| {
        tracing::error!(%error, "could not open the status store; keeping it in memory");
        notice = Some(SharedString::from(
            "Status updates could not be opened, so they are kept in memory only and will be lost when the app closes.",
        ));
        StatusStore::in_memory()
    });
    let mut store = match opened {
        Ok(store) => store,
        Err(error) => {
            tracing::error!(%error, "no status store at all");
            return;
        }
    };
    loop {
        let mut read = read(&mut store, &media_dir);
        read.notice = notice.clone();
        if snapshots.send(read).await.is_err() {
            return;
        }
        let Ok(input) = inputs.recv().await else {
            return;
        };
        let mut batch = expand(input);
        // Everything already queued goes in one transaction.
        while let Ok(more) = inputs.try_recv() {
            batch.extend(expand(more));
        }
        match store.apply(&batch) {
            // A post its poster deleted takes its downloaded file
            // with it; a kept copy elsewhere is not touched.
            Ok(gone) => remove_files(&media_dir, &gone),
            Err(error) => tracing::error!(%error, "could not keep status updates"),
        }
    }
}

fn expand(input: Input) -> Vec<Change> {
    match input {
        Input::Event(event) => changes(&event),
        Input::Change(change) => vec![change],
        Input::Tick => Vec::new(),
    }
}

/// Deletes `files` that live in the status media folder. A path
/// outside it — this account's own post still naming the file it
/// was posted from, a kept copy in the download folder — is never
/// deleted here.
fn remove_files(media_dir: &Path, files: &[PathBuf]) {
    let mut removed = 0;
    for file in files {
        if file.starts_with(media_dir) && std::fs::remove_file(file).is_ok() {
            removed += 1;
        }
    }
    if removed > 0 {
        tracing::info!(removed, "expired or deleted status files removed");
    }
}

/// Deletes status files in `media_dir` no kept post names and
/// older than a day: downloads from before expiry cleanup
/// existed, whose posts are long gone. A file still downloading
/// or just landed is younger than that and stands.
fn sweep_orphans(media_dir: &Path, posts: &[Post]) {
    let kept: HashSet<&Path> = posts
        .iter()
        .filter_map(|post| post.file.as_deref())
        .collect();
    let Ok(entries) = std::fs::read_dir(media_dir) else {
        return;
    };
    let day = std::time::Duration::from_secs(crate::post::DAY as u64);
    let mut gone = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if kept.contains(path.as_path()) {
            continue;
        }
        let old = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .is_ok_and(|at| at.elapsed().is_ok_and(|age| age > day));
        if old {
            gone.push(path);
        }
    }
    remove_files(media_dir, &gone);
}

fn read(store: &mut StatusStore, media_dir: &Path) -> Snapshot {
    let posts = store
        .recent(Utc::now().timestamp())
        .map(|(posts, expired)| {
            // What expired takes its downloaded file with it;
            // kept copies live elsewhere and stay.
            remove_files(media_dir, &expired);
            sweep_orphans(media_dir, &posts);
            posts
        })
        .unwrap_or_else(|error| {
            tracing::error!(%error, "could not read status updates");
            Vec::new()
        });
    let viewers = store.viewers().unwrap_or_else(|error| {
        tracing::error!(%error, "could not read who saw your status");
        Vec::new()
    });
    let favourites = store.favourites().unwrap_or_else(|error| {
        tracing::error!(%error, "could not read the status saver favourites");
        Vec::new()
    });
    let auto_save = store.auto_save().unwrap_or_else(|error| {
        tracing::error!(%error, "could not read the status saver setting");
        false
    });
    let saved = store.saved().unwrap_or_else(|error| {
        tracing::error!(%error, "could not read the saved statuses");
        Vec::new()
    });
    Snapshot {
        posts: Arc::from(posts),
        viewers: Arc::from(viewers),
        favourites: Arc::from(favourites),
        auto_save,
        saved: Arc::from(saved),
        notice: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_chat_title_does_not_mask_the_posts_pushname() {
        assert_eq!(
            resolve_title(Some(("Unknown contact", "chat title")), Some("Ana"), None),
            ("Ana".to_owned(), "post pushname")
        );
        assert_eq!(
            resolve_title(Some(("  ", "saved name")), Some(" Ana "), None),
            ("Ana".to_owned(), "post pushname")
        );
        assert_eq!(
            resolve_title(Some(("Ana Souza", "saved name")), Some("Ana"), None),
            ("Ana Souza".to_owned(), "saved name")
        );
        assert_eq!(
            resolve_title(None, Some(""), Some("+55 11 999")),
            ("+55 11 999".to_owned(), "phone number")
        );
        assert_eq!(
            resolve_title(None, None, None),
            ("Unknown contact".to_owned(), "unknown")
        );
    }

    #[test]
    fn names_downloaded_files_by_id_and_kind() {
        let post = own_post(None, "3EB0:ab".into(), ContentKind::Video, None, None, None);
        assert_eq!(file_name(&post), "3EB0ab.mp4");
    }
}
