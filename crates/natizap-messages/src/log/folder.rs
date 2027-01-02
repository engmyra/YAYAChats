//! Where downloads live: in the folder the user chose, or, with none
//! chosen, in `YAYAChats` inside the system's Downloads folder; in
//! either, one folder per account (named by its phone number, the
//! canonical folder status copies and recordings use too; a folder
//! named by the account's name, where downloads once landed, is only
//! looked in, never created again), in it one per chat, in
//! that one per message date (`YYYY-MM-DD`, local), and in that
//! `Download` for what arrived and `Sent` for what this account
//! sent, a new file's name prefixed with its message's local
//! date and time (`YYYY-MM-DD_HH-MM-SS_`, stickers excepted;
//! files already there keep their names and keep being found
//! under them), so their files can be found by who and when and
//! outlive natizap's own data. A group's files go one folder
//! deeper, under whoever sent them (the account's own number for
//! what it sent), so one chat's date does not pile every member's
//! files together; a one-to-one chat keeps the layout it had.
//! That folder is the primary place, not a copy: the app reads,
//! plays and opens the file from there, and a
//! file sent from here is written there first, not into natizap's
//! media folder with a copy beside it. Stickers land in a
//! `Stickers` folder inside their chat date's `Download` or `Sent`,
//! their sound beside them; only what opens once and is not kept
//! (a received view-once file, or a sent one with the keep setting
//! off) stays in the media folder, to go when it is opened. What is
//! already in natizap's media folder, under the account's name,
//! or in the other root (the default while a folder is chosen, and
//! the other way round) keeps being found where it is until a
//! download-folder move reorganizes it into the new root.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use chrono::{Local, TimeZone as _};
use gpui::{AppContext as _, Context};
use natizap_protocol::{ChatId, ContentKind, PersonName};

use super::prefs::MediaStorage;
use super::{DownloadFolderChanged, MessageLog};
use crate::export::file_name;
use crate::media::Fetch;

mod move_job;
mod move_plan;
mod move_run;

use move_job::MoveJob;
pub(crate) use move_job::{MoveProgress, MoveReport, MoveState};

impl MessageLog {
    /// The folder downloads go into, if the user chose one. The
    /// app's own media folder is never that folder, however it got
    /// stored as the choice: it is ignored, so downloads go to the
    /// default `Downloads/YAYAChats` instead of staying in AppData.
    /// Whether a view-once photo or video this account sends is
    /// kept in the chat's `Sent` folder.
    pub(crate) fn keep_view_once_sent(&self) -> bool {
        self.prefs.keep_view_once_sent
    }

    /// Keeps sent view-once media in `Sent` from now on, or stops
    /// keeping it; what is already kept stays either way.
    pub(crate) fn set_keep_view_once_sent(&mut self, keep: bool, cx: &mut Context<Self>) {
        self.prefs.keep_view_once_sent = keep;
        self.keep_prefs(cx);
    }

    /// Whether the user already answered where media goes.
    pub fn media_folder_chosen(&self) -> bool {
        self.prefs.media_folder_chosen
    }

    /// Whether a backup restore was actually put in place for
    /// this account and it has not linked since. A kept media
    /// folder after log out does not set this.
    pub fn restore_done(&self) -> bool {
        self.prefs.restore_done
    }

    /// The restored account has linked (or was already linked):
    /// the one-time restored-pairing state is spent, so a later
    /// log out or unlink shows the ordinary pairing screen.
    pub fn clear_restore_done(&mut self, cx: &mut Context<Self>) {
        if self.prefs.restore_done {
            self.prefs.restore_done = false;
            self.keep_prefs(cx);
        }
    }

    pub fn download_folder(&self) -> Option<&Path> {
        self.prefs
            .media_copies
            .as_deref()
            .filter(|folder| !is_own_media_folder(folder, &self.media_dir))
    }

    /// Folder (default) or hashed cache for new media.
    pub(crate) fn media_storage(&self) -> MediaStorage {
        self.prefs.media_storage
    }

    pub(crate) fn hashed_storage(&self) -> bool {
        self.prefs.media_storage == MediaStorage::Hashed
    }

    /// The hashed cache root: the chosen folder, else
    /// `media-cache` in the data folder (AppData by default).
    /// Hidden names only, not encrypted, and never auto-cleaned:
    /// it is the primary store in hashed mode, so no cache trim
    /// touches it, and its index packs in a full backup with it.
    pub(crate) fn cache_root(&self) -> PathBuf {
        self.prefs.media_cache.clone().unwrap_or_else(|| {
            self.media_dir
                .parent()
                .map(|data| data.join("media-cache"))
                .unwrap_or_else(|| self.media_dir.join("media-cache"))
        })
    }

    /// Switches where new media goes. Existing files stay where
    /// they are and keep being found; converting hashed files to
    /// normal folders is [`Self::export_hashed`], asked separately.
    pub(crate) fn set_media_storage(&mut self, storage: MediaStorage, cx: &mut Context<Self>) {
        self.prefs.media_storage = storage;
        self.keep_prefs(cx);
        natizap_ui::log_note(&format!(
            "media storage: {} (cache {})",
            storage.label(),
            self.cache_root().display()
        ));
        self.restore_media_index(cx);
        cx.notify();
    }

    pub(crate) fn set_media_cache(&mut self, folder: Option<PathBuf>, cx: &mut Context<Self>) {
        self.prefs.media_cache = folder;
        self.keep_prefs(cx);
        self.restore_media_index(cx);
        cx.notify();
    }

    /// `fetch`'s hashed-cache file: hash-prefix subfolder, the
    /// rest of the file's SHA-256 as its name, no extension, no
    /// contact or date. The message id hashes when WhatsApp gave
    /// no file hash (channel media).
    pub(crate) fn hashed_path(&self, fetch: &Fetch) -> PathBuf {
        let hash = if fetch.media.file_sha256.len() >= 16 {
            fetch
                .media
                .file_sha256
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        } else {
            hash_text(&format!(
                "{}|{}",
                fetch.origin.chat.as_str(),
                fetch.message_id
            ))
        };
        self.cache_root().join(&hash[..2]).join(&hash[2..])
    }

    /// A fresh hashed-cache path seeded by `seed` (sent files,
    /// whose content hash is not known before writing).
    fn hashed_seed_path(&self, seed: &str) -> PathBuf {
        let hash = hash_text(seed);
        self.cache_root().join(&hash[..2]).join(&hash[2..])
    }

    /// Exports every indexed hashed-cache file to the normal
    /// download-folder layout (account/chat/date/Download|Sent,
    /// normal name), in the background with progress in the log.
    /// Grouping is by chat, not by the title stored when each file
    /// landed: the chat's current title names the one folder all
    /// its media of a date share, so a rename, a LID pairing or
    /// an "Unknown contact" start never splits a chat into a
    /// folder per file. A sender subfolder is a group-only level,
    /// exactly as a normal download lays it out.
    /// Export is a copy: the hashed file stays. Only `convert`
    /// (Convert all, or Export and remove hashed) removes each
    /// hashed copy once its exported copy is verified by size.
    pub(crate) fn export_hashed(&mut self, convert: bool, cx: &mut Context<Self>) {
        let cache = self.cache_root();
        let Some(root) = self.download_root() else {
            natizap_ui::log_note("hashed export: no download folder could be named");
            return;
        };
        let account = self
            .account_folders
            .first()
            .cloned()
            .unwrap_or_else(|| "account".to_owned());
        let store_path = self.store_path.clone();
        let titles = self.titles.clone();
        let names = self.names.clone();
        let work = cx.background_spawn(async move {
            // Legacy index lines carry no direction and sender is
            // empty in one-to-one chats both ways (received was
            // exported into Sent); the store names it exactly.
            let store = crate::store::MessageStore::open_reading(&store_path).ok();
            let entries = super::media_index::read_entries(&cache);
            let total = entries.len();
            let mut done = 0usize;
            let mut copied = 0usize;
            let mut removed = 0usize;
            for entry in entries {
                done += 1;
                let from = cache.join(&entry.path);
                if !from.is_file() {
                    continue;
                }
                let from_me = entry.from_me.or_else(|| {
                    store.as_ref().and_then(|store| {
                        store
                            .message_from_me(&entry.chat, &entry.message_id)
                            .ok()
                            .flatten()
                    })
                });
                // Unknown direction (no store row) is received:
                // a group sender named means Download, and own
                // sent media reconciles into the store on open.
                let direction = if from_me == Some(true) {
                    "Sent"
                } else {
                    "Download"
                };
                // One folder per chat and date: the title the
                // chat has now, resolved by chat id, not the
                // title stored when this file landed.
                let chat = ChatId::new(&entry.chat);
                let chat_title = titles
                    .get(&chat)
                    .filter(|title| !title.is_empty())
                    .map(|title| title.to_string())
                    .or_else(|| {
                        names.get(&chat).and_then(|name| {
                            name.saved
                                .clone()
                                .or_else(|| name.business.clone())
                                .or_else(|| name.chosen.clone())
                        })
                    })
                    .unwrap_or_else(|| entry.chat_title.clone());
                // Same layout as a normal download: a sender
                // folder only inside a group, never one-to-one.
                let sender_folder = (chat.is_group() && !entry.sender.is_empty())
                    .then(|| number_folder_name(&ChatId::new(&entry.sender), None));
                let folder = kind_folder(
                    &root,
                    &account,
                    &chat_title,
                    entry.sent_at,
                    direction == "Sent",
                    ContentKind::from_label(&entry.kind).unwrap_or(ContentKind::Document),
                    sender_folder.as_deref(),
                );
                if std::fs::create_dir_all(&folder).is_err() {
                    continue;
                }
                let name = prefixed_name(
                    &file_name(&entry.name),
                    entry.sent_at,
                    ContentKind::Document,
                );
                let size = from.metadata().map(|meta| meta.len()).unwrap_or(0);
                // Re-export never duplicates: the same name at
                // the same size already there is this file. And
                // a copy an older export put in the wrong
                // direction folder (received in Sent) is removed
                // once the right copy stands.
                let wanted = folder.join(&name);
                let already = wanted
                    .metadata()
                    .is_ok_and(|meta| meta.len() == size && size > 0);
                let target = if already {
                    wanted
                } else {
                    free_name(&folder, &name)
                };
                if already
                    || (std::fs::copy(&from, &target).is_ok()
                        && target.metadata().is_ok_and(|meta| meta.len() == size))
                {
                    if from_me.is_some() {
                        let wrong = Some(
                            kind_folder(
                                &root,
                                &account,
                                &chat_title,
                                entry.sent_at,
                                direction != "Sent",
                                ContentKind::from_label(&entry.kind)
                                    .unwrap_or(ContentKind::Document),
                                sender_folder.as_deref(),
                            )
                            .join(&name),
                        )
                        .filter(|wrong| {
                            wrong
                                .metadata()
                                .is_ok_and(|meta| meta.len() == size && size > 0)
                        });
                        if let Some(wrong) = wrong {
                            let _ = std::fs::remove_file(wrong);
                        }
                    }
                    // A copy an older export left under the title
                    // stored at download time (a split folder of
                    // its own) goes once the grouped copy stands.
                    if chat_title != entry.chat_title {
                        let split = kind_folder(
                            &root,
                            &account,
                            &entry.chat_title,
                            entry.sent_at,
                            direction == "Sent",
                            ContentKind::from_label(&entry.kind).unwrap_or(ContentKind::Document),
                            sender_folder.as_deref(),
                        )
                        .join(&name);
                        if split != target
                            && split
                                .metadata()
                                .is_ok_and(|meta| meta.len() == size && size > 0)
                        {
                            let _ = std::fs::remove_file(split);
                        }
                    }
                    copied += 1;
                    // The exported copy joins the folder index, so
                    // it relinks on any device like a download.
                    let mut line = entry;
                    line.path = target
                        .strip_prefix(&root)
                        .map(|relative| {
                            relative
                                .components()
                                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                                .collect::<Vec<_>>()
                                .join("/")
                        })
                        .unwrap_or_default();
                    super::media_index::append(&root, &line);
                    if convert && std::fs::remove_file(&from).is_ok() {
                        removed += 1;
                        // An emptied hash-prefix folder goes too,
                        // so a converted cache leaves no shells.
                        if let Some(prefix) = from.parent() {
                            let _ = std::fs::remove_dir(prefix);
                        }
                    }
                }
                if done % 50 == 0 || done == total {
                    natizap_ui::log_note(&format!(
                        "hashed export: {done}/{total} checked, {copied} copied{}",
                        if convert {
                            ", hashed copies removed"
                        } else {
                            ""
                        }
                    ));
                }
            }
            (total, copied, removed)
        });
        cx.spawn(async move |this, cx| {
            let (total, copied, removed) = work.await;
            let _ = this.update(cx, |log, cx| {
                natizap_ui::log_note(&format!(
                    "hashed export done: {copied} of {total} files in normal folders{}",
                    if removed > 0 {
                        format!(", {removed} hashed copies removed")
                    } else {
                        ", hashed copies kept (export is a copy)".to_owned()
                    }
                ));
                log.restore_media_index(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// At startup, drops a stored choice naming the app's own media
    /// folder (the setting is rewritten without it, so it cannot
    /// come back), and notes the download root in use in the log,
    /// so where Sent and Download files go is never a guess.
    pub(super) fn check_download_folder(&mut self, cx: &mut Context<Self>) {
        if let Some(folder) = self.prefs.media_copies.clone()
            && is_own_media_folder(&folder, &self.media_dir)
        {
            self.prefs.media_copies = None;
            self.keep_prefs(cx);
            natizap_ui::log_note(&format!(
                "download folder {} is YAYAChats' own media folder, ignoring it; \
                 downloads go to the default folder instead",
                folder.display()
            ));
        }
        match self.download_root() {
            Some(root) => natizap_ui::log_note(&format!(
                "download folder in use: {} (then account, chat, date, Download or Sent)",
                root.display()
            )),
            None => natizap_ui::log_note(
                "download folder in use: none could be named, downloads stay in the media folder",
            ),
        }
        self.restore_media_index(cx);
    }

    /// Where downloads go: the chosen folder, else `YAYAChats` in the
    /// system's Downloads folder; nothing when neither the chosen
    /// folder nor a Downloads folder can be named, and downloads then
    /// stay in natizap's media folder.
    pub fn download_root(&self) -> Option<PathBuf> {
        self.download_folder()
            .map(Path::to_owned)
            .or_else(default_download_root)
    }

    /// Every root a download may already be in, the one in use first:
    /// choosing a folder, or stopping, does not orphan what the other
    /// root holds.
    pub fn download_roots(&self) -> Vec<PathBuf> {
        let mut roots = Vec::new();
        for root in [
            self.download_root(),
            default_download_root(),
            Some(self.cache_root()),
        ]
        .into_iter()
        .flatten()
        {
            if !roots.contains(&root) {
                roots.push(root);
            }
        }
        roots
    }

    /// This account's folders inside a download root, the one
    /// downloads go into first and the ones they may already be in
    /// after it; what an explicit log out deletes there, and only
    /// there, when the user asks for the downloads to go too.
    pub fn account_download_folders(&self) -> Vec<String> {
        self.account_folders.clone()
    }

    /// Sends every download from now on into `folder`, or back to the
    /// default `Downloads/YAYAChats` with `None`, and keeps the
    /// choice. The setting keeps its old key, so a folder chosen when
    /// it only held copies is now where downloads live. While a
    /// download-folder move runs or waits to resume, the choice is
    /// the move's to make: changing it by hand would leave the
    /// moved files under a root nothing looks in.
    pub fn set_download_folder(&mut self, folder: Option<PathBuf>, cx: &mut Context<Self>) {
        if self.move_blocks_setting() {
            natizap_ui::log_note(
                "download folder not changed: a move is running or waiting to resume",
            );
            return;
        }
        self.prefs.media_folder_chosen = true;
        self.apply_download_folder(folder, true, cx);
    }

    /// Whether a move running or kept to resume owns the
    /// download-folder setting for now.
    fn move_blocks_setting(&self) -> bool {
        match &self.download_move {
            Some(progress) => match progress.state {
                MoveState::Preparing | MoveState::Moving | MoveState::Finishing => true,
                MoveState::NotDone => progress.resumable,
                MoveState::Done => false,
            },
            None => false,
        }
    }

    /// Applies the download-folder choice and, with `keep`, keeps
    /// it in the settings file as usual. A finished move's note
    /// goes when the folder is chosen by hand again.
    fn apply_download_folder(
        &mut self,
        folder: Option<PathBuf>,
        keep: bool,
        cx: &mut Context<Self>,
    ) {
        // Picking the app's own media folder is picking no folder:
        // downloads belong in Downloads/YAYAChats, laid out by
        // account, chat and date, not loose in AppData.
        self.prefs.media_copies = match folder {
            Some(folder) if is_own_media_folder(&folder, &self.media_dir) => {
                natizap_ui::log_note(&format!(
                    "download folder {} is YAYAChats' own media folder, ignoring it; \
                     downloads go to the default folder instead",
                    folder.display()
                ));
                None
            }
            folder => folder,
        };
        if matches!(
            &self.download_move,
            Some(progress)
                if progress.state == MoveState::Done
                    || (progress.state == MoveState::NotDone && !progress.resumable)
        ) {
            self.download_move = None;
        }
        if keep {
            self.keep_prefs(cx);
        }
        if let Some(root) = self.download_root() {
            natizap_ui::log_note(&format!(
                "download folder in use: {} (then account, chat, date, Download or Sent)",
                root.display()
            ));
        }
        self.note_download_folder(cx);
        // A folder chosen for its files (pairing on a new device,
        // no backup) relinks them to their bubbles at once.
        self.restore_media_index(cx);
        cx.notify();
    }

    /// Tells whoever else keeps files in the download folder (the
    /// favorite stickers) where it is now.
    fn note_download_folder(&self, cx: &mut Context<Self>) {
        cx.emit(DownloadFolderChanged {
            root: self.download_root(),
            account: self.account_folders.first().cloned(),
        });
    }

    /// Where `fetch`'s file goes when it downloads: the chat's date
    /// folder's `Download` (or `Sent`, for this account's own media
    /// fetched again; a sticker's inside `Stickers` there), under
    /// its own name (the next free name when one is taken, never
    /// replacing a file). Only what opens once and is not kept
    /// stays in natizap's media folder, and so does a file while no
    /// root or account folder can be named yet — the guard on the
    /// chosen folder never covered those fallbacks, which is how
    /// new files kept landing in AppData beside a chosen folder;
    /// the log now says so instead of silence.
    /// The folder `fetch`'s file downloads into, without naming the
    /// file: computing a path (a sticker's sound beside it) must not
    /// log a download that is not happening.
    fn download_folder_for(&self, fetch: &Fetch) -> Option<PathBuf> {
        if fetch.view_once && !(fetch.origin.from_me && self.prefs.keep_view_once_sent) {
            return None;
        }
        self.kind_folder(
            &fetch.origin.chat,
            fetch.sent_at,
            fetch.origin.from_me,
            fetch.kind,
            fetch.origin.sender.as_ref(),
            fetch.sender_phone.as_ref(),
        )
    }

    pub(super) fn download_target(&self, fetch: &Fetch) -> PathBuf {
        if fetch.view_once && !(fetch.origin.from_me && self.prefs.keep_view_once_sent) {
            return fetch.path_in(&self.media_dir);
        }
        if self.hashed_storage() {
            return self.hashed_path(fetch);
        }
        let Some(folder) = self.download_folder_for(fetch) else {
            natizap_ui::log_note(
                "download kept in the media folder: no Download/Sent folder could be named \
                 (download root or account number unknown yet)",
            );
            return fetch.path_in(&self.media_dir);
        };
        let target = free_name(
            &folder,
            &prefixed_name(&fetch.save_name(), fetch.sent_at, fetch.kind),
        );
        if fetch.origin.from_me {
            natizap_ui::log_note(&format!(
                "own media downloading into the Sent folder: {}",
                target.display()
            ));
        }
        target
    }

    /// The chat's `Sent` folder for a message sent at `sent_at`,
    /// where a copy of what was sent is kept once WhatsApp accepts
    /// it; nothing while no root or account folder is known, and
    /// view-once media is copied there only while the keep setting is on.
    pub(super) fn sent_folder(
        &self,
        chat: &ChatId,
        sent_at: i64,
        kind: ContentKind,
    ) -> Option<PathBuf> {
        self.kind_folder(chat, sent_at, true, kind, None, None)
    }

    /// Where a file about to be sent is written first: its chat's
    /// `Sent` folder (a sticker's `Sent/Stickers`) under `name`,
    /// the next free name when one is taken, reserved by creating
    /// it so two files sent at once under one name cannot land on
    /// each other; the writer fills the reserved file. Nothing
    /// while no folder can be named, or for view-once media the
    /// keep setting says not to keep: the caller then writes
    /// natizap's media folder, as before, and says so in the log.
    /// Writing the sent file here, instead of in the media folder
    /// with a copy made after acceptance, is what keeps new sent
    /// files out of AppData.
    pub(super) fn sent_target(
        &mut self,
        chat: &ChatId,
        sent_at: i64,
        kind: ContentKind,
        view_once: bool,
        name: &str,
        cx: &mut Context<Self>,
    ) -> Option<PathBuf> {
        if view_once && !self.prefs.keep_view_once_sent {
            return None;
        }
        if self.hashed_storage() {
            // Seeded by chat, time and name, numbered until free:
            // the content hash is not known before the writer fills it.
            for attempt in 0..100 {
                let target =
                    self.hashed_seed_path(&format!("{}|{sent_at}|{name}|{attempt}", chat.as_str()));
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).ok()?;
                }
                match std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&target)
                {
                    Ok(_) => return Some(target),
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                    Err(_) => return None,
                }
            }
            return None;
        }
        self.refresh_own_account(cx);
        let folder = self.sent_folder(chat, sent_at, kind)?;
        std::fs::create_dir_all(&folder).ok()?;
        let name = prefixed_name(&file_name(name), sent_at, kind);
        let mut target = free_name(&folder, &name);
        // Reserve the name: another file sent under it in the same
        // moment must take the next free name, not overwrite this.
        for _ in 0..100 {
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&target)
            {
                Ok(_) => return Some(target),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    target = free_name(&folder, &name);
                }
                Err(_) => return None,
            }
        }
        None
    }

    /// Where a sticker's sound lives: beside the sticker file
    /// itself, in its `Download/Stickers` or `Sent/Stickers`
    /// folder once it downloads there, or beside the copy already
    /// on disk wherever that is.
    pub(super) fn sticker_sound_path(&self, fetch: &Fetch) -> Option<PathBuf> {
        let base = self.saved_file(fetch).unwrap_or_else(|| {
            self.download_folder_for(fetch)
                .map(|folder| folder.join(fetch.save_name()))
                .unwrap_or_else(|| fetch.path_in(&self.media_dir))
        });
        fetch.sound_path_in(base.parent()?)
    }

    /// What keeping a copy of a file about to be sent to `chat`
    /// will do, decided before WhatsApp is asked and carried out
    /// by [`SentCopy::keep`] once it accepts: copy `kept` into
    /// the chat's `Sent` folder under `name` (the file's own name
    /// when none is given), or skip, with the reason said, so a
    /// missing copy is never silent. The account is refreshed
    /// first: its number may only have become known since
    /// connecting, and deciding from the stale empty folders
    /// dropped every copy until the next download or reconnect.
    #[expect(
        clippy::too_many_arguments,
        reason = "one sent file's parts, gathered by the send paths"
    )]
    pub(super) fn sent_copy(
        &mut self,
        chat: &ChatId,
        sent_at: i64,
        kind: ContentKind,
        view_once: bool,
        kept: Option<PathBuf>,
        name: Option<String>,
        cx: &mut Context<Self>,
    ) -> SentCopy {
        if view_once && !self.prefs.keep_view_once_sent {
            return SentCopy::Skip("view-once media is not kept (setting off)");
        }
        let Some(kept) = kept else {
            return SentCopy::Skip("the file is not downloaded on this computer");
        };
        if !kept.exists() {
            return SentCopy::Skip("the local file is missing");
        }
        if self.hashed_storage() {
            let size = kept.metadata().map(|meta| meta.len()).unwrap_or(0);
            let target =
                self.hashed_seed_path(&format!("{}|{size}|{}", kept.display(), chat.as_str()));
            let folder = target
                .parent()
                .map(Path::to_owned)
                .unwrap_or_else(|| self.cache_root());
            let name = target
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "file".to_owned());
            return SentCopy::Copy {
                kept,
                folder,
                plain_name: name.clone(),
                name,
            };
        }
        self.refresh_own_account(cx);
        if self.download_root().is_none() {
            return SentCopy::Skip("no download folder could be named");
        }
        if self.account_folders.is_empty() {
            return SentCopy::Skip("the account number is not known yet");
        }
        let Some(folder) = self.sent_folder(chat, sent_at, kind) else {
            return SentCopy::Skip("no Sent folder could be named");
        };
        let name = name
            .filter(|name| !name.trim().is_empty())
            .or_else(|| {
                kept.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| "file".to_owned());
        let plain_name = file_name(&name);
        let name = prefixed_name(&plain_name, sent_at, kind);
        SentCopy::Copy {
            kept,
            folder,
            name,
            plain_name,
        }
    }

    /// The folder for one kind of file in one chat on one date:
    /// root, account, chat, the local date, then `Sent` or
    /// `Download`, and in a group one deeper, under whoever sent it.
    /// A date that cannot be read keeps `Sent`/`Download` straight
    /// in the chat's folder, never a
    /// 1970 folder. Nothing while the account's number is not known
    /// yet, rather than mixing accounts in one folder or creating
    /// a name folder beside the number one.
    fn kind_folder(
        &self,
        chat: &ChatId,
        sent_at: i64,
        from_me: bool,
        kind: ContentKind,
        sender: Option<&ChatId>,
        sender_phone: Option<&ChatId>,
    ) -> Option<PathBuf> {
        let root = self.download_root()?;
        let account = self.account_folders.first()?;
        let sender = self.sender_folder(chat, from_me, sender, sender_phone);
        Some(kind_folder(
            &root,
            account,
            &self.chat_title(chat),
            sent_at,
            from_me,
            kind,
            sender.as_deref(),
        ))
    }

    /// The folder a group's file goes under inside `Download` or
    /// `Sent`: the sender's saved name, else their number, else
    /// their address, made safe for a folder name. This account's
    /// own files go under its own number. Nothing in a one-to-one
    /// chat, whose layout stays exactly as it was, and nothing
    /// while the account's number is not known yet.
    fn sender_folder(
        &self,
        chat: &ChatId,
        from_me: bool,
        sender: Option<&ChatId>,
        sender_phone: Option<&ChatId>,
    ) -> Option<String> {
        if !chat.is_group() {
            return None;
        }
        if from_me {
            return self.account_folders.first().cloned();
        }
        let sender = sender?;
        Some(sender_folder_name(&self.names, sender, sender_phone))
    }

    /// Every folder a sender may already have files under, best
    /// first: the folder new files land in, then the number and
    /// address folders a file landed in before a saved name (or a
    /// LID pairing) was known, so learning either never orphans
    /// what is already there or downloads it again.
    fn sender_folders(
        &self,
        chat: &ChatId,
        from_me: bool,
        sender: Option<&ChatId>,
        sender_phone: Option<&ChatId>,
    ) -> Vec<String> {
        let Some(primary) = self.sender_folder(chat, from_me, sender, sender_phone) else {
            return Vec::new();
        };
        let mut folders = vec![primary];
        if !from_me && let Some(sender) = sender {
            for alternative in [
                number_folder_name(sender, sender_phone),
                file_name(sender.as_str()),
            ]
            .into_iter()
            .chain(sender_phone.map(|phone| file_name(phone.as_str())))
            {
                if !folders.contains(&alternative) {
                    folders.push(alternative);
                }
            }
        }
        folders
    }

    /// `fetch`'s file in a download root, once it downloaded there:
    /// its chat/date/kind folder first, then the older layouts,
    /// under the account's number and its legacy name alike, in the
    /// root in use and the other root, and last where they went
    /// before each account got its own folder; so files already there
    /// keep being found and opened where they are, and nothing is
    /// moved or deleted. A document's own name can belong to another
    /// document, so a document is trusted here only when the file's
    /// size also matches the message's; names carrying their message
    /// (photos, videos, voice notes) are trusted by name alone. A
    /// numbered or `- Copy` twin of the same size counts too, so a
    /// copy an earlier repeat download left stops the next one.
    pub(super) fn in_download_folder(&self, fetch: &Fetch) -> Option<PathBuf> {
        if fetch.view_once && !(fetch.origin.from_me && self.prefs.keep_view_once_sent) {
            return None;
        }
        // The hashed cache is looked in whatever the current
        // choice: switching back to folders must not orphan or
        // re-download what the cache already holds.
        let hashed = self.hashed_path(fetch);
        if hashed.is_file() {
            return Some(hashed);
        }
        let senders = self.sender_folders(
            &fetch.origin.chat,
            fetch.origin.from_me,
            fetch.origin.sender.as_ref(),
            fetch.sender_phone.as_ref(),
        );
        let title = self.chat_title(&fetch.origin.chat);
        let found = candidate_folders(
            &self.download_roots(),
            &self.account_folders,
            &title,
            fetch.sent_at,
            fetch.origin.from_me,
            fetch.kind,
            &senders,
            self.download_folder(),
        )
        .into_iter()
        .find_map(|folder| downloaded_in(&folder, fetch));
        // A sender renamed since the file landed sits under the old
        // saved name, which nothing here can still name: the other
        // sender folders beside this date's `Download`/`Sent` are
        // looked in too (a document still needs its size to match),
        // so a rename never downloads the file a second time.
        found.or_else(|| {
            if !fetch.origin.chat.is_group() {
                return None;
            }
            self.download_roots().iter().find_map(|root| {
                self.account_folders.iter().find_map(|account| {
                    let plain = kind_folder(
                        root,
                        account,
                        &title,
                        fetch.sent_at,
                        fetch.origin.from_me,
                        fetch.kind,
                        None,
                    );
                    let kind_dir = if fetch.kind == ContentKind::Sticker {
                        plain.parent()?.to_owned()
                    } else {
                        plain
                    };
                    let mut subfolders: Vec<PathBuf> = std::fs::read_dir(&kind_dir)
                        .ok()?
                        .flatten()
                        .map(|entry| entry.path())
                        .filter(|path| path.is_dir())
                        .collect();
                    subfolders.sort();
                    subfolders.into_iter().find_map(|folder| {
                        let folder = if fetch.kind == ContentKind::Sticker {
                            folder.join("Stickers")
                        } else {
                            folder
                        };
                        downloaded_in(&folder, fetch)
                    })
                })
            })
        })
    }

    /// How the download-folder move is going or went, while it
    /// shows in the settings.
    pub(crate) fn download_move(&self) -> Option<&MoveProgress> {
        self.download_move.as_ref()
    }

    /// Where a download-folder move is kept until it is done,
    /// beside the chat settings in this account's data folder.
    fn move_job_path(&self) -> PathBuf {
        self.settings_path.with_file_name("download-move.conf")
    }

    /// Why a move to `new_root` from `old_root` cannot run, when
    /// it cannot.
    fn move_problem(&self, new_root: &Path, old_root: Option<&Path>) -> Option<String> {
        if is_own_media_folder(new_root, &self.media_dir) {
            return Some("that is YAYAChats' own media folder".to_owned());
        }
        if let Some(old_root) = old_root
            && new_root != old_root
            && (new_root.starts_with(old_root) || old_root.starts_with(new_root))
        {
            return Some("choose a folder outside the current download folder".to_owned());
        }
        None
    }

    /// Moves this account's files into `new_root`, off the UI
    /// thread, as a kept job (see `move_job`): the account/chat/
    /// date/`Download`-`Sent` folders from the root in use as
    /// they are, and — reorganized into that same shape by their
    /// recorded chat, date and direction — the sent, downloaded
    /// and sticker files still in natizap's own media folder.
    /// Progress shows in the settings as it goes; closing the app
    /// mid-move resumes it on the next start; the setting
    /// switches to `new_root` only once every file moved and the
    /// recorded paths point at them (picking the root already in
    /// use just sweeps the media folder into it), and until then
    /// new downloads still go to the old root.
    pub(crate) fn move_download_folder(&mut self, new_root: PathBuf, cx: &mut Context<Self>) {
        if self.move_blocks_setting() {
            // A kept move resumes instead of a second one starting.
            self.resume_download_move(cx);
            return;
        }
        self.refresh_own_account(cx);
        let old_root = self.download_root();
        if let Some(reason) = self.move_problem(&new_root, old_root.as_deref()) {
            self.download_move = Some(MoveProgress::not_done(new_root, reason, false));
            cx.notify();
            return;
        }
        if self.account_folders.is_empty() {
            self.download_move = Some(MoveProgress::not_done(
                new_root,
                "the account number is not known yet".to_owned(),
                false,
            ));
            cx.notify();
            return;
        }
        // The chat titles and the senders' saved names planning
        // names folders by, kept with the job so a resumed plan
        // names the same folders.
        let chats: HashSet<&ChatId> = self
            .titles
            .keys()
            .chain(self.names.keys())
            .chain(
                self.threads
                    .values()
                    .flat_map(|thread| thread.open.addresses.iter()),
            )
            .collect();
        let titles = chats
            .into_iter()
            .map(|chat| (chat.as_str().to_owned(), self.chat_title(chat)))
            .collect();
        // A group's files go under their sender, named by the name
        // saved for them: that name is kept here, since the store a
        // resumed plan reads does not hold it. A sender with none is
        // named by their number or address, which their own record
        // carries.
        let senders = self
            .names
            .iter()
            .filter_map(|(address, name)| {
                name.saved
                    .as_deref()
                    .map(|saved| (address.as_str().to_owned(), file_name(saved)))
            })
            .collect();
        let job = MoveJob::new(
            old_root,
            new_root.clone(),
            self.account_folders.clone(),
            self.prefs.keep_view_once_sent,
            titles,
            senders,
        );
        self.download_move = Some(MoveProgress::preparing(new_root, true));
        cx.notify();
        self.spawn_move(job, false, cx);
    }

    /// Resumes a download-folder move kept from an earlier run,
    /// when there is one: at startup, and from the settings'
    /// Resume button after a run ended not done.
    pub(crate) fn resume_download_move(&mut self, cx: &mut Context<Self>) {
        if matches!(
            self.download_move.as_ref().map(|progress| progress.state),
            Some(MoveState::Preparing | MoveState::Moving | MoveState::Finishing)
        ) {
            return;
        }
        let job_path = self.move_job_path();
        if !job_path.exists() {
            return;
        }
        self.download_move = Some(MoveProgress::preparing(
            self.download_root().unwrap_or_default(),
            true,
        ));
        cx.notify();
        let (updates, watching) = async_channel::unbounded();
        let (store_path, media_dir) = (self.store_path.clone(), self.media_dir.clone());
        cx.background_spawn(async move {
            let send = |progress: MoveProgress| {
                let _ = updates.try_send(Some(progress));
            };
            match MoveJob::read(&job_path) {
                Ok(None) => {
                    let _ = updates.try_send(None);
                }
                Ok(Some(job)) => {
                    if is_own_media_folder(&job.new_root, &media_dir) {
                        send(MoveProgress::not_done(
                            job.new_root.clone(),
                            "that is YAYAChats' own media folder".to_owned(),
                            false,
                        ));
                    } else if let Some(old_root) = &job.old_root
                        && job.new_root != *old_root
                        && (job.new_root.starts_with(old_root)
                            || old_root.starts_with(&job.new_root))
                    {
                        send(MoveProgress::not_done(
                            job.new_root.clone(),
                            "choose a folder outside the current download folder".to_owned(),
                            false,
                        ));
                    } else {
                        move_run::execute(
                            job,
                            &job_path,
                            &store_path,
                            &media_dir,
                            true,
                            &mut |progress| send(progress),
                        );
                    }
                }
                Err(reason) => send(MoveProgress::not_done(PathBuf::new(), reason, false)),
            }
        })
        .detach();
        self.watch_move(watching, cx);
    }

    /// Stops a download-folder move that ended not done, leaving
    /// every file where it is: the kept job goes, so the folder
    /// can be chosen by hand again and nothing resumes. A move
    /// still running cannot be stopped this way; closing the app
    /// and stopping it after the resume attempt is the way out.
    pub(crate) fn cancel_download_move(&mut self, cx: &mut Context<Self>) {
        if matches!(
            self.download_move.as_ref().map(|progress| progress.state),
            Some(MoveState::Preparing | MoveState::Moving | MoveState::Finishing)
        ) {
            return;
        }
        let job_path = self.move_job_path();
        let removing = cx.background_spawn(async move {
            for path in [job_path.clone(), job_path.with_extension("part")] {
                match std::fs::remove_file(&path) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error),
                }
            }
            Ok(())
        });
        cx.spawn(async move |this, cx| {
            let result = removing.await;
            let _ = this.update(cx, |log, cx| {
                match result {
                    Ok(()) => log.download_move = None,
                    Err(error) => {
                        if let Some(progress) = &mut log.download_move {
                            progress.error =
                                Some(format!("the kept move could not be stopped: {error}"));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Runs `job` off the UI thread, its progress watched here so
    /// closing the settings cannot lose the move or its result.
    fn spawn_move(&mut self, job: MoveJob, persisted: bool, cx: &mut Context<Self>) {
        let (updates, watching) = async_channel::unbounded();
        let (job_path, store_path, media_dir) = (
            self.move_job_path(),
            self.store_path.clone(),
            self.media_dir.clone(),
        );
        cx.background_spawn(async move {
            move_run::execute(
                job,
                &job_path,
                &store_path,
                &media_dir,
                persisted,
                &mut |progress| {
                    let _ = updates.try_send(Some(progress));
                },
            );
        })
        .detach();
        self.watch_move(watching, cx);
    }

    /// Applies a running move's progress as it arrives; the
    /// finishing one switches the setting (see
    /// [`Self::finish_download_move`]).
    fn watch_move(
        &mut self,
        watching: async_channel::Receiver<Option<MoveProgress>>,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            while let Ok(update) = watching.recv().await {
                let applied = this.update(cx, |log, cx| match update {
                    Some(progress) => log.note_move_progress(progress, cx),
                    None => {
                        log.download_move = None;
                        cx.notify();
                    }
                });
                if applied.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn note_move_progress(&mut self, progress: MoveProgress, cx: &mut Context<Self>) {
        let finishing = progress.state == MoveState::Finishing
            && self
                .download_move
                .as_ref()
                .is_none_or(|before| before.state != MoveState::Finishing);
        self.download_move = Some(progress.clone());
        cx.notify();
        if finishing {
            self.finish_download_move(progress, cx);
        }
    }

    /// Every file moved and the recorded paths point at them:
    /// switch the setting to the new root, keep it durably, and
    /// only then remove the kept job. Closing the app anywhere in
    /// here leaves the job, and the resume finishes the switch.
    fn finish_download_move(&mut self, progress: MoveProgress, cx: &mut Context<Self>) {
        self.apply_download_folder(Some(progress.new_root.clone()), false, cx);
        let settings_path = self.settings_path.clone();
        let text = self.prefs.format();
        let job_path = self.move_job_path();
        let writing = cx.background_spawn(async move {
            move_job::write_durable(&settings_path, &text)?;
            for path in [job_path.clone(), job_path.with_extension("part")] {
                match std::fs::remove_file(&path) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error),
                }
            }
            Ok(())
        });
        cx.spawn(async move |this, cx| {
            let result = writing.await;
            let _ = this.update(cx, |log, cx| {
                log.download_move = Some(match result {
                    Ok(()) => MoveProgress {
                        state: MoveState::Done,
                        resumable: false,
                        ..progress
                    },
                    Err(error) => MoveProgress {
                        state: MoveState::NotDone,
                        error: Some(format!(
                            "the new download folder could not be kept: {error}"
                        )),
                        resumable: true,
                        ..progress
                    },
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// Learns the account's phone number (its canonical download
    /// folder) and name (a legacy folder to look in) from the
    /// connection.
    pub(super) fn refresh_own_account(&mut self, cx: &mut Context<Self>) {
        if let Some(me) = self.protocol.read(cx).me() {
            let before = self.account_folders.first().cloned();
            self.account_folders = updated_account_folders(
                &self.account_folders,
                me.name.as_deref(),
                Some(me.phone.as_str()),
            );
            if self.account_folders.first().cloned() != before {
                self.note_download_folder(cx);
            }
        }
    }

    /// What `chat` is called: its title when it is on screen, else
    /// what the chat list calls it (a group's name, open or not),
    /// else what the person is called, else its number.
    pub(super) fn chat_title(&self, chat: &ChatId) -> String {
        if let Some(open) = self
            .threads
            .values()
            .map(|thread| &thread.open)
            .find(|open| open.addresses.contains(chat))
        {
            return open.title.to_string();
        }
        if let Some(title) = self.titles.get(chat).filter(|title| !title.is_empty()) {
            return title.to_string();
        }
        self.names
            .get(chat)
            .and_then(|name| {
                name.saved
                    .clone()
                    .or_else(|| name.business.clone())
                    .or_else(|| name.chosen.clone())
            })
            .or_else(|| chat.phone_number().map(|number| format!("+{number}")))
            // A person chat WhatsApp addresses by LID and never paired
            // has neither: the list calls it "Unknown contact", and so
            // does this, rather than showing the bare address.
            .unwrap_or_else(|| {
                if chat.is_group() {
                    "Group".to_owned()
                } else {
                    "Unknown contact".to_owned()
                }
            })
    }
}

/// Whether `folder` is natizap's own media folder or the data
/// folder holding it — this account's `media_dir`, anything
/// inside it, the folder above it (`.../natizap`,
/// `.../accounts/<n>`, whose downloads would still land in
/// AppData beside the stores), or another account's or install's
/// (`.../natizap/media`, `.../accounts/<n>/media`, anything
/// inside those) — and so can never be the chosen download
/// folder. The guard once named only `media` itself, so picking
/// the data folder passed it and downloads stayed in AppData. A
/// folder merely called `media` elsewhere is the user's to
/// choose.
fn is_own_media_folder(folder: &Path, media_dir: &Path) -> bool {
    if folder == media_dir
        || folder.starts_with(media_dir)
        || media_dir.parent().is_some_and(|data| folder == data)
    {
        return true;
    }
    if let (Ok(folder), Ok(media)) = (folder.canonicalize(), media_dir.canonicalize())
        && (folder == media
            || folder.starts_with(&media)
            || media.parent().is_some_and(|data| folder == data))
    {
        return true;
    }
    let parts: Vec<String> = folder
        .components()
        .filter_map(|part| match part {
            std::path::Component::Normal(name) => Some(name.to_string_lossy().to_lowercase()),
            _ => None,
        })
        .collect();
    parts
        .windows(2)
        .any(|pair| (pair[0] == "natizap" || pair[0] == "yayachats") && pair[1] == "media")
        || parts
            .windows(3)
            .any(|three| three[0] == "accounts" && three[2] == "media")
        || parts.last().is_some_and(|last| last == "natizap")
        || (parts.len() >= 2
            && parts[parts.len() - 2] == "roaming"
            && parts[parts.len() - 1] == "yayachats")
        || (parts.len() >= 3
            && parts[parts.len() - 3] == "natizap"
            && parts[parts.len() - 2] == "accounts")
}

/// The default download root: `YAYAChats` in the system's Downloads
/// folder — the known folder on Windows, `~/Downloads` on Linux and
/// macOS — or in the home folder's `Downloads` when the system names
/// no Downloads folder.
fn default_download_root() -> Option<PathBuf> {
    default_root(dirs::download_dir(), dirs::home_dir())
}

/// [`default_download_root`] from the folders the system named.
fn default_root(downloads: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
    downloads
        .map(|downloads| downloads.join("YAYAChats"))
        .or_else(|| home.map(|home| home.join("Downloads").join("YAYAChats")))
}

/// Every folder a chat's downloads may already be in, best first:
/// the account/chat/date/`Download`-or-`Sent` layout in use now
/// (in a group, under each folder its sender may have landed in
/// first and straight in the kind folder after them, so what
/// landed before the sender level, a saved name or a LID pairing
/// keeps being found), then the account/date/`Download`-or-`Sent` layout
/// without the chat, then the older account/chat/date and
/// account/chat layouts, the root in use before the other and the
/// account's folder in use before its number and earlier names
/// throughout, and the pre-account layout (straight in the chosen
/// folder) last. That layout only ever existed in a chosen folder,
/// never in the default root, where a folder beside the accounts
/// is another account's. Nothing is moved: older files keep being
/// found where they are.
#[expect(
    clippy::too_many_arguments,
    reason = "one file's places, as the layouts name them"
)]
fn candidate_folders(
    roots: &[PathBuf],
    accounts: &[String],
    chat: &str,
    sent_at: i64,
    from_me: bool,
    kind: ContentKind,
    senders: &[String],
    chosen: Option<&Path>,
) -> Vec<PathBuf> {
    let mut folders = Vec::new();
    for root in roots {
        for account in accounts {
            for sender in senders.iter().map(Some).chain([None]) {
                let folder = kind_folder(
                    root,
                    account,
                    chat,
                    sent_at,
                    from_me,
                    kind,
                    sender.map(String::as_str),
                );
                if !folders.contains(&folder) {
                    folders.push(folder);
                }
            }
        }
    }
    for root in roots {
        for account in accounts {
            let folder = chatless_kind_folder(root, account, sent_at, from_me);
            if !folders.contains(&folder) {
                folders.push(folder);
            }
        }
    }
    for dated_folder in [true, false] {
        for root in roots {
            for account in accounts {
                let folder = download_folder(root, account, chat);
                let folder = if dated_folder {
                    dated(folder, sent_at)
                } else {
                    folder
                };
                if !folders.contains(&folder) {
                    folders.push(folder);
                }
            }
        }
    }
    if let Some(chosen) = chosen {
        let legacy = chosen.join(file_name(chat));
        if !folders.contains(&legacy) {
            folders.push(legacy);
        }
    }
    folders
}

/// A chat's folder in a download root: the account's folder first,
/// then the chat's name, as a path a file can live under on any
/// system. The date and kind folders live inside it now; files
/// from before date folders sit in it itself.
fn download_folder(root: &Path, account: &str, chat: &str) -> PathBuf {
    root.join(account).join(file_name(chat))
}

/// One kind of file's folder in a download root: the account's
/// folder, the chat's folder inside it, the message's local date
/// inside that (or the chat's folder itself when the date cannot
/// be read), then `Sent` for this account's own media or
/// `Download` for what arrived, with a sticker's inside
/// `Stickers` there so they do not bury the photos and files.
/// A group's files go one deeper still, inside a folder named by
/// `sender`, so one member's files do not bury another's; a
/// sticker's `Stickers` folder sits inside that sender folder.
fn kind_folder(
    root: &Path,
    account: &str,
    chat: &str,
    sent_at: i64,
    from_me: bool,
    kind: ContentKind,
    sender: Option<&str>,
) -> PathBuf {
    let folder = dated(download_folder(root, account, chat), sent_at).join(if from_me {
        "Sent"
    } else {
        "Download"
    });
    let folder = match sender.filter(|sender| !sender.is_empty()) {
        Some(sender) => folder.join(sender),
        _ => folder,
    };
    if kind == ContentKind::Sticker {
        folder.join("Stickers")
    } else {
        folder
    }
}

/// The folder a group's file goes under, by who sent it: the name
/// saved for them, else their number, else their address, made safe
/// for a folder name on any system. `phone` is the address their
/// number is read from, which WhatsApp sends beside a LID, so a
/// person it knows both by LID and by number lands in one folder,
/// never two.
fn sender_folder_name(
    names: &HashMap<ChatId, PersonName>,
    sender: &ChatId,
    phone: Option<&ChatId>,
) -> String {
    let phone = phone.unwrap_or(sender);
    [sender, phone]
        .into_iter()
        .find_map(|address| names.get(address).and_then(|name| name.saved.as_deref()))
        .map_or_else(|| number_folder_name(sender, Some(phone)), file_name)
}

/// The folder a sender's address names on its own: the number it
/// carries, written the way the account's folder is (`+` and
/// digits), else the address itself, made safe for a folder name.
/// A LID carries no number, so its files are named by the number
/// beside it when there is one.
fn number_folder_name(sender: &ChatId, phone: Option<&ChatId>) -> String {
    phone
        .unwrap_or(sender)
        .phone_number()
        .and_then(|number| phone_folder_name(&number))
        .unwrap_or_else(|| file_name(sender.as_str()))
}

/// One kind of file's folder in the layout without the chat level:
/// the account's folder, the message's local date inside it, then
/// `Sent` or `Download`. Looked in for files already there, never
/// written to now.
fn chatless_kind_folder(root: &Path, account: &str, sent_at: i64, from_me: bool) -> PathBuf {
    dated(root.join(account), sent_at).join(if from_me { "Sent" } else { "Download" })
}

/// Keeping a copy of what was sent, once WhatsApp accepts it:
/// the copy to make, or why none is made. Every outcome is
/// logged by [`SentCopy::keep`], so a file missing from its
/// `Sent` folder always has its reason in the log.
#[derive(Debug, Clone)]
pub(super) enum SentCopy {
    Copy {
        kept: PathBuf,
        folder: PathBuf,
        name: String,
        /// The name without the date-time prefix: a copy kept
        /// under it before prefixes counts, never duplicated.
        plain_name: String,
    },
    Skip(&'static str),
}

impl SentCopy {
    /// Whether no copy was decided only because the file is not on
    /// this computer yet (a forward of undownloaded media): the
    /// caller can fetch it once WhatsApp accepts the forward and
    /// decide again, instead of the Sent copy being lost.
    pub(super) fn needs_fetch(&self) -> bool {
        matches!(
            self,
            Self::Skip("the file is not downloaded on this computer")
        )
    }

    /// Makes the copy, or logs why there is none. Blocking file
    /// work: run off the UI thread. A failed copy only logs; the
    /// message itself is already sent.
    pub(super) fn keep(&self) {
        let _ = self.keep_target();
    }

    /// As `keep`, saying where the copy landed: a sent
    /// sticker's sound must be materialized beside that copy
    /// too, not only beside the shelf file (fix335).
    pub(super) fn keep_target(&self) -> Option<PathBuf> {
        match self {
            Self::Copy {
                kept,
                folder,
                name,
                plain_name,
            } => match copy_sent(kept, folder, name, plain_name) {
                Ok(target) => {
                    tracing::info!(path = %target.display(), "sent file kept in the Sent folder");
                    // tracing goes to a console a Windows release
                    // does not have; the log file is where a report
                    // can confirm the exact Sent path.
                    natizap_ui::log_note(&format!(
                        "sent file kept in the Sent folder: {}",
                        target.display()
                    ));
                    Some(target)
                }
                Err(error) => {
                    tracing::warn!(
                        %error,
                        from = %kept.display(),
                        folder = %folder.display(),
                        "sent file not copied to the Sent folder"
                    );
                    natizap_ui::log_note(&format!(
                        "sent file not copied to the Sent folder {}: {error}",
                        folder.display()
                    ));
                    None
                }
            },
            Self::Skip(reason) => {
                tracing::warn!(reason, "sent file not copied to the Sent folder");
                natizap_ui::log_note(&format!(
                    "sent file not copied to the Sent folder: {reason}"
                ));
                None
            }
        }
    }
}

/// Copies a sent file into its `Sent` folder under `name`, the
/// next free name when one is taken, never replacing a file, and
/// says where it landed. The copy is in addition to the file the
/// bubble reads, which stays where it is. A file already in that
/// folder (the same chat's sent media forwarded again) is left
/// as the one copy, not duplicated beside itself.
pub(super) fn copy_sent(
    kept: &Path,
    folder: &Path,
    name: &str,
    plain_name: &str,
) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(folder)?;
    if let (Some(parent), Ok(folder_real)) = (kept.parent(), folder.canonicalize())
        && parent
            .canonicalize()
            .is_ok_and(|parent| parent == folder_real)
    {
        return Ok(kept.to_owned());
    }
    // A copy already kept under this name (or a numbered twin) at
    // the same size is the copy: pressing the message again must
    // not pile up another one beside it.
    // The folder new copies land in, and where a copy kept before
    // the sender level sits: straight in `Sent`, or in its
    // `Stickers` for a sticker. Either counts, never duplicated.
    let mut places = vec![folder.to_owned()];
    if let Some(parent) = folder.parent() {
        places.push(parent.to_owned());
        if folder.file_name().is_some_and(|name| name == "Stickers")
            && let Some(grandparent) = parent.parent()
        {
            places.push(grandparent.join("Stickers"));
        }
    }
    if let Ok(kept_size) = std::fs::metadata(kept).map(|meta| meta.len())
        && let Some(existing) = places.iter().find_map(|place| {
            [name, plain_name]
                .into_iter()
                .find_map(|candidate| same_size_twin(place, &file_name(candidate), kept_size))
        })
    {
        return Ok(existing);
    }
    let target = free_name(folder, &file_name(name));
    std::fs::copy(kept, &target)?;
    Ok(target)
}

/// `folder` with the message's date folder inside it, or `folder`
/// itself when the date cannot be read.
fn dated(folder: PathBuf, sent_at: i64) -> PathBuf {
    match date_folder_name(sent_at) {
        Some(date) => folder.join(date),
        None => folder,
    }
}

/// A message's date folder name, `YYYY-MM-DD` in local time, from
/// when it was sent in Unix seconds; nothing when that moment
/// cannot be read as a local date. Zero and before is no date at
/// all, not the first of January 1970.
fn date_folder_name(sent_at: i64) -> Option<String> {
    if sent_at <= 0 {
        return None;
    }
    Local
        .timestamp_opt(sent_at, 0)
        .single()
        .map(|sent| sent.format("%Y-%m-%d").to_string())
}

/// `fetch`'s file already in `folder`: its exact name, or a numbered
/// or `- Copy` twin of the same size. A document needs the size to
/// match as well as the name; other kinds carry their message id in
/// the name, so the exact name alone is proof.
fn downloaded_in(folder: &Path, fetch: &Fetch) -> Option<PathBuf> {
    let size = fetch.media.size.filter(|size| *size > 0);
    // The prefixed name new downloads land under, and the plain
    // name files downloaded before prefixes keep: either, and a
    // numbered/`- Copy` twin of either at the same size, counts
    // as already downloaded, so nothing downloads twice.
    let plain = fetch.save_name();
    let prefixed = prefixed_name(&plain, fetch.sent_at, fetch.kind);
    // A dangerous file blocked on open stands renamed
    // `name.exe.blocked` (fix551): it is this download, so it
    // counts as already here — looking only for the plain name
    // missed it and downloaded a second plain copy beside the
    // blocked one (fix562).
    let blocked_prefixed = format!("{prefixed}.blocked");
    let blocked_plain = format!("{plain}.blocked");
    for name in [&prefixed, &plain, &blocked_prefixed, &blocked_plain] {
        let exact = folder.join(name);
        if exact.exists()
            && (fetch.kind != ContentKind::Document
                || size.is_none_or(|size| file_size(&exact) == Some(size)))
        {
            return Some(exact);
        }
    }
    size.and_then(|size| {
        [&prefixed, &plain, &blocked_prefixed, &blocked_plain]
            .into_iter()
            .find_map(|name| same_size_twin(folder, name, size))
    })
}

/// `name` prefixed with its message's local date and time,
/// `YYYY-MM-DD_HH-MM-SS_name.ext`, so a `Download` or `Sent`
/// folder sorts by when each file was sent. Applied once: a
/// name already carrying such a prefix (a sent file forwarded
/// on, a copy kept again) keeps it as it is, never doubled.
/// Stickers keep their plain names, and a message time that
/// cannot be read adds no prefix rather than a 1970 one. The
/// chat still shows the file's original name; only the name on
/// disk carries the prefix.
fn prefixed_name(name: &str, sent_at: i64, kind: ContentKind) -> String {
    if kind == ContentKind::Sticker || has_datetime_prefix(name) {
        return name.to_owned();
    }
    match datetime_prefix(sent_at) {
        Some(prefix) => format!("{prefix}{name}"),
        None => name.to_owned(),
    }
}

/// The fixed sending date-time part of a download's file name,
/// `YYYY-MM-DD_HH-MM-SS_` in local time: rename (fix262) locks
/// this part and lets the user edit only what follows it.
pub(super) fn datetime_prefix(sent_at: i64) -> Option<String> {
    if sent_at <= 0 {
        return None;
    }
    Local
        .timestamp_opt(sent_at, 0)
        .single()
        .map(|sent| format!("{}_", sent.format("%Y-%m-%d_%H-%M-%S")))
}

/// Whether `name` already starts with a `YYYY-MM-DD_HH-MM-SS_`
/// prefix.
pub(super) fn has_datetime_prefix(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() > 20
        && [4, 7].iter().all(|at| bytes[*at] == b'-')
        && bytes[10] == b'_'
        && [13, 16].iter().all(|at| bytes[*at] == b'-')
        && bytes[19] == b'_'
        && [0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15, 17, 18]
            .iter()
            .all(|at| bytes[*at].is_ascii_digit())
}

/// A file in `folder` named `name`, or a numbered/`- Copy` twin of
/// it, whose size is exactly `size`; the exact name first.
fn same_size_twin(folder: &Path, name: &str, size: u64) -> Option<PathBuf> {
    let exact = folder.join(name);
    if file_size(&exact) == Some(size) {
        return Some(exact);
    }
    let mut twins: Vec<PathBuf> = std::fs::read_dir(folder)
        .ok()?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.file_name()
                .and_then(|file| file.to_str())
                .is_some_and(|file| is_twin_name(file, name))
                && file_size(path) == Some(size)
        })
        .collect();
    twins.sort();
    twins.into_iter().next()
}

fn file_size(path: &Path) -> Option<u64> {
    std::fs::metadata(path)
        .ok()
        .filter(|meta| meta.is_file())
        .map(|meta| meta.len())
}

/// Whether `file` is a numbered or `- Copy` twin of `name`:
/// `plan (2).pdf`, `plan - Copy.pdf`, `plan - Copy (2).pdf`.
fn is_twin_name(file: &str, name: &str) -> bool {
    if file == name {
        return false;
    }
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, format!(".{extension}")),
        _ => (name, String::new()),
    };
    let Some(rest) = file
        .strip_suffix(&extension)
        .and_then(|file| file.strip_prefix(stem))
    else {
        return false;
    };
    let numbered = |rest: &str| {
        rest.strip_prefix(" (")
            .and_then(|rest| rest.strip_suffix(')'))
            .is_some_and(|number| number.parse::<u32>().is_ok_and(|number| number >= 2))
    };
    numbered(rest)
        || rest == " - Copy"
        || rest
            .strip_prefix(" - Copy")
            .is_some_and(|rest| numbered(rest))
}

/// `folder`/`name`, or the next free name beside it: a file already
/// there is never replaced.
fn free_name(folder: &Path, name: &str) -> PathBuf {
    free_name_where(folder, name, &|path| path.exists())
}

/// [`free_name`] where `taken` also says a name is spoken for, as
/// a planned destination is before its file moves.
fn free_name_where(folder: &Path, name: &str, taken: &dyn Fn(&Path) -> bool) -> PathBuf {
    let wanted = Path::new(name);
    let stem = wanted.file_stem().map_or_else(
        || name.to_owned(),
        |stem| stem.to_string_lossy().into_owned(),
    );
    let extension = wanted
        .extension()
        .map(|extension| format!(".{}", extension.to_string_lossy()));
    let mut target = folder.join(name);
    let mut copy = 1;
    while taken(&target) {
        copy += 1;
        target = folder.join(format!(
            "{stem} ({copy}){}",
            extension.as_deref().unwrap_or_default()
        ));
    }
    target
}

/// An account's download folders, the one downloads go into first and
/// the ones they may already be in after it. The canonical folder is
/// the account's phone number (`+` and digits), the same folder
/// status copies and call recordings already use, so one account
/// never gets two folders. Its account name follows only as a place
/// to look: downloads once landed under the name, and those files
/// keep being found and read where they are — never moved or
/// deleted by this — but the name folder is never created again.
/// While the number is not known yet there is no account folder at
/// all, rather than a name folder a later number would duplicate;
/// downloads then stay in natizap's media folder, as they did while
/// neither was known.
pub(super) fn account_folders(name: Option<&str>, phone: Option<&str>) -> Vec<String> {
    let Some(number) = phone.and_then(phone_folder_name) else {
        return Vec::new();
    };
    let mut folders = vec![number];
    if let Some(legacy) = name.and_then(name_folder_name)
        && !folders.contains(&legacy)
    {
        folders.push(legacy);
    }
    folders
}

/// [`account_folders`] once the connection names the account, keeping
/// the folders it went by before — an earlier name above all — as
/// places to look after the canonical number folder, so a rename
/// orphans nothing and nothing new lands under a name.
fn updated_account_folders(
    before: &[String],
    name: Option<&str>,
    phone: Option<&str>,
) -> Vec<String> {
    let mut folders = account_folders(name, phone);
    if folders.is_empty() {
        // The number is not known yet: keep looking where downloads
        // already are, but name no folder to write into.
        return before
            .iter()
            .filter(|folder| folder.starts_with('+'))
            .cloned()
            .collect();
    }
    for folder in before {
        if !folders.contains(folder) {
            folders.push(folder.clone());
        }
    }
    folders
}

/// An account name as the legacy folder downloads once landed
/// under, or nothing when it holds no
/// character a folder name can keep (only spaces, dots or what a path
/// cannot hold), so it is not a place to look either.
fn name_folder_name(name: &str) -> Option<String> {
    let usable = name
        .chars()
        .any(|c| !c.is_control() && !c.is_whitespace() && c != '.' && !"/\\:*?\"<>|".contains(c));
    usable.then(|| file_name(name))
}

/// An account's download folder name from its phone number, however
/// it was written (`+55 11 98765-4321` or the address's digits): the
/// digits with their `+`, so every writing names the same folder.
fn phone_folder_name(raw: &str) -> Option<String> {
    let digits: String = raw.chars().filter(char::is_ascii_digit).collect();
    (!digits.is_empty()).then(|| format!("+{digits}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_the_next_free_name_without_replacing_a_file() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("natizap-folder-{}", std::process::id()));
        let chat = root.join(file_name("Ana / work: \"plans\""));
        std::fs::create_dir_all(&chat)?;

        let first = free_name(&chat, "plan.pdf");
        std::fs::write(&first, b"first")?;
        let second = free_name(&chat, "plan.pdf");

        assert_eq!(chat.file_name(), Some("Ana _ work_ _plans_".as_ref()));
        assert_eq!(first.file_name(), Some("plan.pdf".as_ref()));
        assert_eq!(second.file_name(), Some("plan (2).pdf".as_ref()));
        assert_eq!(std::fs::read(&first)?, b"first");
        std::fs::remove_dir_all(&root)
    }

    #[test]
    fn a_same_size_twin_counts_as_already_downloaded() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("natizap-twin-{}", std::process::id()));
        let folder = root.join("Sent");
        std::fs::create_dir_all(&folder)?;
        std::fs::write(folder.join("plan - Copy.xls"), b"12345")?;
        std::fs::write(folder.join("plan (2).xls"), b"123")?;
        std::fs::write(folder.join("other.xls"), b"12345")?;

        assert!(is_twin_name("plan (2).xls", "plan.xls"));
        assert!(is_twin_name("plan - Copy.xls", "plan.xls"));
        assert!(is_twin_name("plan - Copy (3).xls", "plan.xls"));
        assert!(!is_twin_name("plan.xls", "plan.xls"));
        assert!(!is_twin_name("plan (1).xls", "plan.xls"));
        assert!(!is_twin_name("plans (2).xls", "plan.xls"));
        assert_eq!(
            same_size_twin(&folder, "plan.xls", 5),
            Some(folder.join("plan - Copy.xls"))
        );
        assert_eq!(same_size_twin(&folder, "plan.xls", 4), None);

        // Keeping a Sent copy that is already there makes no second.
        let kept = root.join("kept.xls");
        std::fs::write(&kept, b"12345")?;
        assert_eq!(
            copy_sent(&kept, &folder, "plan.xls", "plan.xls")?,
            folder.join("plan - Copy.xls")
        );
        std::fs::remove_dir_all(&root)
    }

    #[test]
    fn new_files_carry_the_message_date_and_time_once() -> std::io::Result<()> {
        use chrono::TimeZone as _;

        let sent_at = Local
            .with_ymd_and_hms(2026, 12, 18, 14, 53, 43)
            .single()
            .expect("the test time exists")
            .timestamp();
        assert_eq!(
            prefixed_name("report.pdf", sent_at, ContentKind::Document),
            "2026-12-18_14-53-43_report.pdf"
        );
        // Once only, stickers plain, no readable time no prefix.
        assert_eq!(
            prefixed_name(
                "2026-12-18_14-53-43_report.pdf",
                sent_at,
                ContentKind::Document
            ),
            "2026-12-18_14-53-43_report.pdf"
        );
        assert_eq!(
            prefixed_name("sticker.webp", sent_at, ContentKind::Sticker),
            "sticker.webp"
        );
        assert_eq!(
            prefixed_name("report.pdf", 0, ContentKind::Document),
            "report.pdf"
        );
        // Same second, same name: the next free name, never a replace.
        let root = std::env::temp_dir().join(format!("natizap-prefix-{}", std::process::id()));
        std::fs::create_dir_all(&root)?;
        let name = prefixed_name("report.pdf", sent_at, ContentKind::Document);
        std::fs::write(root.join(&name), b"first")?;
        assert_eq!(
            free_name(&root, &name).file_name(),
            Some("2026-12-18_14-53-43_report (2).pdf".as_ref())
        );
        // A plain-named copy from before prefixes counts as kept:
        // keeping the prefixed copy makes no second file.
        let kept = root.join("source/kept.pdf");
        std::fs::create_dir_all(root.join("source"))?;
        std::fs::write(&kept, b"12345")?;
        std::fs::write(root.join("plan.pdf"), b"12345")?;
        assert_eq!(
            copy_sent(&kept, &root, "2026-12-18_14-53-43_plan.pdf", "plan.pdf")?,
            root.join("plan.pdf")
        );
        std::fs::remove_dir_all(&root)
    }

    #[test]
    fn lays_downloads_out_by_account_then_chat_then_date_then_kind() {
        use chrono::TimeZone as _;

        let sent_at = Local
            .with_ymd_and_hms(2026, 12, 13, 9, 30, 0)
            .single()
            .expect("the test time exists")
            .timestamp();
        // A chosen folder holds the account's folder straight inside
        // it; the default root is YAYAChats in Downloads. Received
        // media lands in the chat and date's Download, sent in its
        // Sent; a chat name is made safe for a path.
        let chosen = kind_folder(
            Path::new("/chosen"),
            "Mahmoud",
            "Family / home",
            sent_at,
            false,
            ContentKind::Photo,
            None,
        );
        assert_eq!(
            chosen,
            Path::new("/chosen/Mahmoud/Family _ home/2026-12-13/Download")
        );
        let chosen_sent = kind_folder(
            Path::new("/chosen"),
            "Mahmoud",
            "Family",
            sent_at,
            true,
            ContentKind::Photo,
            None,
        );
        assert_eq!(
            chosen_sent,
            Path::new("/chosen/Mahmoud/Family/2026-12-13/Sent")
        );
        let default = default_root(Some(PathBuf::from("/home/ana/Downloads")), None)
            .expect("a Downloads folder was named");
        assert_eq!(default, Path::new("/home/ana/Downloads/YAYAChats"));
        let default = kind_folder(
            &default,
            "+260971234567",
            "Family",
            sent_at,
            false,
            ContentKind::Photo,
            None,
        );
        assert_eq!(
            default,
            Path::new("/home/ana/Downloads/YAYAChats/+260971234567/Family/2026-12-13/Download")
        );
        // No Downloads folder named: the home folder's Downloads.
        assert_eq!(
            default_root(None, Some(PathBuf::from("/home/ana"))),
            Some(PathBuf::from("/home/ana/Downloads/YAYAChats"))
        );
        assert_eq!(default_root(None, None), None);
        // No date known: the kind folder in the chat's folder
        // itself, never 1970.
        let undated = kind_folder(
            Path::new("/chosen"),
            "Mahmoud",
            "Family",
            0,
            true,
            ContentKind::Photo,
            None,
        );
        assert_eq!(undated, Path::new("/chosen/Mahmoud/Family/Sent"));
        // Stickers land in Stickers inside Download or Sent.
        assert_eq!(
            kind_folder(
                Path::new("/chosen"),
                "Mahmoud",
                "Family",
                sent_at,
                false,
                ContentKind::Sticker,
                None
            ),
            Path::new("/chosen/Mahmoud/Family/2026-12-13/Download/Stickers")
        );
        assert_eq!(
            kind_folder(
                Path::new("/chosen"),
                "Mahmoud",
                "Family",
                sent_at,
                true,
                ContentKind::Sticker,
                None
            ),
            Path::new("/chosen/Mahmoud/Family/2026-12-13/Sent/Stickers")
        );
        // A group's file goes one folder deeper, under its sender;
        // this account's own sent files under its own number.
        assert_eq!(
            kind_folder(
                Path::new("/chosen"),
                "Mahmoud",
                "Family",
                sent_at,
                false,
                ContentKind::Photo,
                Some("+260971234567")
            ),
            Path::new("/chosen/Mahmoud/Family/2026-12-13/Download/+260971234567")
        );
        assert_eq!(
            kind_folder(
                Path::new("/chosen"),
                "Mahmoud",
                "Family",
                sent_at,
                true,
                ContentKind::Photo,
                Some("+260971234567")
            ),
            Path::new("/chosen/Mahmoud/Family/2026-12-13/Sent/+260971234567")
        );
        // A sticker's Stickers folder sits inside its sender's.
        assert_eq!(
            kind_folder(
                Path::new("/chosen"),
                "Mahmoud",
                "Family",
                sent_at,
                false,
                ContentKind::Sticker,
                Some("+260971234567")
            ),
            Path::new("/chosen/Mahmoud/Family/2026-12-13/Download/+260971234567/Stickers")
        );
    }

    #[test]
    fn copies_sent_media_without_replacing_a_file() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("natizap-sent-{}", std::process::id()));
        let kept = root.join("kept.jpg");
        std::fs::create_dir_all(&root)?;
        std::fs::write(&kept, b"sent bytes")?;
        let folder = root.join("Mahmoud/Family/2026-12-14/Sent");

        let first = copy_sent(&kept, &folder, "photo.jpg", "photo.jpg")?;
        let second = copy_sent(&kept, &folder, "photo.jpg", "photo.jpg")?;

        assert_eq!(first, folder.join("photo.jpg"));
        // Same file kept again: the copy already there is the
        // copy, no numbered duplicate beside it.
        assert_eq!(second, first);
        assert_eq!(std::fs::read(&first)?, b"sent bytes");
        // The bubble's own copy stays where it was.
        assert_eq!(std::fs::read(&kept)?, b"sent bytes");
        // Forwarding the kept copy to the same chat again keeps
        // the one file, not a numbered duplicate beside it.
        assert_eq!(copy_sent(&first, &folder, "photo.jpg", "photo.jpg")?, first);
        assert_eq!(std::fs::read_dir(&folder)?.count(), 1);
        std::fs::remove_dir_all(&root)
    }

    #[test]
    fn the_apps_own_media_folder_is_never_the_download_folder() {
        let media = Path::new("/home/pc/AppData/Roaming/natizap/media");
        // Stored as the choice, it is ignored, inside it too, and
        // another account's media folder likewise.
        assert!(is_own_media_folder(media, media));
        assert!(is_own_media_folder(&media.join("channels"), media));
        assert!(is_own_media_folder(
            Path::new("/home/pc/AppData/Roaming/natizap/accounts/2/media"),
            media
        ));
        // The data folder holding it too: picking it passed the
        // old guard and downloads stayed in AppData.
        assert!(is_own_media_folder(
            Path::new("/home/pc/AppData/Roaming/natizap"),
            media
        ));
        assert!(is_own_media_folder(
            Path::new("/home/pc/AppData/Roaming/natizap/accounts/2"),
            media
        ));
        // The default and a folder the user really chose stand,
        // a plain `media` folder of their own included.
        assert!(!is_own_media_folder(
            Path::new("/home/pc/Downloads/YAYAChats"),
            media
        ));
        assert!(!is_own_media_folder(Path::new("/home/pc/media"), media));
        assert!(!is_own_media_folder(
            Path::new("/home/pc/WhatsApp files"),
            media
        ));
    }

    #[test]
    fn only_an_undownloaded_forward_asks_to_be_fetched_into_sent() {
        assert!(SentCopy::Skip("the file is not downloaded on this computer").needs_fetch());
        assert!(!SentCopy::Skip("view-once media is never kept").needs_fetch());
        assert!(
            !SentCopy::Copy {
                kept: PathBuf::from("/kept.jpg"),
                folder: PathBuf::from("/chosen/Mahmoud/Family/2026-12-14/Sent"),
                name: "IMG_1234.jpg".into(),
                plain_name: "IMG_1234.jpg".into(),
            }
            .needs_fetch()
        );
    }

    #[test]
    fn names_the_account_folder_by_number_and_keeps_the_name_to_look_in() {
        // The number is the one canonical folder downloads go into,
        // however it was written; the account name follows only as a
        // place to look for what landed under it before.
        assert_eq!(
            account_folders(Some("Mahmoud / work"), Some("+260 97 123-4567")),
            ["+260971234567", "Mahmoud _ work"]
        );
        assert_eq!(
            account_folders(None, Some("+260 97 123-4567")),
            ["+260971234567"]
        );
        // A name no folder can be called is no place to look either.
        assert_eq!(
            account_folders(Some("  ...  "), Some("260971234567")),
            ["+260971234567"]
        );
        // While the number is not known there is no account folder
        // to write into, so a name folder is never created for a
        // later number folder to duplicate.
        assert_eq!(account_folders(Some("Mahmoud"), None), Vec::<String>::new());
        assert_eq!(account_folders(None, Some("")), Vec::<String>::new());
        assert_eq!(account_folders(None, None), Vec::<String>::new());
        // An earlier name stays a place to look after a rename, after
        // the number and the current name.
        assert_eq!(
            updated_account_folders(
                &["Mahmoud".into(), "+260971234567".into()],
                Some("M. Ahmed"),
                Some("+260971234567"),
            ),
            ["+260971234567", "M. Ahmed", "Mahmoud"]
        );
    }
    #[test]
    fn looks_where_downloads_already_are() {
        use chrono::TimeZone as _;

        let sent_at = Local
            .with_ymd_and_hms(2026, 12, 13, 9, 30, 0)
            .single()
            .expect("the test time exists")
            .timestamp();
        let roots = vec![
            PathBuf::from("/chosen"),
            PathBuf::from("/home/ana/Downloads/YAYAChats"),
        ];
        let accounts = vec!["+260971234567".to_owned(), "Mahmoud".to_owned()];
        assert_eq!(
            candidate_folders(
                &roots,
                &accounts,
                "Family",
                sent_at,
                false,
                ContentKind::Photo,
                &[],
                Some(Path::new("/chosen"))
            ),
            [
                // The layout in use now first, both roots and both
                // account folders, then the layout without the chat,
                // then the older chat layouts.
                PathBuf::from("/chosen/+260971234567/Family/2026-12-13/Download"),
                PathBuf::from("/chosen/Mahmoud/Family/2026-12-13/Download"),
                PathBuf::from(
                    "/home/ana/Downloads/YAYAChats/+260971234567/Family/2026-12-13/Download"
                ),
                PathBuf::from("/home/ana/Downloads/YAYAChats/Mahmoud/Family/2026-12-13/Download",),
                PathBuf::from("/chosen/+260971234567/2026-12-13/Download"),
                PathBuf::from("/chosen/Mahmoud/2026-12-13/Download"),
                PathBuf::from("/home/ana/Downloads/YAYAChats/+260971234567/2026-12-13/Download"),
                PathBuf::from("/home/ana/Downloads/YAYAChats/Mahmoud/2026-12-13/Download"),
                PathBuf::from("/chosen/+260971234567/Family/2026-12-13"),
                PathBuf::from("/chosen/Mahmoud/Family/2026-12-13"),
                PathBuf::from("/home/ana/Downloads/YAYAChats/+260971234567/Family/2026-12-13"),
                PathBuf::from("/home/ana/Downloads/YAYAChats/Mahmoud/Family/2026-12-13"),
                PathBuf::from("/chosen/+260971234567/Family"),
                PathBuf::from("/chosen/Mahmoud/Family"),
                PathBuf::from("/home/ana/Downloads/YAYAChats/+260971234567/Family"),
                PathBuf::from("/home/ana/Downloads/YAYAChats/Mahmoud/Family"),
                // Before each account got its own folder, in the
                // chosen folder only.
                PathBuf::from("/chosen/Family"),
            ]
        );
        // With no folder chosen there is no pre-account layout to
        // look in: a folder beside the accounts in the default root
        // is another account's, never this chat's.
        let folders = candidate_folders(
            &roots[1..],
            &accounts,
            "Family",
            sent_at,
            true,
            ContentKind::Photo,
            &[],
            None,
        );
        // Own media is looked for in the chat's Sent first and the
        // chatless Sent after it, never in Download.
        assert_eq!(
            folders.first(),
            Some(&PathBuf::from(
                "/home/ana/Downloads/YAYAChats/+260971234567/Family/2026-12-13/Sent"
            )),
            "{folders:?}"
        );
        assert!(
            folders.contains(&PathBuf::from(
                "/home/ana/Downloads/YAYAChats/+260971234567/2026-12-13/Sent"
            )),
            "{folders:?}"
        );
        assert!(
            !folders.iter().any(|folder| folder.ends_with("Download")),
            "{folders:?}"
        );
        assert!(
            !folders.contains(&PathBuf::from("/home/ana/Downloads/YAYAChats/Family")),
            "{folders:?}"
        );
        // A group's file is looked for under its sender first and
        // straight in the kind folder after it, so a file that
        // landed before the sender level keeps being found.
        let folders = candidate_folders(
            &roots[1..],
            &accounts,
            "Family",
            sent_at,
            false,
            ContentKind::Photo,
            &["+260971234567".to_owned()],
            None,
        );
        assert_eq!(
            &folders[..4],
            [
                PathBuf::from(
                    "/home/ana/Downloads/YAYAChats/+260971234567/Family/2026-12-13/Download/+260971234567"
                ),
                PathBuf::from(
                    "/home/ana/Downloads/YAYAChats/+260971234567/Family/2026-12-13/Download"
                ),
                PathBuf::from(
                    "/home/ana/Downloads/YAYAChats/Mahmoud/Family/2026-12-13/Download/+260971234567"
                ),
                PathBuf::from("/home/ana/Downloads/YAYAChats/Mahmoud/Family/2026-12-13/Download"),
            ],
            "{folders:?}"
        );
    }

    #[test]
    fn a_sender_lands_in_one_folder_by_saved_name_then_number() {
        let mut names = HashMap::new();
        let lid = ChatId::new("123456789012345@lid");
        let phone = ChatId::new("260971234567@s.whatsapp.net");
        // The name is saved under the phone address; the LID's files
        // use it too, made safe for a folder name.
        names.insert(
            phone.clone(),
            PersonName {
                saved: Some("Ana / work: plans".to_owned()),
                chosen: None,
                business: None,
                username: None,
            },
        );
        assert_eq!(
            sender_folder_name(&names, &lid, Some(&phone)),
            "Ana _ work_ plans"
        );
        // No saved name: the number, as the account's folder writes
        // it, so a LID and its number never make two folders.
        assert_eq!(
            sender_folder_name(&HashMap::new(), &lid, Some(&phone)),
            "+260971234567"
        );
        assert_eq!(
            sender_folder_name(&HashMap::new(), &phone, None),
            "+260971234567"
        );
        // A LID nobody paired with a number has neither: its address,
        // made safe, rather than the bare address with its `@`.
        assert_eq!(
            sender_folder_name(&HashMap::new(), &lid, None),
            "123456789012345@lid"
        );
    }
}

/// SHA-256 of `text`, hex: hashed-cache names for what has no
/// file hash yet.
fn hash_text(text: &str) -> String {
    use sha2::{Digest as _, Sha256};
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
