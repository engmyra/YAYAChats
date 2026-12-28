//! The favorite stickers: read from WhatsApp each time the connection comes
//! up, kept on disk in between, with their files downloaded for showing
//! into the account's `Stickers` folder inside the chosen download
//! folder (natizap's own media folder only while none can be named).

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::prelude::*;
use gpui::{Context, Entity, Task};
use natizap_protocol::whatsapp_rust::prelude::{Event, EventKind};
use natizap_protocol::{Content, ContentKind, Media, Protocol, Sticker};

use crate::store::StickerStore;

/// The first pause after a download fails, doubled after each failure in
/// a row: failures make the client ask WhatsApp for a new media connection,
/// and too many of those rate-limit the whole account.
const FIRST_PAUSE: Duration = Duration::from_secs(5);
/// The longest pause after failures in a row.
const LONGEST_PAUSE: Duration = Duration::from_secs(300);
/// Download tries per favorite hash before resting until the
/// next list read or a manual favorite change: a file WhatsApp
/// refuses must not be re-asked forever, or the repeated media
/// requests rate-limit the whole account (fix337).
const MAX_FETCH_ATTEMPTS: u8 = 2;

/// Whether a hash with `attempts` failed downloads may be
/// asked for again yet.
fn fetch_allowed(attempts: u8) -> bool {
    attempts < MAX_FETCH_ATTEMPTS
}

/// A favorite sticker, and its file once downloaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Favorite {
    /// The sticker.
    pub sticker: Sticker,
    /// Where its file is, once here; Lottie stickers have none to show.
    pub file: Option<PathBuf>,
}

impl Favorite {
    /// Whether it can be sent: from its file, or by its link while that
    /// still works.
    #[must_use]
    pub fn sendable(&self) -> bool {
        self.file.is_some() || !self.sticker.media.link_expired()
    }
}

/// The account's favorite stickers, as its phone keeps them. Notifies
/// observers when they change.
pub struct StickerShelf {
    protocol: Entity<Protocol>,
    store_path: PathBuf,
    /// Where sticker files are kept.
    dir: PathBuf,
    /// Places sticker files were kept before: the media folder
    /// from before a download folder was named, and every dir
    /// `set_dir` moved away from. A file found there still
    /// shows and sends; without this, a folder change orphaned
    /// every favorite whose link had expired, and the picker
    /// showed blank tiles forever (fix336).
    fallback_dirs: Vec<PathBuf>,
    favorites: Vec<Favorite>,
    /// Sounds heard in messages, by sticker hash: a favorite added later,
    /// or read from the phone's list that carries no sound, takes its
    /// sound from here instead of sending silent.
    heard: HashMap<String, Box<Media>>,
    /// Stickers whose file is being fetched or waits to be, by hash.
    fetching: HashSet<String>,
    /// Stickers waiting for their file to be downloaded, next first.
    queue: VecDeque<Sticker>,
    /// Whether a download is under way, or the queue rests after one failed.
    busy: bool,
    /// Failed download tries by hash since the last list read
    /// or manual favorite change; capped, see
    /// `MAX_FETCH_ATTEMPTS`.
    attempts: HashMap<String, u8>,
    /// How long to rest after the next failure.
    pause: Duration,
    /// Whether the phone sent a linking sync since the last read.
    linked: bool,
    /// Whether a live list (WhatsApp's, or the user's own change)
    /// already replaced the disk one: the disk load landing after
    /// it must not revert the shelf to the older list, whose
    /// files were never queued for download (blank tiles).
    refreshed: bool,
    _tasks: [Task<()>; 3],
}

impl std::fmt::Debug for StickerShelf {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StickerShelf")
            .field("favorites", &self.favorites.len())
            .finish_non_exhaustive()
    }
}

impl StickerShelf {
    /// The favorites kept at `store_path`, with their files in `dir`,
    /// brought up to date from WhatsApp whenever the connection comes up.
    pub fn new(
        protocol: &Entity<Protocol>,
        store_path: PathBuf,
        dir: PathBuf,
        cx: &mut Context<Self>,
    ) -> Self {
        let reading = store_path.clone();
        let loading = cx.spawn(async move |this, cx| {
            let kept = cx
                .background_spawn(async move { StickerStore::open(&reading)?.load() })
                .await;
            match kept {
                Ok(kept) => {
                    let _ = this.update(cx, |shelf, cx| shelf.replace(kept, false, cx));
                }
                Err(error) => {
                    tracing::warn!(%error, "could not read the favorite stickers");
                    // The kept list still shows: queue its missing
                    // files, or a failed app-state read left every
                    // tile blank until the next reconnect.
                    let _ = this.update(cx, |shelf, cx| {
                        shelf.attempts.clear();
                        shelf.fetch_missing(cx);
                    });
                }
            }
        });
        let connects = protocol.read(cx).subscribe(&[EventKind::Connected]);
        let refreshing = cx.spawn(async move |this, cx| {
            while connects.recv().await.is_ok() {
                if this.update(cx, Self::refresh).is_err() {
                    break;
                }
            }
        });
        let events = protocol.read(cx).subscribe(&[
            EventKind::Messages,
            EventKind::HistorySync,
            EventKind::OfflineSyncCompleted,
        ]);
        let hearing = cx.spawn(async move |this, cx| {
            while let Ok(event) = events.recv().await {
                // A history sync carries many messages: reading its
                // stickers happens off the UI thread.
                if matches!(&*event, Event::HistorySync(_)) {
                    let reading = event.clone();
                    let read = cx.background_spawn(async move {
                        let Event::HistorySync(history) = &*reading else {
                            return (Vec::new(), Vec::new(), 0);
                        };
                        let Some(history) = history.get() else {
                            return (Vec::new(), Vec::new(), 0);
                        };
                        let heard = history_stickers(history);
                        let count = history.recent_stickers.len();
                        let live: Vec<Sticker> = Sticker::recent(history)
                            .into_iter()
                            .filter(|sticker| !sticker.media.link_expired())
                            .collect();
                        (heard, live, count)
                    });
                    let this = this.clone();
                    cx.spawn(async move |cx| {
                        let (heard, live, count) = read.await;
                        let _ = this.update(cx, |shelf, cx| {
                            shelf.linked = true;
                            if !heard.is_empty() {
                                shelf.adopt(heard, cx);
                            }
                            if !live.is_empty() {
                                tracing::info!(count, live = live.len(), "recent stickers arrived");
                                shelf.adopt(live, cx);
                            }
                        });
                    })
                    .detach();
                    continue;
                }
                if this.update(cx, |shelf, cx| shelf.hear(&event, cx)).is_err() {
                    break;
                }
            }
        });
        let fallback_dirs = store_path
            .parent()
            .map(|data| data.join("media").join("stickers"))
            .filter(|fallback| fallback != &dir)
            .into_iter()
            .collect();
        Self {
            protocol: protocol.clone(),
            store_path,
            dir,
            fallback_dirs,
            favorites: Vec::new(),
            heard: HashMap::new(),
            fetching: HashSet::new(),
            queue: VecDeque::new(),
            busy: false,
            attempts: HashMap::new(),
            pause: FIRST_PAUSE,
            linked: false,
            refreshed: false,
            _tasks: [loading, refreshing, hearing],
        }
    }

    /// Keeps the favorites' files in `dir` from now on: the
    /// download folder or the account folder inside it changed.
    /// Files already there are found; the rest download there
    /// instead of natizap's own media folder.
    pub fn set_dir(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        if self.dir == dir {
            return;
        }
        // The old dir stays a fallback: files already there
        // keep showing instead of orphaning (fix336).
        let old = std::mem::replace(&mut self.dir, dir);
        if !self.fallback_dirs.contains(&old) {
            self.fallback_dirs.push(old);
        }
        // Collect first: existing_file borrows self while the
        // favorites are borrowed mutably (fix342).
        let files: Vec<Option<PathBuf>> = self
            .favorites
            .iter()
            .map(|favorite| self.existing_file(&favorite.sticker.hash))
            .collect();
        for (favorite, file) in self.favorites.iter_mut().zip(files) {
            favorite.file = file;
        }
        self.note_counts("dir changed");
        // A hash that rested at the retry cap in the old
        // folder gets its tries in the new one (fix338).
        self.attempts.clear();
        self.fetch_missing(cx);
        cx.notify();
    }

    /// The sticker file for `hash` where it already stands:
    /// the current dir first, then every fallback. A zero-byte
    /// file is no file.
    fn existing_file(&self, hash: &str) -> Option<PathBuf> {
        std::iter::once(&self.dir)
            .chain(&self.fallback_dirs)
            .map(|dir| file_path_in(dir, hash))
            .find(|file| present_image(file))
    }

    /// The picker is being looked at: files that landed since
    /// the list was read (a stored copy, another folder) show,
    /// a file that went or was cut short stops counting as
    /// present. A hash whose file changed earns fresh tries;
    /// a rested hash with no change keeps its cap, or a
    /// permanently refused sticker was re-asked every wake.
    pub fn wake(&mut self, cx: &mut Context<Self>) {
        let files: Vec<Option<PathBuf>> = self
            .favorites
            .iter()
            .map(|favorite| self.existing_file(&favorite.sticker.hash))
            .collect();
        let mut changed = false;
        for (favorite, file) in self.favorites.iter_mut().zip(files) {
            if favorite.file != file {
                favorite.file = file;
                changed = true;
                // Only a hash whose file actually changed earns
                // a fresh try. Clearing every attempt on each
                // wake re-asked a permanently refused sticker
                // every 30s while the picker stood open, the
                // repeated-media-request rate limit fix337
                // capped (fix347b).
                self.attempts.remove(&favorite.sticker.hash);
            }
        }
        self.fetch_missing(cx);
        if changed {
            self.note_counts("picker opened");
            cx.notify();
        }
    }

    /// Whether `sticker`'s sound file stands beside it in the
    /// current dir or any fallback.
    fn existing_sound(&self, sticker: &Sticker) -> bool {
        // Every extension a sound is kept under, not only the
        // one its mime names now: a sound copied beside a
        // stored sticker keeps that file's extension, and
        // looking only for the mime's missed it -- the sound
        // was then purged as unusable and sent silent.
        std::iter::once(&self.dir)
            .chain(&self.fallback_dirs)
            .any(|dir| {
                let sticker_file = file_path_in(dir, &sticker.hash);
                let stem = sticker_file
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or_default();
                ["m4a", "ogg", "mp3", "opus", "aac"]
                    .iter()
                    .any(|ext| present(&dir.join(format!("{stem}-sound.{ext}"))))
            })
    }

    /// One log line naming how many favorites have their file,
    /// so a blank picker can be told from a download problem.
    fn note_counts(&self, when: &str) {
        let total = self.favorites.len();
        let with_file = self
            .favorites
            .iter()
            .filter(|favorite| favorite.file.is_some())
            .count();
        let expired_missing = self
            .favorites
            .iter()
            .filter(|favorite| favorite.file.is_none() && favorite.sticker.media.link_expired())
            .count();
        natizap_ui::log_note(&format!(
            "favorite shelf {when}: total={total} file={with_file} missing={} expired_missing={expired_missing}",
            total - with_file
        ));
    }

    /// The favorites, newest first, as the phone shows them.
    pub fn favorites(&self) -> impl Iterator<Item = &Favorite> {
        self.favorites.iter().rev()
    }

    /// The hashes of the favorites, to tell whether a sticker is one.
    #[must_use]
    pub fn hashes(&self) -> HashSet<String> {
        self.favorites
            .iter()
            .map(|favorite| favorite.sticker.hash.clone())
            .collect()
    }

    /// Keeps `sticker` among the favorites, or takes it out, here and on
    /// the account's other devices. `file` is where it already is on disk,
    /// when a message brought it.
    pub fn set_favorite(
        &mut self,
        sticker: Sticker,
        file: Option<PathBuf>,
        favorite: bool,
        cx: &mut Context<Self>,
    ) {
        let mut stickers: Vec<Sticker> = self
            .favorites
            .iter()
            .map(|kept| kept.sticker.clone())
            .filter(|kept| kept.hash != sticker.hash)
            .collect();
        if favorite {
            // Keeping it again from a message without its sound (or the
            // phone's list, which never carries one) must not silence a
            // sound already learned.
            let mut sticker = sticker.clone();
            if sticker.media.sound.is_none() {
                sticker.media.sound = self
                    .favorites
                    .iter()
                    .find(|kept| kept.sticker.hash == sticker.hash)
                    .and_then(|kept| kept.sticker.media.sound.clone())
                    .or_else(|| self.heard.get(&sticker.hash).cloned())
                    .filter(|sound| self.sound_usable(&sticker, sound));
            }
            stickers.push(sticker);
        }
        // A file a message brought is copied rather than downloaded again,
        // off the UI thread.
        let copying = file
            .filter(|_| favorite)
            .map(|file| (file, self.file_path(&sticker.hash)))
            .filter(|_| self.fetching.insert(sticker.hash.clone()));
        self.replace(stickers, true, cx);
        if let Some((from, to)) = copying {
            let hash = sticker.hash.clone();
            cx.spawn(async move |this, cx| {
                let kept = to.clone();
                let copied = cx
                    .background_spawn(async move {
                        let bytes = std::fs::read(&from).map_err(|error| error.to_string())?;
                        save(&kept, &bytes)
                    })
                    .await;
                let _ = this.update(cx, |shelf, cx| {
                    shelf.fetching.remove(&hash);
                    match copied {
                        Ok(()) => shelf.found(&hash, to, cx),
                        // Downloaded instead.
                        Err(_) => shelf.fetch_missing(cx),
                    }
                });
            })
            .detach();
        }
        let syncing = self
            .protocol
            .read(cx)
            .set_favorite_sticker(sticker, favorite, cx);
        cx.background_spawn(async move {
            if let Err(error) = syncing.await {
                tracing::warn!(%error, "favorite sticker not synced to the other devices");
            }
        })
        .detach();
    }

    /// Takes what `event` tells of favorites: stickers in messages, the
    /// recent stickers a newly linked device is sent, and the end of the
    /// sync that follows linking, after which the phone may have moved
    /// favorites to fresh links.
    fn hear(&mut self, event: &Event, cx: &mut Context<Self>) {
        match event {
            // Read off the UI thread where the events arrive.
            Event::HistorySync(_) => {
                self.linked = true;
            }
            Event::OfflineSyncCompleted(_) if std::mem::take(&mut self.linked) => {
                self.refresh(cx);
            }
            _ => {
                let stickers = live_stickers(event);
                if !stickers.is_empty() {
                    self.adopt(stickers, cx);
                }
            }
        }
    }

    /// Takes the fresh links of `stickers`, just seen in messages, for the
    /// favorites that have no file: a favorite kept for long points at a
    /// file WhatsApp's servers dropped, and sending it again in any chat,
    /// even from the phone, puts it back there. A favorite with its file
    /// still takes the message's sound: the phone's favorite list has no
    /// room for a sound, so a message is the only place one is learned,
    /// and without it the favorite sends silent.
    fn adopt(&mut self, stickers: Vec<Sticker>, cx: &mut Context<Self>) {
        let mut found = false;
        for sticker in stickers {
            // Never downgrade: sounds learned from old stored or
            // history stickers may carry expired links, and an
            // expired copy must not overwrite a fresh sound or a
            // fresh sticker link learned live (that made sounding
            // favorites go silent at every startup).
            if let Some(sound) = &sticker.media.sound {
                // An expired sound fills a slot only where its
                // file already stands here (copied beside the
                // stored sticker): then it re-uploads from that
                // copy. Without the file it poisons the
                // favorite at every startup and never downloads
                // -- but rejecting it even with the file left
                // the copied sound orphaned and the favorite
                // sending silent, badge and all missing.
                let usable = !sound.link_expired() || self.existing_sound(&sticker);
                let better = match self.heard.get(&sticker.hash) {
                    None => usable,
                    Some(kept) => kept.link_expired() && usable,
                };
                if better {
                    self.heard.insert(sticker.hash.clone(), sound.clone());
                }
            }
            // Before the mutable borrow below: asking inside the
            // match borrows all of self while favorite holds
            // self.favorites (E0502).
            let sound_file = self.existing_sound(&sticker);
            let Some(favorite) = self
                .favorites
                .iter_mut()
                .find(|favorite| favorite.sticker.hash == sticker.hash)
            else {
                continue;
            };
            let sound_better = match (&favorite.sticker.media.sound, &sticker.media.sound) {
                (None, Some(sound)) => !sound.link_expired() || sound_file,
                (Some(kept), Some(sound)) => {
                    kept.link_expired() && (!sound.link_expired() || sound_file)
                }
                _ => false,
            };
            if favorite.file.is_none() && !sticker.media.link_expired() {
                let sound = if sound_better {
                    sticker.media.sound.clone()
                } else {
                    favorite.sticker.media.sound.clone()
                };
                favorite.sticker.media = sticker.media;
                favorite.sticker.media.sound = sound;
                // A fresh link is a new chance for a rested hash.
                self.attempts.remove(&sticker.hash);
                found = true;
            } else if sound_better {
                favorite.sticker.media.sound = sticker.media.sound;
                self.attempts.remove(&sticker.hash);
                found = true;
            }
        }
        if found {
            self.save_kept(cx);
            self.fetch_missing(cx);
            cx.notify();
        }
    }

    /// Takes what stored sticker messages kept on disk: each favorite's
    /// file, and the sounds they carried, for favorites that send
    /// silent — WhatsApp's favorite list has no room for a sound, so
    /// the messages are the only place one is learned.
    pub fn learn_stored_stickers(
        &mut self,
        stored: Vec<(Sticker, PathBuf)>,
        cx: &mut Context<Self>,
    ) {
        // A favorite whose link expired can never download, but
        // its file already stands in a chat folder from the
        // message that carried it: copy it onto the shelf so
        // the tile shows instead of a placeholder forever
        // (fix343). Its sound beside that file comes too.
        let mut copied = false;
        for (sticker, file) in &stored {
            if present_image(file) && !present_image(&self.file_path(&sticker.hash)) {
                let to = self.file_path(&sticker.hash);
                if std::fs::create_dir_all(&self.dir).is_ok()
                    && std::fs::copy(file, &to).is_ok_and(|bytes| bytes > 0)
                    && let Some(favorite) = self
                        .favorites
                        .iter_mut()
                        .find(|favorite| favorite.sticker.hash == sticker.hash)
                {
                    favorite.file = Some(to);
                    copied = true;
                }
            }
            if let Some(stem) = file.file_stem().and_then(|stem| stem.to_str()) {
                for extension in ["m4a", "ogg", "mp3", "opus", "aac"] {
                    let beside = file.with_file_name(format!("{stem}-sound.{extension}"));
                    if present(&beside) {
                        // Under the extension the bytes actually
                        // carry, in a folder made first: naming
                        // ogg bytes .m4a (the mime-derived name)
                        // sent them up mislabelled and silent,
                        // and copying into a folder that does
                        // not stand yet failed without a word.
                        let shelf_file = self.file_path(&sticker.hash);
                        let shelf_stem = shelf_file
                            .file_stem()
                            .and_then(|stem| stem.to_str())
                            .unwrap_or_default()
                            .to_owned();
                        let sound_to = self.dir.join(format!("{shelf_stem}-sound.{extension}"));
                        if !present(&sound_to) && std::fs::create_dir_all(&self.dir).is_ok() {
                            let _ = std::fs::copy(&beside, &sound_to);
                        }
                        break;
                    }
                }
            }
        }
        if copied {
            self.note_counts("stored files copied");
            cx.notify();
        }
        self.adopt(stored.into_iter().map(|(sticker, _)| sticker).collect(), cx);
    }

    /// Reads the favorites from WhatsApp, as the phone keeps them now.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let reading = self.protocol.read(cx).favorite_stickers(cx);
        cx.spawn(async move |this, cx| match reading.await {
            Ok(stickers) => {
                tracing::info!(count = stickers.len(), "favorite stickers read");
                let _ = this.update(cx, |shelf, cx| shelf.replace(stickers, true, cx));
            }
            Err(error) => tracing::warn!(%error, "could not read the favorite stickers"),
        })
        .detach();
    }

    /// Shows `stickers` as the favorites. Those that come from WhatsApp or
    /// the user (`save`) are kept on disk and get the files they lack: the
    /// ones read from disk come before the connection, which downloads need.
    /// A sound learned from a message survives a list that carries none,
    /// as WhatsApp's own favorite list never does.
    fn replace(&mut self, mut stickers: Vec<Sticker>, save: bool, cx: &mut Context<Self>) {
        if save {
            self.refreshed = true;
        } else if self.refreshed {
            // The disk load landed after the live list: the
            // live one stands.
            return;
        }
        for sticker in &mut stickers {
            if sticker.media.sound.is_none() {
                sticker.media.sound = self
                    .favorites
                    .iter()
                    .find(|kept| kept.sticker.hash == sticker.hash)
                    .and_then(|kept| kept.sticker.media.sound.clone())
                    .or_else(|| self.heard.get(&sticker.hash).cloned());
            }
            // Purge a persisted expired sound with no local file:
            // learned oldest-first in fix322, it survived every
            // startup, never downloaded and sent silent while
            // the badge still promised its seconds.
            if let Some(sound) = &sticker.media.sound
                && !self.sound_usable(sticker, sound)
            {
                sticker.media.sound = None;
            }
        }
        self.favorites = stickers
            .into_iter()
            .map(|sticker| {
                let file = self.existing_file(&sticker.hash);
                Favorite { sticker, file }
            })
            .collect();
        self.note_counts("list read");
        if save {
            // A fresh list read (or the user's own favorite
            // change, which also lands here) is the retry
            // signal for hashes that rested at the cap.
            self.attempts.clear();
            self.save_kept(cx);
            self.fetch_missing(cx);
        }
        cx.notify();
    }

    /// Keeps the favorites as they stand on disk, off the UI thread.
    fn save_kept(&self, cx: &mut Context<Self>) {
        let path = self.store_path.clone();
        let kept: Vec<Sticker> = self
            .favorites
            .iter()
            .map(|favorite| favorite.sticker.clone())
            .collect();
        cx.background_spawn(async move {
            if let Err(error) = StickerStore::open(&path).and_then(|mut store| store.save(&kept)) {
                tracing::warn!(%error, "could not keep the favorite stickers");
            }
        })
        .detach();
    }

    /// Queues the files of the favorites that have none yet, newest first,
    /// as the picker shows them. Those whose link expired are left out:
    /// WhatsApp's servers no longer hold them, only the phone does.
    fn fetch_missing(&mut self, cx: &mut Context<Self>) {
        let missing: Vec<Sticker> = self
            .favorites
            .iter()
            .rev()
            .filter(|favorite| !favorite.sticker.lottie)
            .filter(|favorite| {
                ((favorite.file.is_none() && !favorite.sticker.media.link_expired())
                    || self.sound_missing(favorite))
                    && fetch_allowed(
                        self.attempts
                            .get(&favorite.sticker.hash)
                            .copied()
                            .unwrap_or(0),
                    )
            })
            .map(|favorite| favorite.sticker.clone())
            .collect::<Vec<Sticker>>();
        let missing: Vec<Sticker> = missing
            .into_iter()
            .filter(|sticker| self.fetching.insert(sticker.hash.clone()))
            .collect();
        self.queue.extend(missing);
        self.pump(cx);
    }

    /// Downloads the next queued file, one at a time, resting after a
    /// failure before the next. A sticker with a sound brings its sound
    /// file too, beside it, whichever of the two is missing.
    fn pump(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(sticker) = self.queue.pop_front() else {
            return;
        };
        self.busy = true;
        let path = self.file_path(&sticker.hash);
        let sound_path = sound_path_in(&self.dir, &sticker);
        let protocol = self.protocol.clone();
        cx.spawn(async move |this, cx| {
            // What to fetch: the sticker, its sound, or both.
            let mut jobs: Vec<(ContentKind, natizap_protocol::Media, PathBuf)> = Vec::new();
            if !present_image(&path) && !sticker.media.link_expired() {
                jobs.push((ContentKind::Sticker, sticker.media.clone(), path.clone()));
            }
            if let Some(sound) = sticker.media.sound.as_deref()
                && !sound_path.metadata().is_ok_and(|meta| meta.len() > 0)
                && !sound.link_expired()
            {
                jobs.push((ContentKind::Audio, sound.clone(), sound_path));
            }
            let mut saved = Ok(());
            for (kind, media, to) in jobs {
                let downloading =
                    protocol.read_with(cx, |protocol, cx| protocol.download(kind, media, cx));
                saved = match downloading.await {
                    Ok(bytes) => cx.background_spawn(async move { save(&to, &bytes) }).await,
                    Err(error) => Err(error.to_string()),
                };
                if saved.is_err() {
                    break;
                }
            }
            let rest = this
                .update(cx, |shelf, cx| {
                    shelf.fetching.remove(&sticker.hash);
                    match saved {
                        Ok(()) => {
                            shelf.attempts.remove(&sticker.hash);
                            shelf.pause = FIRST_PAUSE;
                            if present_image(&path) {
                                shelf.found(&sticker.hash, path, cx);
                            }
                            None
                        }
                        Err(error) => {
                            let tries = shelf.attempts.entry(sticker.hash.clone()).or_insert(0);
                            *tries = tries.saturating_add(1);
                            tracing::warn!(
                                %error,
                                sticker = sticker.hash,
                                "could not download a favorite sticker"
                            );
                            // The sticker itself may have landed before
                            // its sound failed.
                            if present_image(&path) {
                                shelf.found(&sticker.hash, path, cx);
                            }
                            // The queue rests, but not for the
                            // full doubling pause: one refused
                            // file stalled every favorite behind
                            // it for up to five minutes of blank
                            // tiles. The per-hash cap still stops
                            // a refused file being re-asked.
                            let rest = shelf.pause.min(Duration::from_secs(15));
                            shelf.pause = (shelf.pause * 2).min(LONGEST_PAUSE);
                            Some(rest)
                        }
                    }
                })
                .ok()
                .flatten();
            if let Some(rest) = rest {
                cx.background_executor().timer(rest).await;
            }
            let _ = this.update(cx, |shelf, cx| {
                shelf.busy = false;
                // A failed download rests, then is asked again
                // up to the per-hash cap; past it the hash rests
                // until the next list read or manual change, so
                // a refused file is never re-asked forever
                // (fix336/fix337). Missing ones already queued
                // are deduped by hash.
                shelf.fetch_missing(cx);
                shelf.pump(cx);
            });
        })
        .detach();
    }

    /// Shows the favorite `hash` with its file, now at `file`.
    fn found(&mut self, hash: &str, file: PathBuf, cx: &mut Context<Self>) {
        if let Some(favorite) = self
            .favorites
            .iter_mut()
            .find(|favorite| favorite.sticker.hash == hash)
        {
            favorite.file = Some(file);
            cx.notify();
        }
    }

    /// Where `sticker`'s file is kept, once it is here: a message sent
    /// before it arrives shows it from there as soon as it does.
    #[must_use]
    pub fn file_for(&self, sticker: &Sticker) -> PathBuf {
        self.file_path(&sticker.hash)
    }

    /// Where the file of the sticker `hash` is kept.
    /// A kept sound can still play or be re-uploaded: its link
    /// is fresh, or its file already stands beside the favorite.
    fn sound_usable(&self, sticker: &Sticker, sound: &natizap_protocol::Media) -> bool {
        !sound.link_expired() || self.existing_sound(sticker)
    }

    fn file_path(&self, hash: &str) -> PathBuf {
        file_path_in(&self.dir, hash)
    }

    /// Whether `favorite` carries a sound whose file is not here yet and
    /// whose link still works, so it can be fetched beside the sticker:
    /// sending the favorite after both links expire puts both up again
    /// from these copies.
    fn sound_missing(&self, favorite: &Favorite) -> bool {
        favorite
            .sticker
            .media
            .sound
            .as_deref()
            .is_some_and(|sound| !sound.link_expired() && !self.existing_sound(&favorite.sticker))
    }
}

/// Where a sticker's sound file is kept in `dir`: beside the sticker,
/// its name with `-sound` before the sound's extension.
fn sound_path_in(dir: &Path, sticker: &Sticker) -> PathBuf {
    let extension = match sticker
        .media
        .sound
        .as_deref()
        .and_then(|sound| sound.mime.as_deref())
    {
        Some(mime) if mime.starts_with("audio/ogg") => "ogg",
        Some(mime) if mime.starts_with("audio/mpeg") => "mp3",
        _ => "m4a",
    };
    let sticker_file = file_path_in(dir, &sticker.hash);
    let stem = sticker_file
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default();
    sticker_file.with_file_name(format!("{stem}-sound.{extension}"))
}

/// The stickers a history sync's conversations carry, with their sounds.
fn history_stickers(
    history: &natizap_protocol::whatsapp_rust::waproto::whatsapp::HistorySync,
) -> Vec<Sticker> {
    history
        .conversations
        .iter()
        .flat_map(|conversation| &conversation.messages)
        .filter_map(|kept| kept.message.as_option())
        .filter_map(|info| info.message.as_option())
        .filter_map(Content::of)
        .filter(|content| content.kind == ContentKind::Sticker)
        .filter_map(|content| content.media)
        .filter(|media| media.sound.is_some())
        .map(Sticker::of)
        .collect()
}

/// The stickers in `event`'s messages whose link still works.
fn live_stickers(event: &Event) -> Vec<Sticker> {
    event
        .messages()
        .filter_map(|inbound| Content::of(&inbound.message))
        .filter(|content| content.kind == ContentKind::Sticker)
        .filter_map(|content| content.media)
        .filter(|media| !media.link_expired())
        .map(Sticker::of)
        .collect()
}

/// Where the file of the sticker `hash` is kept in `dir`: its hash, made
/// safe for a file name.
fn file_path_in(dir: &Path, hash: &str) -> PathBuf {
    let name: String = hash
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    dir.join(format!("{name}.webp"))
}

/// Whether `path` stands with anything in it.
fn present(path: &Path) -> bool {
    path.metadata().is_ok_and(|meta| meta.len() > 0)
}

/// Whether `path` stands as a picture a tile can draw: a
/// cut-short or wrong file counted as present and was never
/// downloaded again, leaving a blank tile forever. Stickers
/// are WebP; PNG/JPEG/GIF are accepted for copies kept from
/// elsewhere.
fn present_image(path: &Path) -> bool {
    use std::io::Read as _;
    let mut head = [0u8; 12];
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    if file.read_exact(&mut head).is_err() {
        return false;
    }
    (&head[0..4] == b"RIFF" && &head[8..12] == b"WEBP")
        || head.starts_with(b"\x89PNG")
        || head.starts_with(&[0xFF, 0xD8])
        || head.starts_with(b"GIF8")
}

fn save(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    }
    // Beside, then rename: a half-written file counted as
    // present and was never downloaded again.
    let part = path.with_extension("part");
    std::fs::write(&part, bytes).map_err(|error| error.to_string())?;
    std::fs::rename(&part, path).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use natizap_protocol::{Media, Sticker};

    use super::{fetch_allowed, file_path_in, present_image, sound_path_in};

    #[test]
    fn a_sound_sits_beside_its_sticker() {
        let sticker = Sticker::of(Media {
            file_sha256: vec![1; 32],
            sound: Some(Box::new(Media {
                mime: Some("audio/mp4".into()),
                ..Media::default()
            })),
            ..Media::default()
        });
        let beside = sound_path_in(Path::new("/stickers"), &sticker);
        assert_eq!(
            beside.file_name().and_then(|name| name.to_str()),
            Some(
                format!(
                    "{}-sound.m4a",
                    file_path_in(Path::new("/stickers"), &sticker.hash)
                        .file_stem()
                        .and_then(|stem| stem.to_str())
                        .unwrap_or_default()
                )
                .as_str()
            )
        );
    }

    #[test]
    fn a_refused_hash_rests_at_the_cap() {
        assert!(fetch_allowed(0));
        assert!(fetch_allowed(1));
        assert!(!fetch_allowed(2));
        assert!(!fetch_allowed(9));
    }

    #[test]
    fn a_cut_short_sticker_file_is_no_file() {
        let dir = std::env::temp_dir().join(format!("natizap-shelf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        let cut = dir.join("cut.webp");
        std::fs::write(&cut, b"RIFF").expect("a cut-short file");
        assert!(!present_image(&cut));
        let whole = dir.join("whole.webp");
        std::fs::write(&whole, b"RIFF\x04\x00\x00\x00WEBP").expect("a webp header");
        assert!(present_image(&whole));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn names_files_safely_by_hash() {
        assert_eq!(
            file_path_in(Path::new("/stickers"), "ab+c/d=="),
            Path::new("/stickers/ab_c_d__.webp")
        );
    }
}
