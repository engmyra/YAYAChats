//! Where downloads live: in the folder the user chose, or, with none
//! chosen, in `YAYAChats` inside the system's Downloads folder; in
//! either, one folder per account (named by its account name, or its
//! phone number while no name is known), in it one per chat, in
//! that one per message date (`YYYY-MM-DD`, local), and in that
//! `Download` for what arrived and `Sent` for what this account
//! sent, so their files can be found by who and when and outlive
//! natizap's own data. That folder is the primary place, not a
//! copy: the app reads, plays and opens the file from there. What is already in natizap's
//! media folder, under the account's number, or in the other root
//! (the default while a folder is chosen, and the other way round)
//! stays there and keeps being found.

use std::path::{Path, PathBuf};

use chrono::{Local, TimeZone as _};
use gpui::{AppContext as _, Context, Task};
use natizap_protocol::{ChatId, ContentKind};

use super::MessageLog;
use crate::export::file_name;
use crate::media::Fetch;
use crate::store::MessageStore;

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

    pub fn download_folder(&self) -> Option<&Path> {
        self.prefs
            .media_copies
            .as_deref()
            .filter(|folder| !is_own_media_folder(folder, &self.media_dir))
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
    }

    /// Where downloads go: the chosen folder, else `YAYAChats` in the
    /// system's Downloads folder; nothing when neither the chosen
    /// folder nor a Downloads folder can be named, and downloads then
    /// stay in natizap's media folder.
    pub(crate) fn download_root(&self) -> Option<PathBuf> {
        self.download_folder()
            .map(Path::to_owned)
            .or_else(default_download_root)
    }

    /// Every root a download may already be in, the one in use first:
    /// choosing a folder, or stopping, does not orphan what the other
    /// root holds.
    pub fn download_roots(&self) -> Vec<PathBuf> {
        let mut roots = Vec::new();
        for root in [self.download_root(), default_download_root()]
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
    /// it only held copies is now where downloads live.
    pub(crate) fn set_download_folder(&mut self, folder: Option<PathBuf>, cx: &mut Context<Self>) {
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
        self.keep_prefs(cx);
        if let Some(root) = self.download_root() {
            natizap_ui::log_note(&format!(
                "download folder in use: {} (then account, chat, date, Download or Sent)",
                root.display()
            ));
        }
    }

    /// Where `fetch`'s file goes when it downloads: the chat's date
    /// folder's `Download` (or `Sent`, for this account's own media
    /// fetched again), under its own name (the next free name when
    /// one is taken, never replacing a file), or natizap's media
    /// folder while no root or account folder is known. Stickers
    /// are not files to keep, and what opens only once must not be
    /// kept: both stay in the media folder.
    pub(super) fn download_target(&self, fetch: &Fetch) -> PathBuf {
        if fetch.kind == ContentKind::Sticker
            || (fetch.view_once && !(fetch.origin.from_me && self.prefs.keep_view_once_sent))
        {
            return fetch.path_in(&self.media_dir);
        }
        let chat = self.chat_title(&fetch.origin.chat);
        let Some(folder) = self.kind_folder(&chat, fetch.sent_at, fetch.origin.from_me) else {
            if fetch.origin.from_me {
                // Own media fetched again belongs in Sent; when no
                // folder can be named it stays in the media folder,
                // and the log says why instead of silence.
                natizap_ui::log_note(
                    "sent file not copied to the Sent folder: no Sent folder could be named \
                     (download root or account name/number unknown), kept in the media folder",
                );
            }
            return fetch.path_in(&self.media_dir);
        };
        let target = free_name(&folder, &fetch.save_name());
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
    pub(super) fn sent_folder(&self, chat: &ChatId, sent_at: i64) -> Option<PathBuf> {
        self.kind_folder(&self.chat_title(chat), sent_at, true)
    }

    /// What keeping a copy of a file about to be sent to `chat`
    /// will do, decided before WhatsApp is asked and carried out
    /// by [`SentCopy::keep`] once it accepts: copy `kept` into
    /// the chat's `Sent` folder under `name` (the file's own name
    /// when none is given), or skip, with the reason said, so a
    /// missing copy is never silent. The account is refreshed
    /// first: its name or number may only have become known since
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
        if kind == ContentKind::Sticker {
            return SentCopy::Skip("stickers are not kept as files");
        }
        let Some(kept) = kept else {
            return SentCopy::Skip("the file is not downloaded on this computer");
        };
        if !kept.exists() {
            return SentCopy::Skip("the local file is missing");
        }
        self.refresh_own_account(cx);
        if self.download_root().is_none() {
            return SentCopy::Skip("no download folder could be named");
        }
        if self.account_folders.is_empty() {
            return SentCopy::Skip("the account name and number are not known yet");
        }
        let Some(folder) = self.sent_folder(chat, sent_at) else {
            return SentCopy::Skip("no Sent folder could be named");
        };
        let name = name
            .filter(|name| !name.trim().is_empty())
            .or_else(|| {
                kept.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| "file".to_owned());
        SentCopy::Copy { kept, folder, name }
    }

    /// The folder for one kind of file in one chat on one date:
    /// root, account, chat, the local date, then `Sent` or
    /// `Download`. A date that cannot be read keeps
    /// `Sent`/`Download` straight in the chat's folder, never a
    /// 1970 folder. Nothing while neither the account's name nor
    /// number is known yet, rather than mixing accounts in one
    /// folder.
    fn kind_folder(&self, chat: &str, sent_at: i64, from_me: bool) -> Option<PathBuf> {
        let root = self.download_root()?;
        let account = self.account_folders.first()?;
        Some(kind_folder(&root, account, chat, sent_at, from_me))
    }

    /// `fetch`'s file in a download root, once it downloaded there:
    /// its chat/date/kind folder first, then the older layouts,
    /// under the account's name and its number alike, in the
    /// root in use and the other root, and last where they went
    /// before each account got its own folder; so files already there
    /// keep being found and opened where they are, and nothing is
    /// moved or deleted. A document's own name can belong to another
    /// document, so only names carrying their message (photos,
    /// videos, voice notes) are trusted here; a document is found by
    /// the path recorded when it downloaded.
    pub(super) fn in_download_folder(&self, fetch: &Fetch) -> Option<PathBuf> {
        if fetch.kind == ContentKind::Document
            || fetch.kind == ContentKind::Sticker
            || (fetch.view_once && !(fetch.origin.from_me && self.prefs.keep_view_once_sent))
        {
            return None;
        }
        candidate_folders(
            &self.download_roots(),
            &self.account_folders,
            &self.chat_title(&fetch.origin.chat),
            fetch.sent_at,
            fetch.origin.from_me,
            self.download_folder(),
        )
        .into_iter()
        .map(|folder| folder.join(fetch.save_name()))
        .find(|path| path.exists())
    }

    /// Moves this account's download folders (account, then chat,
    /// date, `Download`/`Sent`, as they are) from the root in use
    /// to `new_root`, off the UI thread, and points the recorded
    /// media paths in the store at the moved files, so messages
    /// open them in the new folder. A file whose name is already
    /// taken in the new folder is left where it is and counted,
    /// never replaced. The setting switches to `new_root` once
    /// the move succeeds; until then new downloads still go to
    /// the old root.
    pub(crate) fn move_download_folder(
        &mut self,
        new_root: PathBuf,
        cx: &mut Context<Self>,
    ) -> Task<Result<MoveReport, String>> {
        let old_root = self.download_root();
        let accounts = self.account_folders.clone();
        let store_path = self.store_path.clone();
        let own_media = is_own_media_folder(&new_root, &self.media_dir);
        let switching = new_root.clone();
        let moving = cx.background_spawn(async move {
            let Some(old_root) = old_root else {
                return Err("no download folder is in use to move from".to_owned());
            };
            if own_media {
                return Err("that is YAYAChats' own media folder".to_owned());
            }
            if new_root == old_root
                || new_root.starts_with(&old_root)
                || old_root.starts_with(&new_root)
            {
                return Err("choose a folder outside the current download folder".to_owned());
            }
            if accounts.is_empty() {
                return Err("the account name and number are not known yet".to_owned());
            }
            let mut report = MoveReport::default();
            let mut moved = Vec::new();
            for account in &accounts {
                move_tree(
                    &old_root.join(account),
                    &new_root.join(account),
                    &mut moved,
                    &mut report,
                );
            }
            if !moved.is_empty() {
                match MessageStore::open(&store_path)
                    .and_then(|mut store| store.repoint_media(&moved))
                {
                    Ok(rows) => report.repointed = rows,
                    Err(error) => {
                        tracing::warn!(%error, "could not point media paths at the moved folder");
                    }
                }
            }
            natizap_ui::log_note(&format!(
                "download folder move to {}: {} files moved, {} left (name taken), {} failed, {} recorded paths updated",
                new_root.display(),
                report.moved,
                report.left,
                report.failed,
                report.repointed
            ));
            Ok(report)
        });
        // The setting switches here, not in Settings, so closing
        // Settings while files move cannot leave the moved files
        // under a root nothing looks in.
        cx.spawn(async move |this, cx| {
            let result = moving.await;
            if result.is_ok() {
                let _ = this.update(cx, |log, cx| {
                    log.set_download_folder(Some(switching), cx);
                });
            }
            result
        })
    }

    /// Learns the account's name and phone number from the
    /// connection, for its download folder.
    pub(super) fn refresh_own_account(&mut self, cx: &mut Context<Self>) {
        if let Some(me) = self.protocol.read(cx).me() {
            self.account_folders = updated_account_folders(
                &self.account_folders,
                me.name.as_deref(),
                Some(me.phone.as_str()),
            );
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
            .and_then(|name| name.saved.clone().or_else(|| name.chosen.clone()))
            .or_else(|| chat.phone_number().map(|number| format!("+{number}")))
            .unwrap_or_else(|| chat.as_str().to_owned())
    }
}

/// What a download-folder move did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MoveReport {
    /// Files moved into the new root.
    pub(crate) moved: usize,
    /// Files left in the old root, their name already taken there.
    pub(crate) left: usize,
    /// Files that could not be moved.
    pub(crate) failed: usize,
    /// Recorded media paths in the store pointed at the new files.
    pub(crate) repointed: usize,
}

/// Moves every file under `from` to the same place under `to`,
/// keeping the account/chat/date/`Download`-`Sent` shape. A name
/// already taken in `to` is left in `from`, never replaced; a
/// folder left empty is removed. Moved `(was, now)` pairs are
/// gathered for the store's recorded paths.
fn move_tree(from: &Path, to: &Path, moved: &mut Vec<(PathBuf, PathBuf)>, report: &mut MoveReport) {
    let Ok(entries) = std::fs::read_dir(from) else {
        return;
    };
    if std::fs::create_dir_all(to).is_err() {
        report.failed += 1;
        return;
    }
    for entry in entries.flatten() {
        let was = entry.path();
        let now = to.join(entry.file_name());
        if was.is_dir() {
            move_tree(&was, &now, moved, report);
        } else if now.exists() {
            report.left += 1;
        } else if move_file(&was, &now) {
            report.moved += 1;
            moved.push((was, now));
        } else {
            report.failed += 1;
        }
    }
    // Only succeeds when the folder is empty now.
    let _ = std::fs::remove_dir(from);
}

/// Moves one file: renamed when the system allows, else copied,
/// checked by size, and only then removed from where it was, so
/// a failed copy never loses the file.
fn move_file(was: &Path, now: &Path) -> bool {
    if std::fs::rename(was, now).is_ok() {
        return true;
    }
    let copied = std::fs::copy(was, now).unwrap_or(0);
    let size = std::fs::metadata(was).map_or(0, |meta| meta.len());
    if copied == size && (size > 0 || now.exists()) {
        std::fs::remove_file(was).is_ok()
    } else {
        let _ = std::fs::remove_file(now);
        false
    }
}

/// Whether `folder` is natizap's own media folder — this
/// account's `media_dir`, anything inside it, or another
/// account's or install's (`.../natizap/media`,
/// `.../accounts/<n>/media`, anything inside those) — and so can
/// never be the chosen download folder. A folder merely called
/// `media` elsewhere is the user's to choose.
fn is_own_media_folder(folder: &Path, media_dir: &Path) -> bool {
    if folder == media_dir || folder.starts_with(media_dir) {
        return true;
    }
    if let (Ok(folder), Ok(media)) = (folder.canonicalize(), media_dir.canonicalize())
        && (folder == media || folder.starts_with(&media))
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
        .any(|pair| pair[0] == "natizap" && pair[1] == "media")
        || parts
            .windows(3)
            .any(|three| three[0] == "accounts" && three[2] == "media")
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
/// the account/chat/date/`Download`-or-`Sent` layout in use now,
/// then the account/date/`Download`-or-`Sent` layout without the
/// chat, then the older account/chat/date and account/chat
/// layouts, the root in use before the other and the account's
/// folder in use before its number and earlier names throughout,
/// and the pre-account layout (straight in the chosen folder)
/// last. That layout only ever existed in a chosen folder, never
/// in the default root, where a folder beside the accounts is
/// another account's. Nothing is moved: older files keep being
/// found where they are.
fn candidate_folders(
    roots: &[PathBuf],
    accounts: &[String],
    chat: &str,
    sent_at: i64,
    from_me: bool,
    chosen: Option<&Path>,
) -> Vec<PathBuf> {
    let mut folders = Vec::new();
    for root in roots {
        for account in accounts {
            let folder = kind_folder(root, account, chat, sent_at, from_me);
            if !folders.contains(&folder) {
                folders.push(folder);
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
/// `Download` for what arrived.
fn kind_folder(root: &Path, account: &str, chat: &str, sent_at: i64, from_me: bool) -> PathBuf {
    dated(download_folder(root, account, chat), sent_at).join(if from_me {
        "Sent"
    } else {
        "Download"
    })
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
        match self {
            Self::Copy { kept, folder, name } => match copy_sent(kept, folder, name) {
                Ok(target) => {
                    tracing::info!(path = %target.display(), "sent file kept in the Sent folder");
                    // tracing goes to a console a Windows release
                    // does not have; the log file is where a report
                    // can confirm the exact Sent path.
                    natizap_ui::log_note(&format!(
                        "sent file kept in the Sent folder: {}",
                        target.display()
                    ));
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
                }
            },
            Self::Skip(reason) => {
                tracing::warn!(reason, "sent file not copied to the Sent folder");
                natizap_ui::log_note(&format!(
                    "sent file not copied to the Sent folder: {reason}"
                ));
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
pub(super) fn copy_sent(kept: &Path, folder: &Path, name: &str) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(folder)?;
    if let (Some(parent), Ok(folder_real)) = (kept.parent(), folder.canonicalize())
        && parent
            .canonicalize()
            .is_ok_and(|parent| parent == folder_real)
    {
        return Ok(kept.to_owned());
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

/// `folder`/`name`, or the next free name beside it: a file already
/// there is never replaced.
fn free_name(folder: &Path, name: &str) -> PathBuf {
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
    while target.exists() {
        copy += 1;
        target = folder.join(format!(
            "{stem} ({copy}){}",
            extension.as_deref().unwrap_or_default()
        ));
    }
    target
}

/// An account's download folders, the one downloads go into first and
/// the ones they may already be in after it: its account name while
/// one is known, else its phone number, with the number kept as a
/// place to look so what downloaded under it is still found once a
/// name is known.
pub(super) fn account_folders(name: Option<&str>, phone: Option<&str>) -> Vec<String> {
    let mut folders = Vec::new();
    for folder in [
        account_folder_name(name, phone),
        phone.and_then(phone_folder_name),
    ]
    .into_iter()
    .flatten()
    {
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    folders
}

/// [`account_folders`] once the connection names the account, keeping
/// the folders it went by before — an earlier name, or the number
/// alone — as places to look, so a rename orphans nothing.
fn updated_account_folders(
    before: &[String],
    name: Option<&str>,
    phone: Option<&str>,
) -> Vec<String> {
    let mut folders = account_folders(name, phone);
    for folder in before {
        if !folders.contains(folder) {
            folders.push(folder.clone());
        }
    }
    folders
}

/// An account's download folder name: its account name, made safe for
/// a path, while one is known and can name a folder; else its phone
/// number. Nothing while neither is known.
fn account_folder_name(name: Option<&str>, phone: Option<&str>) -> Option<String> {
    name.and_then(name_folder_name)
        .or_else(|| phone.and_then(phone_folder_name))
}

/// An account name as a folder name, or nothing when it holds no
/// character a folder name can keep (only spaces, dots or what a path
/// cannot hold), so the number names the folder instead.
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
    fn moving_keeps_the_shape_and_never_replaces() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("natizap-move-{}", std::process::id()));
        let old = root
            .join("old")
            .join("Mahmoud")
            .join("Family")
            .join("2026-12-15");
        let new = root
            .join("new")
            .join("Mahmoud")
            .join("Family")
            .join("2026-12-15");
        std::fs::create_dir_all(old.join("Sent"))?;
        std::fs::create_dir_all(new.join("Sent"))?;
        std::fs::write(old.join("Sent").join("a.jpg"), b"a")?;
        std::fs::write(old.join("Sent").join("b.jpg"), b"old b")?;
        std::fs::write(new.join("Sent").join("b.jpg"), b"new b")?;
        let mut moved = Vec::new();
        let mut report = MoveReport::default();
        move_tree(
            &root.join("old").join("Mahmoud"),
            &root.join("new").join("Mahmoud"),
            &mut moved,
            &mut report,
        );
        assert_eq!((report.moved, report.left, report.failed), (1, 1, 0));
        assert_eq!(std::fs::read(new.join("Sent").join("a.jpg"))?, b"a");
        assert_eq!(std::fs::read(new.join("Sent").join("b.jpg"))?, b"new b");
        assert_eq!(std::fs::read(old.join("Sent").join("b.jpg"))?, b"old b");
        assert_eq!(moved.len(), 1);
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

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
        );
        assert_eq!(
            chosen,
            Path::new("/chosen/Mahmoud/Family _ home/2026-12-13/Download")
        );
        let chosen_sent = kind_folder(Path::new("/chosen"), "Mahmoud", "Family", sent_at, true);
        assert_eq!(
            chosen_sent,
            Path::new("/chosen/Mahmoud/Family/2026-12-13/Sent")
        );
        let default = default_root(Some(PathBuf::from("/home/ana/Downloads")), None)
            .expect("a Downloads folder was named");
        assert_eq!(default, Path::new("/home/ana/Downloads/YAYAChats"));
        let default = kind_folder(&default, "+260971234567", "Family", sent_at, false);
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
        let undated = kind_folder(Path::new("/chosen"), "Mahmoud", "Family", 0, true);
        assert_eq!(undated, Path::new("/chosen/Mahmoud/Family/Sent"));
    }

    #[test]
    fn copies_sent_media_without_replacing_a_file() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("natizap-sent-{}", std::process::id()));
        let kept = root.join("kept.jpg");
        std::fs::create_dir_all(&root)?;
        std::fs::write(&kept, b"sent bytes")?;
        let folder = root.join("Mahmoud/Family/2026-12-14/Sent");

        let first = copy_sent(&kept, &folder, "photo.jpg")?;
        let second = copy_sent(&kept, &folder, "photo.jpg")?;

        assert_eq!(first, folder.join("photo.jpg"));
        assert_eq!(second, folder.join("photo (2).jpg"));
        assert_eq!(std::fs::read(&first)?, b"sent bytes");
        // The bubble's own copy stays where it was.
        assert_eq!(std::fs::read(&kept)?, b"sent bytes");
        // Forwarding the kept copy to the same chat again keeps
        // the one file, not a numbered duplicate beside it.
        assert_eq!(copy_sent(&first, &folder, "photo.jpg")?, first);
        assert_eq!(std::fs::read_dir(&folder)?.count(), 2);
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
            }
            .needs_fetch()
        );
    }

    #[test]
    fn names_the_account_folder_by_name_else_number() {
        assert_eq!(
            account_folder_name(Some("Mahmoud / work"), Some("+260 97 123-4567")),
            Some("Mahmoud _ work".into())
        );
        assert_eq!(
            account_folder_name(None, Some("+260 97 123-4567")),
            Some("+260971234567".into())
        );
        // A name no folder can be called falls back to the number.
        assert_eq!(
            account_folder_name(Some("  ...  "), Some("260971234567")),
            Some("+260971234567".into())
        );
        assert_eq!(account_folder_name(Some("CON"), None), Some("CON_".into()));
        assert_eq!(account_folder_name(None, Some("")), None);
        assert_eq!(account_folder_name(None, None), None);
        // The number stays a place to look once a name is known, and
        // an earlier name stays one after a rename.
        assert_eq!(
            account_folders(Some("Mahmoud"), Some("+260971234567")),
            ["Mahmoud", "+260971234567"]
        );
        assert_eq!(
            updated_account_folders(
                &["Mahmoud".into(), "+260971234567".into()],
                Some("M. Ahmed"),
                Some("+260971234567"),
            ),
            ["M. Ahmed", "+260971234567", "Mahmoud"]
        );
        assert_eq!(account_folders(None, None), Vec::<String>::new());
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
        let accounts = vec!["Mahmoud".to_owned(), "+260971234567".to_owned()];
        assert_eq!(
            candidate_folders(
                &roots,
                &accounts,
                "Family",
                sent_at,
                false,
                Some(Path::new("/chosen"))
            ),
            [
                // The layout in use now first, both roots and both
                // account names, then the layout without the chat,
                // then the older chat layouts.
                PathBuf::from("/chosen/Mahmoud/Family/2026-12-13/Download"),
                PathBuf::from("/chosen/+260971234567/Family/2026-12-13/Download"),
                PathBuf::from("/home/ana/Downloads/YAYAChats/Mahmoud/Family/2026-12-13/Download"),
                PathBuf::from(
                    "/home/ana/Downloads/YAYAChats/+260971234567/Family/2026-12-13/Download",
                ),
                PathBuf::from("/chosen/Mahmoud/2026-12-13/Download"),
                PathBuf::from("/chosen/+260971234567/2026-12-13/Download"),
                PathBuf::from("/home/ana/Downloads/YAYAChats/Mahmoud/2026-12-13/Download"),
                PathBuf::from("/home/ana/Downloads/YAYAChats/+260971234567/2026-12-13/Download"),
                PathBuf::from("/chosen/Mahmoud/Family/2026-12-13"),
                PathBuf::from("/chosen/+260971234567/Family/2026-12-13"),
                PathBuf::from("/home/ana/Downloads/YAYAChats/Mahmoud/Family/2026-12-13"),
                PathBuf::from("/home/ana/Downloads/YAYAChats/+260971234567/Family/2026-12-13"),
                PathBuf::from("/chosen/Mahmoud/Family"),
                PathBuf::from("/chosen/+260971234567/Family"),
                PathBuf::from("/home/ana/Downloads/YAYAChats/Mahmoud/Family"),
                PathBuf::from("/home/ana/Downloads/YAYAChats/+260971234567/Family"),
                // Before each account got its own folder, in the
                // chosen folder only.
                PathBuf::from("/chosen/Family"),
            ]
        );
        // With no folder chosen there is no pre-account layout to
        // look in: a folder beside the accounts in the default root
        // is another account's, never this chat's.
        let folders = candidate_folders(&roots[1..], &accounts, "Family", sent_at, true, None);
        // Own media is looked for in the chat's Sent first and the
        // chatless Sent after it, never in Download.
        assert_eq!(
            folders.first(),
            Some(&PathBuf::from(
                "/home/ana/Downloads/YAYAChats/Mahmoud/Family/2026-12-13/Sent"
            )),
            "{folders:?}"
        );
        assert!(
            folders.contains(&PathBuf::from(
                "/home/ana/Downloads/YAYAChats/Mahmoud/2026-12-13/Sent"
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
    }
}
