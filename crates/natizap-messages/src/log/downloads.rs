//! Downloading attachments, opening, saving and copying them, and taking
//! stills of videos.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::Instant;

use gpui::{AppContext as _, ClipboardItem, Context, Image, ImageFormat, Task};
use natizap_playback::save_poster;
use natizap_protocol::{ActionError, ChatId, ContentKind, Media, Received};

use super::jobs::DownloadState;
use super::{
    DocumentReady, Input, MessageLog, OpenChat, RedownloadDone, SoundFailed, SoundReady,
};
use crate::first_page;
use crate::media::{Fetch, PosterJob, PosterSource};
use crate::message::{Delivery, Message, MessageChange};

/// A downloaded file, and the link it came from when its sender's phone
/// had to upload it again.
type Downloaded = (Vec<u8>, Option<String>);

/// What to do with an attachment once it is on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Then {
    /// Nothing: it was fetched on its own, to be shown.
    Keep,
    /// Nothing, but the reader pressed for it: it downloads whatever
    /// the automatic rules say, size, age and switches alike.
    Manual,
    /// Open it, as a click on it asked.
    Open,
    /// Copy it to where the user chose.
    SaveTo(PathBuf),
    /// Put the picture on the clipboard.
    CopyImage,
    /// Show it in the system's file manager.
    ShowInFolder,
    /// Open it with the system's app for it, sound included.
    OpenExternal(String),
    /// Play a sticker's sound in its bubble once both are on disk.
    PlaySound,
    /// Redownload the original (fix479, fix534): the download
    /// lands in a temp file beside `old`, is size-verified, and
    /// is then kept beside `old` under a fresh name — both
    /// copies stay, nothing is overwritten. Any failure keeps
    /// `old` untouched.
    Redownload {
        old: PathBuf,
        expected_size: Option<u64>,
    },
}

/// Extensions that run code when opened (fix551): never opened
/// direct; renamed `.blocked`, shown in folder, right-click
/// "Remove block" renames back to the real extension.
pub(crate) fn dangerous_extension(name: &str) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    let stem = lower.strip_suffix(".blocked").unwrap_or(&lower);
    let ext = stem.rsplit('.').next()?;
    matches!(ext, "exe"|"bat"|"cmd"|"com"|"scr"|"pif"|"js"|"jse"|"vbs"|"vbe"|"wsf"|"wsh"|"ps1"|"psm1"|"msi"|"msp"|"jar"|"lnk"|"url"|"hta"|"cpl"|"dll"|"reg"|"inf"|"scf"|"gadget"|"application"|"appref-ms"|"msc"|"msh"|"msh1"|"msh2"|"psc1"|"psc2"|"py"|"pyc"|"rb"|"sh")
        .then(|| ext.to_owned())
}
fn same_size(a: &Path, b: &Path) -> bool {
    let size = |path: &Path| std::fs::metadata(path).ok().filter(|m| m.is_file()).map(|m| m.len());
    size(a).is_some() && size(a) == size(b)
}
/// First free `stem (n).ext` beside `dest` (fix562): a rename
/// never overwrites a different file already standing there.
fn free_beside(dest: &Path) -> PathBuf {
    if !dest.exists() { return dest.to_path_buf(); }
    let stem = dest.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = dest.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    for n in 2.. {
        let candidate = dest.with_file_name(format!("{stem} ({n}){ext}"));
        if !candidate.exists() { return candidate; }
    }
    unreachable!("some numbered name beside the destination is free")
}
pub(crate) fn block_dangerous(file: &Path) -> PathBuf {
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if dangerous_extension(&name).is_none() { return file.to_path_buf(); }
    if name.to_ascii_lowercase().ends_with(".blocked") { return file.to_path_buf(); }
    let blocked = file.with_file_name(format!("{name}.blocked"));
    // Rename only, never a second copy (fix562): a same-size
    // `.blocked` already standing there is this file blocked
    // before, and the plain one beside it is the duplicate a
    // stale recorded path re-downloaded — drop the duplicate,
    // keep the one blocked file. A different-size blocked file
    // is another file: block beside it under a numbered name.
    let blocked = if blocked.exists() && same_size(file, &blocked) {
        let _ = std::fs::remove_file(file);
        blocked
    } else if blocked.exists() {
        let numbered = free_beside(&file.with_file_name(format!(
            "{} (2).{}.blocked",
            Path::new(&name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
            dangerous_extension(&name).unwrap_or_default()
        )));
        if std::fs::rename(file, &numbered).is_err() { return file.to_path_buf(); }
        numbered
    } else {
        if std::fs::rename(file, &blocked).is_err() { return file.to_path_buf(); }
        blocked
    };
    // Mark-of-the-Web so Windows warns if later unblocked/opened.
    #[cfg(windows)]
    { let ads = format!("{}:Zone.Identifier", blocked.display());
      let _ = std::fs::write(ads, "[ZoneTransfer]\r\nZoneId=3\r\n"); }
    blocked
}
/// Remove block (fix551, fix562): rename the `.blocked` file
/// back to its real extension — rename only, no copy is made
/// and no second file is left. `file` may be the blocked file
/// itself or the plain name a stale record still points at
/// (the blocked sibling is then the one renamed); a same-size
/// plain duplicate standing at the destination goes, a
/// different-size one is never overwritten.
pub(crate) fn unblock_dangerous(file: &Path) -> Option<PathBuf> {
    let name = file.file_name()?.to_string_lossy().into_owned();
    let (blocked, real) = if let Some(real) =
        name.strip_suffix(".blocked").or_else(|| name.strip_suffix(".BLOCKED"))
    {
        (file.to_path_buf(), real.to_owned())
    } else {
        dangerous_extension(&name)?;
        let mut sibling = file.as_os_str().to_owned();
        sibling.push(".blocked");
        (PathBuf::from(sibling), name.clone())
    };
    dangerous_extension(&real)?;
    if !blocked.is_file() { return None; }
    let dest = blocked.with_file_name(&real);
    if dest.exists() && dest != blocked {
        if same_size(&blocked, &dest) {
            std::fs::remove_file(&dest).ok()?;
        } else {
            let numbered = free_beside(&dest);
            return std::fs::rename(&blocked, &numbered).ok().map(|()| numbered);
        }
    }
    std::fs::rename(&blocked, &dest).ok().map(|()| dest)
}

impl MessageLog {
    /// Opens an attachment, downloading it first if needed.
    pub(crate) fn open_media(&mut self, fetch: Fetch, file: Option<&Path>, cx: &mut Context<Self>) {
        self.when_on_disk(fetch, file, Then::Open, cx);
    }

    /// Downloads a photo to be shown large, if it is not here yet.
    ///
    /// A press is idempotent per message: while its download is under
    /// way, and after it failed, pressing again does nothing — no log
    /// line, no notify, no retry. This matters beyond a finger on the
    /// button: the carousel settles on every notify of this log, so a
    /// re-press there fed itself (press, notify, settle, press…)
    /// hundreds of times a second, and a refused file was retried in
    /// the same loop instead of resting as failed. A failed download
    /// is tried again from the Downloads page, or when the connection
    /// returns ([`Self::retry_failed`]).
    pub(crate) fn download(&mut self, fetch: Fetch, cx: &mut Context<Self>) {
        if !press_starts(
            self.saved_file(&fetch).is_some(),
            self.fetching.contains_key(&fetch.message_id),
            self.failed.fetches.contains(&fetch.message_id),
        ) {
            return;
        }
        natizap_ui::log_note(&format!("download press: {}", super::tag(&fetch.message_id)));
        self.fetch(fetch, Then::Manual, cx);
    }

    /// Downloads `fetch` as an explicit press asked — a bubble's
    /// download button, Download all, a note's play button. Unlike
    /// [`Self::download`], which the carousel settling also calls, a
    /// press retries a file resting failed or dismissed: only a
    /// press ever does, never a refresh, a reconnect of the view or
    /// the expiry of its failed entry. A file here or already
    /// fetching is left alone.
    pub(crate) fn download_press(&mut self, fetch: Fetch, cx: &mut Context<Self>) {
        // A failed file rests in `fetching` with its waiters
        // cleared; that resting record is not a download under way,
        // and a press is exactly what retries it.
        let under_way = self.fetching.contains_key(&fetch.message_id)
            && !self.failed.fetches.contains(&fetch.message_id);
        // A gone file has nothing left to fetch: a press does nothing at
        // all rather than a download that fails the same way again.
        if self.saved_file(&fetch).is_some() || under_way || self.is_gone(&fetch.message_id) {
            return;
        }
        natizap_ui::log_note(&format!("download press: {}", super::tag(&fetch.message_id)));
        self.fetch(fetch, Then::Manual, cx);
    }

    /// Whether message `message_id`'s download failed — refused by
    /// WhatsApp, stalled, or otherwise — and rests until retried from
    /// the Downloads page or the connection's return. What shows it
    /// says so instead of loading forever.
    pub(crate) fn download_failed(&self, message_id: &str) -> bool {
        self.failed.fetches.contains(message_id)
    }

    /// Whether message `message_id`'s attachment is gone: WhatsApp's
    /// hosts refused it even after its sender's phone was asked to
    /// upload it again. Nothing is left to fetch, so a press does
    /// nothing and a reconnect leaves it alone.
    pub(super) fn is_gone(&self, message_id: &str) -> bool {
        self.failed.gone.contains(message_id)
    }

    /// Whether `message_id` rests between spaced retries and is
    /// not due yet: automatic offers leave it alone.
    pub(super) fn is_resting(&self, message_id: &str) -> bool {
        self.failed
            .resting
            .get(message_id)
            .is_some_and(|(_, next_at)| *next_at > now_seconds())
    }

    /// The attachments that are gone, by message id, for the bubbles to
    /// draw: each says its media is gone instead of offering a press
    /// that fetches nothing. The open chat's attachments put this in the
    /// bubble snapshot, which the bubbles ask (`Attachments::is_gone`).
    pub(crate) fn gone(&self) -> HashSet<String> {
        self.failed.gone.clone()
    }

    /// Plays a sticker's sound in its bubble, downloading the sticker
    /// and its sound first if either is missing. The sound is its own
    /// file beside the sticker, so one already here plays at once and
    /// one missing alone is fetched alone.
    pub(crate) fn open_sticker_sound(&mut self, fetch: Fetch, cx: &mut Context<Self>) {
        let Some(sound_path) = self.sticker_sound_path(&fetch) else {
            // Unstick the badge: a silent return left it loading
            // (and the sticker still) forever (fix343).
            cx.emit(SoundFailed {
                message_id: fetch.message_id,
            });
            return;
        };
        // A zero-byte sound file is a poisoned leftover, not a
        // sound: drop it and fetch again below.
        if sound_path.metadata().is_ok_and(|meta| meta.len() == 0) {
            let _ = std::fs::remove_file(&sound_path);
        }
        if sound_path.exists() {
            cx.emit(SoundReady {
                message_id: fetch.message_id,
                file: sound_path,
            });
            return;
        }
        // The kept copy carries the extension its bytes
        // actually are, which need not match the mime name
        // above (fix337): scan the real extensions beside it
        // before asking WhatsApp again.
        if let (Some(dir), Some(stem)) = (
            sound_path.parent(),
            sound_path.file_stem().and_then(|stem| stem.to_str()),
        ) {
            for extension in ["m4a", "ogg", "mp3", "opus", "aac"] {
                let beside = dir.join(format!("{stem}.{extension}"));
                if beside.metadata().is_ok_and(|meta| meta.len() > 0) {
                    cx.emit(SoundReady {
                        message_id: fetch.message_id,
                        file: beside,
                    });
                    return;
                }
            }
        }
        // The favorites shelf keeps its sound copy beside the
        // sticker under the sticker's own stem; an own-sent
        // favorite's file is that very file, so its sound is
        // already here under that name (fix325).
        if let Some(sticker_file) = self.saved_file(&fetch)
            && let Some(stem) = sticker_file.file_stem().and_then(|stem| stem.to_str())
        {
            for extension in ["m4a", "ogg", "mp3"] {
                let beside = sticker_file.with_file_name(format!("{stem}-sound.{extension}"));
                if beside.metadata().is_ok_and(|meta| meta.len() > 0) {
                    cx.emit(SoundReady {
                        message_id: fetch.message_id,
                        file: beside,
                    });
                    return;
                }
            }
        }
        if self.saved_file(&fetch).is_none() {
            // Neither is here: one download brings both.
            self.fetch(fetch, Then::PlaySound, cx);
            return;
        }
        self.fetch_sound(fetch, sound_path, cx);
    }

    /// Downloads only a sticker's sound, for a sticker already here
    /// whose sound is not: fetched before sounds were kept, or its
    /// download failed while the sticker's landed.
    fn fetch_sound(&mut self, fetch: Fetch, sound_path: PathBuf, cx: &mut Context<Self>) {
        let Some(sound) = fetch.media.sound.clone() else {
            return;
        };
        // One fetch per sticker at a time, keyed apart from the
        // sticker's own so the two never wait on each other.
        let key = format!("{}\u{1}sound", fetch.message_id);
        if self.fetching.contains_key(&key) {
            return;
        }
        self.fetching.insert(key.clone(), Vec::new());
        let protocol = self.protocol.read(cx);
        // A tap asked for it, so an expired link is uploaded again by
        // the sender's phone, as a tap on any old file does.
        let downloading: Task<Result<Vec<u8>, ActionError>> = if sound.link_expired() {
            let recovering = protocol.recover(ContentKind::Audio, *sound, fetch.origin, cx);
            cx.background_spawn(async move { recovering.await.map(|(bytes, _)| bytes) })
        } else {
            protocol.download(ContentKind::Audio, *sound, cx)
        };
        let message_id = fetch.message_id;
        cx.spawn(async move |this, cx| {
            let saved = match downloading.await {
                Ok(bytes) => {
                    let path = sound_path.clone();
                    cx.background_spawn(async move { save(&path, &bytes) })
                        .await
                }
                Err(error) => Err(error.to_string()),
            };
            let _ = this.update(cx, |log, cx| {
                log.fetching.remove(&key);
                match saved {
                    Ok(()) => cx.emit(SoundReady {
                        message_id,
                        file: sound_path,
                    }),
                    Err(error) => {
                        tracing::warn!(%error, "could not download a sticker's sound");
                        // No partial file left to poison the next
                        // press, and the bubble stops loading.
                        let _ = std::fs::remove_file(&sound_path);
                        cx.emit(SoundFailed { message_id });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Copies an attachment already downloaded to `dest`, in the
    /// folder the user picked. Never downloads: one not here yet is
    /// left out, as Save all to… promises copies of what is here;
    /// Download all is what fetches the rest into the download
    /// folder.
    pub(crate) fn copy_saved(
        &mut self,
        fetch: &Fetch,
        file: Option<&Path>,
        dest: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let on_disk = file
            .filter(|file| file.exists())
            .map(Path::to_owned)
            .or_else(|| self.saved_file(fetch));
        match on_disk {
            Some(file) => Self::finish(
                fetch.kind,
                fetch.message_id.clone(),
                file,
                None,
                Then::SaveTo(dest),
                cx,
            ),
            None => tracing::warn!(
                message_id = %fetch.message_id,
                "not saving a copy: the attachment is not downloaded yet"
            ),
        }
    }

    /// Copies an attachment to `dest`, downloading it first if needed.
    pub(crate) fn save_as(
        &mut self,
        fetch: Fetch,
        file: Option<&Path>,
        dest: PathBuf,
        cx: &mut Context<Self>,
    ) {
        self.when_on_disk(fetch, file, Then::SaveTo(dest), cx);
    }

    /// Shows an attachment in the file manager, downloading it first if
    /// needed.
    pub(crate) fn show_in_folder(
        &mut self,
        fetch: Fetch,
        file: Option<&Path>,
        cx: &mut Context<Self>,
    ) {
        self.when_on_disk(fetch, file, Then::ShowInFolder, cx);
    }

    /// Opens an attachment with the system's app for it — a video or a
    /// voice note in the system player — downloading it first if needed.
    pub(crate) fn open_external(
        &mut self,
        fetch: Fetch,
        file: Option<&Path>,
        cx: &mut Context<Self>,
    ) {
        let name = fetch.save_name();
        self.when_on_disk(fetch, file, Then::OpenExternal(name), cx);
    }

    /// First free name beside `old` for a redownloaded copy
    /// (fix534): `name (1).ext`, `name (2).ext`, and so on.
    /// `old` itself only when it is not on disk any more.
    fn fresh_copy_path(old: &Path) -> PathBuf {
        if !old.exists() {
            return old.to_owned();
        }
        let stem = old
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_else(|| "file".to_owned());
        let extension = old
            .extension()
            .map(|extension| extension.to_string_lossy().into_owned());
        for number in 1.. {
            let name = match &extension {
                Some(extension) => format!("{stem} ({number}).{extension}"),
                None => format!("{stem} ({number})"),
            };
            let candidate = old.with_file_name(name);
            if !candidate.exists() {
                return candidate;
            }
        }
        unreachable!("some numbered name beside the old copy is free")
    }

    /// Redownloads the original of `fetch` beside its copy on
    /// disk (fix479, fix534): the fresh download lands in a
    /// temp file, verifies, and is kept under a fresh name so
    /// both copies stay; it then opens and its folder is shown.
    /// A failure keeps the old copy, modified or not, and says so.
    pub(crate) fn redownload(
        &mut self,
        fetch: Fetch,
        file: Option<&Path>,
        cx: &mut Context<Self>,
    ) {
        if self.fetching.contains_key(&fetch.message_id) {
            cx.emit(RedownloadDone {
                message_id: fetch.message_id.clone(),
                ok: false,
            });
            return;
        }
        let old = file
            .filter(|file| file.exists())
            .map(Path::to_owned)
            .or_else(|| self.saved_file(&fetch))
            .unwrap_or_else(|| self.download_target(&fetch));
        let expected_size = fetch.media.size.filter(|size| *size > 0);
        self.fetch(fetch, Then::Redownload { old, expected_size }, cx);
    }

    /// Puts a picture on the clipboard, downloading it first if needed.
    pub(crate) fn copy_image(&mut self, fetch: Fetch, file: Option<&Path>, cx: &mut Context<Self>) {
        self.when_on_disk(fetch, file, Then::CopyImage, cx);
    }

    /// Does `then` with `fetch`'s file: at once when `file`, or the copy
    /// in the media folder, is on disk; after downloading it otherwise.
    fn when_on_disk(
        &mut self,
        fetch: Fetch,
        file: Option<&Path>,
        then: Then,
        cx: &mut Context<Self>,
    ) {
        let on_disk = file
            .filter(|file| file.exists())
            .map(Path::to_owned)
            .or_else(|| self.saved_file(&fetch));
        match on_disk {
            Some(file) => Self::finish(fetch.kind, fetch.message_id, file, None, then, cx),
            None => self.fetch(fetch, then, cx),
        }
    }

    /// Does `then` with `file`, the attachment of message `message_id`.
    fn finish(
        kind: ContentKind,
        message_id: String,
        file: PathBuf,
        sound: Option<PathBuf>,
        then: Then,
        cx: &mut Context<Self>,
    ) {
        match then {
            Then::Keep | Then::Manual | Then::Redownload { .. } => {}
            Then::PlaySound => {
                if let Some(file) = sound.filter(|file| file.exists()) {
                    cx.emit(SoundReady { message_id, file });
                } else {
                    // Never leave the badge loading forever.
                    cx.emit(SoundFailed { message_id });
                }
            }
            Then::Open => Self::reveal(kind, message_id, file, cx),
            Then::ShowInFolder => crate::media_browser::reveal(&file, cx),
            Then::OpenExternal(name) => {
                if dangerous_extension(&name).is_some()
                    || dangerous_extension(&file.to_string_lossy()).is_some() {
                    let blocked = block_dangerous(&file);
                    crate::media_browser::reveal(&blocked, cx);
                } else if file.extension().is_some() {
                    cx.open_with_system(&file);
                } else {
                    // A hashed-cache file has no extension for the
                    // system to open by: copy it to temp under its
                    // normal name, open that, delete it after.
                    let temp = std::env::temp_dir()
                        .join("yayachats-open")
                        .join(crate::export::file_name(&name));
                    let copied = temp
                        .parent()
                        .map(std::fs::create_dir_all)
                        .transpose()
                        .and_then(|_| std::fs::copy(&file, &temp));
                    match copied {
                        Ok(_) => {
                            cx.open_with_system(&temp);
                            std::thread::spawn(move || {
                                std::thread::sleep(std::time::Duration::from_secs(600));
                                let _ = std::fs::remove_file(&temp);
                            });
                        }
                        Err(error) => {
                            tracing::warn!(%error, "could not copy a hashed file to open it")
                        }
                    }
                }
            }
            Then::SaveTo(dest) => {
                cx.background_spawn(async move {
                    // Saving onto the file itself would empty it.
                    if same_file(&file, &dest) {
                        return;
                    }
                    if let Err(error) = std::fs::copy(&file, &dest) {
                        tracing::warn!(%error, dest = %dest.display(), "could not save an attachment");
                    }
                })
                .detach();
            }
            Then::CopyImage => {
                let reading = cx.background_spawn(async move { std::fs::read(&file) });
                cx.spawn(async move |_, cx| match reading.await {
                    Ok(bytes) => {
                        let Some(format) = picture_format(&bytes) else {
                            tracing::warn!("cannot copy: the file is not a picture");
                            return;
                        };
                        let image = Image::from_bytes(format, bytes);
                        cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_image(&image)));
                    }
                    Err(error) => tracing::warn!(%error, "could not read a picture to copy"),
                })
                .detach();
            }
        }
    }

    /// Where `fetch`'s attachment was downloaded to, once it was:
    /// the path recorded when it downloaded (the only way a
    /// document in the chosen folder is found again), else the
    /// media folder, else a download root's layout.
    pub(crate) fn saved_file(&self, fetch: &Fetch) -> Option<PathBuf> {
        self.saved_files
            .get(&fetch.message_id)
            .cloned()
            .filter(|path| path.exists())
            .or_else(|| {
                self.indexed_files
                    .get(&fetch.message_id)
                    .cloned()
                    .filter(|path| path.exists())
            })
            .or_else(|| fetch.saved.clone().filter(|path| path.exists()))
            .or_else(|| Some(fetch.path_in(&self.media_dir)).filter(|path| path.exists()))
            .or_else(|| self.in_download_folder(fetch))
    }

    /// Records `fetch`'s file when it is already on disk, without
    /// downloading: a chat opening shows the download sign from the
    /// recorded path alone, so a file sitting in the download
    /// folder under a stale or missing record must settle here,
    /// whatever the automatic-download rules say. True when settled.
    pub(super) fn reconcile_saved(&mut self, fetch: &Fetch, cx: &mut Context<Self>) -> bool {
        if self.fetching.contains_key(&fetch.message_id) {
            return false;
        }
        // Looked for and not found moments ago: the look walks
        // every candidate folder on the UI thread, and every
        // reading of the chat offers the same missing files, so
        // without this a busy group re-walked its whole download
        // tree on each refresh and stalled sending and painting.
        // A file the index or a download has since named is not
        // held back by the miss.
        if !self.saved_files.contains_key(&fetch.message_id)
            && !self.indexed_files.contains_key(&fetch.message_id)
            && self
                .reconcile_miss
                .get(&fetch.message_id)
                .is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(60))
        {
            return false;
        }
        let Some(file) = self.saved_file(fetch) else {
            if self.reconcile_miss.len() > 4096 {
                self.reconcile_miss
                    .retain(|_, at| at.elapsed() < std::time::Duration::from_secs(60));
            }
            self.reconcile_miss
                .insert(fetch.message_id.clone(), std::time::Instant::now());
            return false;
        };
        self.reconcile_miss.remove(&fetch.message_id);
        let sound = self.sticker_sound_path(fetch);
        self.index_media(fetch, &file, cx);
        self.saved(fetch.kind, &fetch.message_id, &file, sound, None, cx);
        true
    }

    /// Sound plays in its bubble; other files open in the system's app for
    /// them. Photos and videos open in the carousel, never here.
    fn reveal(kind: ContentKind, message_id: String, file: PathBuf, cx: &mut Context<Self>) {
        match kind {
            ContentKind::VoiceMessage | ContentKind::Audio => {
                cx.emit(SoundReady { message_id, file });
            }
            // A document the reader reads opens in a reader tab here;
            // anything else still goes to the system's app for it.
            ContentKind::Document if crate::office::DocumentKind::of_path(&file).is_some() => {
                cx.emit(DocumentReady { message_id, file });
            }
            _ => {
                let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                if dangerous_extension(&name).is_some() {
                    let blocked = block_dangerous(&file);
                    crate::media_browser::reveal(&blocked, cx);
                } else { cx.open_with_system(&file); }
            }
        }
    }

    /// Downloads an attachment to where downloads live, then records
    /// where it went and does `then` with it. A download already under
    /// way does `then` too when it lands.
    pub(super) fn fetch(&mut self, fetch: Fetch, then: Then, cx: &mut Context<Self>) {
        // Automatic (Keep) downloads are gated where they are
        // offered, by the automatic-download rules
        // (`starts_on_its_own`: account switch and kind, per-chat
        // Always/Never, archived hold, age window, size limit) —
        // not by whether the chat is open. An enabled chat's media
        // downloads in the background as it arrives and keeps its
        // place in the queue if the chat is closed; a disabled
        // chat/kind is never offered here and waits for a press.
        // Hover/light-cache prefetch offers nothing; history
        // sync's old media is offered paced by the backfill scan,
        // through this same gate.
        // The account may have been renamed since connecting: its
        // download folder follows the name now known, keeping the
        // earlier folders as places to look.
        self.refresh_own_account(cx);
        // A gone file is never fetched again: its media is gone from
        // WhatsApp's servers, so a refresh, a reconnect or a press
        // starts nothing for it. Only a new message brings it back.
        if self.is_gone(&fetch.message_id) {
            if matches!(then, Then::Redownload { .. }) {
                cx.emit(RedownloadDone {
                    message_id: fetch.message_id.clone(),
                    ok: false,
                });
            }
            if then == Then::PlaySound {
                cx.emit(SoundFailed {
                    message_id: fetch.message_id.clone(),
                });
            }
            return;
        }
        // A message this account sent whose file_sha256 is not the 32
        // bytes a download needs can never download: every open of its
        // chat asked again and wrote the same refusal into the log
        // (fix451). It is gone the first time it is asked for, with one
        // line, and nothing asks again.
        if fetch.origin.from_me && fetch.media.file_sha256.len() != 32 {
            self.failed.gone.insert(fetch.message_id.clone());
            self.failed.fetches.remove(&fetch.message_id);
            self.failed.resting.remove(&fetch.message_id);
            natizap_ui::log_note(&format!(
                "own media left alone: no usable sha256: {}",
                super::tag(&fetch.message_id)
            ));
            if matches!(then, Then::Redownload { .. }) {
                cx.emit(RedownloadDone {
                    message_id: fetch.message_id.clone(),
                    ok: false,
                });
            }
            if then == Then::PlaySound {
                cx.emit(SoundFailed {
                    message_id: fetch.message_id.clone(),
                });
            }
            return;
        }
        // One the user asked for is tried again even if it failed before,
        // as a tap on it does on the phone.
        if then != Then::Keep && self.failed.fetches.remove(&fetch.message_id) {
            self.fetching.remove(&fetch.message_id);
        }
        // Asking the phone to upload an expired file again is what a tap
        // does; done for every old attachment a chat shows, it floods
        // WhatsApp, which then refuses everything for a while.
        if then == Then::Keep && fetch.media.link_expired() {
            self.note_expired(&fetch.message_id);
            return;
        }
        // One the user stopped downloads again only when asked for.
        if then == Then::Keep && self.stopped.contains(&fetch.message_id) {
            return;
        }
        // One resting between spaced retries is left alone by
        // every automatic offer — scan, refresh, chat opening —
        // until it is due; a press overrides the rest, as a tap
        // on the phone does. Its attempt count stands, so the
        // next failure backs off further.
        if let Some((_, next_at)) = self.failed.resting.get(&fetch.message_id) {
            if then == Then::Keep && *next_at > now_seconds() {
                return;
            }
            if then != Then::Keep {
                self.failed.offline.remove(&fetch.message_id);
            }
        }
        self.stopped.remove(&fetch.message_id);
        // Already on disk — in its date folder, where downloads went
        // before date folders or under the account's number, in the
        // other download root, or natizap's media folder: keep that
        // file where it is, record it, and do what waited on it,
        // rather than fetching a second copy beside it.
        let sound = self.sticker_sound_path(&fetch);
        // A sticker whose sound is still missing downloads for the
        // sound, as before: the sticker alone does not settle it.
        let sound_missing = then == Then::PlaySound && !sound.as_deref().is_some_and(Path::exists);
        // The reconcile look moments ago already walked every
        // candidate folder and found nothing: walking again here
        // (and on every re-reading while the download waits its
        // turn) froze the UI on opening a media-heavy chat. A
        // press (not Keep) always looks again.
        let looked_recently = then == Then::Keep
            && !self.saved_files.contains_key(&fetch.message_id)
            && !self.indexed_files.contains_key(&fetch.message_id)
            && self
                .reconcile_miss
                .get(&fetch.message_id)
                .is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(60));
        if !matches!(then, Then::Redownload { .. })
            && !sound_missing
            && !looked_recently
            && !self.fetching.contains_key(&fetch.message_id)
            && let Some(file) = self.saved_file(&fetch)
        {
            // Own media already on disk (sent from here, or fetched
            // before the Sent layout) used to settle here and never
            // reach its Sent folder. A press on it now also keeps
            // the Sent copy; a background look (Keep) does not, so
            // showing the chat cannot pile up numbered copies.
            if then != Then::Keep && fetch.origin.from_me {
                let sent_copy = self.sent_copy(
                    &fetch.origin.chat,
                    fetch.sent_at,
                    fetch.kind,
                    fetch.view_once,
                    Some(file.clone()),
                    Some(fetch.save_name()),
                    cx,
                );
                cx.background_spawn(async move { sent_copy.keep() })
                    .detach();
            }
            self.fetching.insert(fetch.message_id.clone(), vec![then]);
            self.index_media(&fetch, &file, cx);
            self.saved(fetch.kind, &fetch.message_id, &file, sound, None, cx);
            return;
        }
        let background = then == Then::Keep;
        if !background {
            // Asked for now: it no longer waits its turn in the
            // automatic queue.
            self.background
                .waiting
                .retain(|waiting| waiting.message_id != fetch.message_id);
            // Already waiting for a press slot: a repeat ask for the
            // same thing — the carousel settling on every notify
            // re-asks for what it shows — changes nothing and must
            // not notify, or the notify settles it into asking again
            // in a loop, re-queueing at the back each time. A
            // different thing to do once it lands updates the queued
            // press in place, keeping its turn.
            if !self.fetching.contains_key(&fetch.message_id)
                && self.press_slots_taken() >= MANUAL_AT_ONCE
                && let Some(entry) = self
                    .jobs
                    .manual_waiting
                    .iter_mut()
                    .find(|(queued, _)| queued.message_id == fetch.message_id)
            {
                if entry.1 == then {
                    return;
                }
                entry.0 = fetch.clone();
                entry.1 = then.clone();
                self.note_job(&fetch, &then, DownloadState::Queued);
                cx.notify();
                return;
            }
            // A press slot is free (or it is already under way): it no
            // longer waits its turn in the press queue.
            self.jobs
                .manual_waiting
                .retain(|(waiting, _)| waiting.message_id != fetch.message_id);
        }
        if background && !self.fetching.contains_key(&fetch.message_id) {
            if self.background.running >= BACKGROUND_AT_ONCE || self.background.resting {
                // Already waiting its turn: asking again changes
                // nothing, and must not notify — observers settling
                // on the notify would ask again in a loop.
                if self
                    .background
                    .waiting
                    .iter()
                    .any(|waiting| waiting.message_id == fetch.message_id)
                {
                    return;
                }
                self.background.waiting.push_back(fetch.clone());
                self.note_job(&fetch, &then, DownloadState::Queued);
                cx.notify();
                return;
            }
            self.background.running += 1;
        }
        // A press waits only for another press: the automatic cap, a
        // resting automatic queue and a stalled automatic download are
        // all counted apart, so none of them can hold a press up.
        if !background
            && !self.fetching.contains_key(&fetch.message_id)
            && self.press_slots_taken() >= MANUAL_AT_ONCE
        {
            // No same-file press is queued already: the repeat-ask
            // guard above returned for that.
            self.jobs
                .manual_waiting
                .push_back((fetch.clone(), then.clone()));
            self.note_job(&fetch, &then, DownloadState::Queued);
            cx.notify();
            return;
        }
        if let Some(waiting) = self.fetching.get_mut(&fetch.message_id) {
            // Already under way (or resting failed, its waiters
            // cleared): only a new thing to do once it lands is
            // news. A repeat — the carousel settling on every
            // notify re-asks for what it shows — must neither pile
            // up waiters nor notify, or the notify settles the
            // carousel into asking again, hundreds of times a
            // second, which is the hang this guards.
            if then == Then::Keep || waiting.contains(&then) {
                return;
            }
            waiting.push(then.clone());
            self.note_job(&fetch, &then, DownloadState::Active);
            cx.notify();
            return;
        }
        self.note_job(&fetch, &then, DownloadState::Active);
        // Path before `then` moves into fetching (fix481).
        let path = match &then {
            // Beside the old copy, never over it (fix479).
            Then::Redownload { old, .. } => {
                let mut temp = old.clone().into_os_string();
                temp.push(".yayachats-redownload");
                PathBuf::from(temp)
            }
            _ => self.download_target(&fetch),
        };
        self.fetching.insert(fetch.message_id.clone(), vec![then]);
        let retry = background.then(|| fetch.clone());
        let protocol = self.protocol.read(cx);
        // A sticker's sound travels with it: fetched beside the sticker
        // in its Stickers folder so the badge plays at once, and never holding the sticker up
        // when it fails. One already here is not fetched again, and an
        // expired one waits for a tap rather than asking the sender's
        // phone to upload it again for every chat shown.
        let sound_path = self.sticker_sound_path(&fetch);
        let sound_downloading = match (&fetch.media.sound, &sound_path) {
            (Some(sound), Some(path))
                if !path.exists() && !(background && sound.link_expired()) =>
            {
                let protocol = self.protocol.read(cx);
                let sound = (**sound).clone();
                Some(if sound.link_expired() {
                    let recovering =
                        protocol.recover(ContentKind::Audio, sound, fetch.origin.clone(), cx);
                    cx.background_spawn(async move { recovering.await.map(|(bytes, _)| bytes) })
                } else {
                    protocol.download(ContentKind::Audio, sound, cx)
                })
            }
            _ => None,
        };
        // An expired link cannot serve the file; the phone that sent it is
        // asked to upload it again, as a tap does in the phone app.
        // Only a press asks the sender's phone to upload again: an
        // automatic retry after a refusal tries the hosts again, or
        // every refused file floods phones when the connection returns.
        let refused_before = !background && self.failed.recover_next.contains(&fetch.message_id);
        // The sender's phone uploading again can sit silent far
        // longer than a host download before bytes move: the stall
        // watchdog gives a recovery its own, longer wait.
        let recovering = fetch.media.link_expired() || refused_before;
        let retry_fetch = (!background && !refused_before).then(|| fetch.clone());
        let index_fetch = fetch.clone();
        let downloading: Task<Result<Downloaded, ActionError>> = if recovering {
            let recovering = protocol.recover(fetch.kind, fetch.media, fetch.origin, cx);
            cx.background_spawn(async move {
                let (bytes, media) = recovering.await?;
                Ok((bytes, Some(media.direct_path)))
            })
        } else {
            let received = Received::default();
            // Tracked even when the size is unknown (kept as 0):
            // the stall watchdog and the page's speed read the
            // byte count, and an untracked download that is
            // flowing would look stalled and be given up on.
            let size = fetch.media.size.filter(|size| *size > 0).unwrap_or(0);
            self.receiving
                .insert(fetch.message_id.clone(), (received.clone(), size));
            let downloading = protocol.download_tracked(fetch.kind, fetch.media, received, cx);
            cx.background_spawn(async move { Ok((downloading.await?, None)) })
        };
        let (message_id, kind) = (fetch.message_id, fetch.kind);
        let id = message_id.clone();
        let task = cx.spawn(async move |this, cx| {
            let downloaded = downloading.await;
            let busy = matches!(downloaded, Err(ActionError::Busy));
            let saved = match downloaded {
                Ok((bytes, direct_path)) => {
                    let path = path.clone();
                    cx.background_spawn(async move { save(&path, &bytes).map(|()| direct_path) })
                        .await
                        .map_err(Refusal::Other)
                }
                Err(error) => Err(Refusal::of(&error)),
            };
            if let (Some(sound_downloading), Some(sound_path)) = (sound_downloading, &sound_path) {
                let heard = match sound_downloading.await {
                    Ok(bytes) => {
                        let path = sound_path.clone();
                        cx.background_spawn(async move { save(&path, &bytes) })
                            .await
                    }
                    Err(error) => Err(error.to_string()),
                };
                if let Err(error) = heard {
                    tracing::warn!(%error, "could not download a sticker's sound");
                }
            }
            let _ = this.update(cx, |log, cx| {
                log.receiving.remove(&message_id);
                // Done: the task ends on its own, no longer stoppable.
                if let Some(running) = log.running.remove(&message_id) {
                    running.task.detach();
                }
                if background {
                    log.background.running = log.background.running.saturating_sub(1);
                } else {
                    // A press slot is free: the next press waiting starts.
                    log.next_manual(cx);
                }
                if let Some(retry) = retry.filter(|_| busy) {
                    // WhatsApp asked to slow down: this one waits its turn
                    // again, and the rest wait with it.
                    log.fetching.remove(&message_id);
                    log.background.waiting.push_front(retry);
                    log.set_job_state(&message_id, DownloadState::Queued);
                    log.rest_background(cx);
                    cx.notify();
                    return;
                }
                match saved {
                    Ok(direct_path) => {
                        // A redownload's temp file is never indexed
                        // (fix479); saved() records the old copy.
                        let redownloading = log
                            .fetching
                            .get(&message_id)
                            .is_some_and(|waiting| {
                                waiting
                                    .iter()
                                    .any(|then| matches!(then, Then::Redownload { .. }))
                            });
                        if !redownloading {
                            log.index_media(&index_fetch, &path, cx);
                        }
                        log.saved(kind, &message_id, &path, sound_path, direct_path, cx)
                    }
                    // Stays in `fetching` so a failing file is not retried on
                    // every refresh, until the connection comes back; what
                    // waited on it is dropped.
                    Err(refusal) => {
                        // Every media host refused a file the user
                        // asked for: its link is dead in fact, so
                        // ask the sender's phone to upload it again
                        // once, rather than failing the press and
                        // hanging the view on the same refusal.
                        if let Some(retry_fetch) =
                            retry_fetch.filter(|_| refusal == Refusal::Refused)
                        {
                            log.failed.recover_next.insert(message_id.clone());
                            let waiting = log.fetching.remove(&message_id).unwrap_or_default();
                            let mut waiting = waiting.into_iter();
                            let first = waiting.next().unwrap_or(Then::Manual);
                            log.fetch(retry_fetch, first, cx);
                            if let Some(queued) = log.fetching.get_mut(&message_id) {
                                queued.extend(waiting);
                            }
                            cx.notify();
                            return;
                        }
                        if let Some(waiting) = log.fetching.get(&message_id) {
                            for then in waiting {
                                if let Then::Redownload { old, .. } = then {
                                    let mut temp = old.clone().into_os_string();
                                    temp.push(".yayachats-redownload");
                                    let _ = std::fs::remove_file(PathBuf::from(temp));
                                    cx.emit(RedownloadDone {
                                        message_id: message_id.clone(),
                                        ok: false,
                                    });
                                }
                            }
                        }
                        tracing::warn!(%refusal, "could not download an attachment");
                        // The view shows this refusal instead of
                        // loading forever; the log says which file
                        // and why, once per failed attempt. A recovery
                        // refused as well means the media is gone: the
                        // sender's phone was asked to upload it again
                        // and the hosts still will not serve it, so it
                        // rests gone rather than failed, and no press
                        // or reconnect asks again. The client's own
                        // wording in `{refusal}` is what tells a phone
                        // that answered with nothing from a refusal
                        // outright, so it stays in the one line.
                        // Gone for good only on proof: the phone
                        // said it no longer has the file, the
                        // hosts refused it even after the phone
                        // was asked to upload it again, or spaced
                        // host refusals ran out. Being offline and
                        // a re-upload timeout are never proof:
                        // they rest with backoff and resume.
                        // Only a refusal or a re-upload timeout
                        // counts toward the spaced tries; being
                        // offline or rate-limited never brings a
                        // file closer to gone.
                        let attempts = log
                            .failed
                            .resting
                            .get(&message_id)
                            .map_or(0, |(attempts, _)| *attempts)
                            + u32::from(matches!(refusal, Refusal::Refused | Refusal::Timeout));
                        // A malformed file_sha256 can never
                        // download as-is: retrying every open
                        // only spammed the log and hung the
                        // chat (fix409). Gone until the message
                        // itself changes.
                        let malformed = matches!(&refusal, Refusal::Other(said)
                            if said.contains("file_sha256 must contain 32 bytes"));
                        let permanent = malformed
                            || refusal == Refusal::Gone
                            || (recovering && refusal == Refusal::Refused)
                            || (refusal == Refusal::Refused && attempts >= REFUSED_TRIES);
                        if permanent {
                            log.failed.gone.insert(message_id.clone());
                            log.failed.resting.remove(&message_id);
                            log.failed.offline.remove(&message_id);
                            log.failed.recover_next.remove(&message_id);
                            log.send_input(Input::from(MessageChange::MediaGone {
                                message_id: message_id.clone(),
                            }));
                            natizap_ui::log_note(&format!(
                                "media gone: {}: {}",
                                super::tag(&message_id),
                                super::without_links(&refusal.to_string())
                            ));
                        } else {
                            // Rest, remembered in the store: no
                            // scan, refresh, reconnect or restart
                            // asks again until due (offline wakes
                            // on reconnect; a press overrides).
                            let next_at = now_seconds()
                                + if matches!(refusal, Refusal::Offline | Refusal::Busy) {
                                    60
                                } else {
                                    rest_for(attempts)
                                };
                            log.failed
                                .resting
                                .insert(message_id.clone(), (attempts, next_at));
                            if refusal == Refusal::Offline {
                                log.failed.offline.insert(message_id.clone());
                            } else {
                                log.failed.offline.remove(&message_id);
                            }
                            log.send_input(Input::from(MessageChange::MediaRest {
                                message_id: message_id.clone(),
                                attempts,
                                next_at,
                            }));
                            log.schedule_rest_wake(cx);
                            natizap_ui::log_note(&format!(
                                "media {}: {}: {}",
                                if refusal == Refusal::Refused {
                                    "refused"
                                } else {
                                    "download failed"
                                },
                                super::tag(&message_id),
                                super::without_links(&refusal.to_string())
                            ));
                        }
                        if let Some(waiting) = log.fetching.get_mut(&message_id) {
                            waiting.clear();
                        }
                        log.fail_job(&message_id, &refusal.to_string());
                        log.failed.fetches.insert(message_id);
                        log.schedule_failed_expiry(cx);
                    }
                }
                cx.notify();
                if background {
                    log.next_background(cx);
                }
            });
        });
        self.running.insert(
            id,
            Running {
                task,
                background,
                recovering,
                last_bytes: 0,
                last_progress: Instant::now(),
            },
        );
        self.tick_downloads(cx);
        cx.notify();
    }

    /// Gives up downloads that have made no progress for
    /// [`STALL_WAIT`]: their task is dropped, the job fails so the
    /// bubble shows it, and a background slot frees for the next
    /// waiting download. Called from the progress tick. A download
    /// whose bytes all arrived is saving, not stalled.
    pub(super) fn give_up_stalled(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        let mut stalled = Vec::new();
        for (id, running) in &mut self.running {
            let (bytes, size) = self
                .receiving
                .get(id)
                .map_or((0, 0), |(received, size)| (received.bytes(), *size));
            if bytes > running.last_bytes {
                running.last_bytes = bytes;
                running.last_progress = now;
            } else if has_stalled(
                bytes,
                size,
                now.duration_since(running.last_progress),
                running.recovering,
            ) {
                stalled.push(id.clone());
            } else if size > 0 && bytes >= size {
                // All arrived: saving, not stalled.
                running.last_progress = now;
            }
        }
        for id in stalled {
            let Some(running) = self.running.remove(&id) else {
                continue;
            };
            drop(running.task);
            self.receiving.remove(&id);
            if let Some(waiting) = self.fetching.get_mut(&id) {
                waiting.clear();
            }
            natizap_ui::log_note(&format!("download stalled, giving up: {}", super::tag(&id)));
            self.fail_job(&id, "the download stalled");
            self.failed.fetches.insert(id);
            self.schedule_failed_expiry(cx);
            if running.background {
                self.background.running = self.background.running.saturating_sub(1);
                self.next_background(cx);
            } else {
                self.next_manual(cx);
            }
        }
    }

    /// Stops downloading message `message_id`'s attachment, as its ring's
    /// button asked. It downloads again only when asked for.
    pub(crate) fn stop_download(&mut self, message_id: &str, cx: &mut Context<Self>) {
        let Some(running) = self.running.remove(message_id) else {
            return;
        };
        drop(running.task);
        self.receiving.remove(message_id);
        self.fetching.remove(message_id);
        self.forget_job(message_id);
        self.stopped.insert(message_id.to_owned());
        if running.background {
            self.background.running = self.background.running.saturating_sub(1);
            self.next_background(cx);
        } else {
            self.next_manual(cx);
        }
        cx.notify();
    }

    /// Writes `fetch`'s landed file into the media folder's index
    /// (background: hashing must not hold the window), so the file
    /// can be relinked to this exact bubble on another device with
    /// no backup. View-once is never indexed; a file outside the
    /// download root (the app's media folder) has no relative path
    /// there and is skipped.
    pub(super) fn index_media(&mut self, fetch: &Fetch, path: &Path, cx: &mut Context<Self>) {
        if fetch.view_once
            || self
                .indexed_files
                .get(&fetch.message_id)
                .is_some_and(|known| known == path)
        {
            return;
        }
        self.indexed_files
            .insert(fetch.message_id.clone(), path.to_owned());
        // The index lives in whichever root holds the file: the
        // download folder, or the hashed cache in hashed mode.
        let Some(root) = [self.download_root(), Some(self.cache_root())]
            .into_iter()
            .flatten()
            .find(|root| path.strip_prefix(root).is_ok())
        else {
            return;
        };
        let Ok(relative) = path.strip_prefix(&root) else {
            return;
        };
        let entry = super::media_index::Entry {
            message_id: fetch.message_id.clone(),
            chat: fetch.origin.chat.as_str().to_owned(),
            chat_title: self.chat_title(&fetch.origin.chat),
            sender: fetch
                .origin
                .sender
                .as_ref()
                .or(fetch.sender_phone.as_ref())
                .map(|sender| sender.as_str().to_owned())
                .unwrap_or_default(),
            from_me: Some(fetch.origin.from_me),
            sent_at: fetch.sent_at,
            path: relative
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/"),
            name: fetch.save_name(),
            size: 0,
            sha256: String::new(),
            kind: fetch.kind.label().to_owned(),
            caption: fetch.caption.clone().unwrap_or_default(),
        };
        let path = path.to_owned();
        cx.background_spawn(async move {
            let mut entry = entry;
            entry.size = path.metadata().map_or(0, |meta| meta.len());
            entry.sha256 = super::media_index::hash_file(&path).unwrap_or_default();
            super::media_index::append(&root, &entry);
        })
        .detach();
    }

    /// Renames a downloaded/sent file on disk (fix262), as its
    /// bubble/viewer/Global Media menu asked. Same folder only;
    /// never overwrites; the extension is kept (typed without one
    /// it is added back, a different one is refused). Every row
    /// sharing the file follows it in the store, and a fresh
    /// media-index line (last line wins) relinks the new path /
    /// name after a restore. In hashed storage the hidden file
    /// itself is not renamed — only the shown/exported name in
    /// the store and index changes. View-once is refused.
    pub(crate) fn rename_media(
        &mut self,
        fetch: &Fetch,
        file: &Path,
        typed: &str,
        cx: &mut Context<Self>,
    ) -> Result<PathBuf, String> {
        if fetch.view_once {
            return Err("View-once files cannot be renamed.".to_owned());
        }
        if !file.is_file() {
            return Err("This file is not on this computer anymore.".to_owned());
        }
        let hashed = file.starts_with(self.cache_root());
        // The name the user sees: the real file name, or in
        // hashed storage the save name the index/export uses.
        let shown = if hashed {
            fetch.save_name()
        } else {
            file.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| fetch.save_name())
        };
        // Boss's design: the sending date-time part is fixed,
        // the user renames only the part after it. Stickers keep
        // their unprefixed naming, as downloads lay them out.
        let prefix = if fetch.kind == ContentKind::Sticker {
            String::new()
        } else {
            super::folder::datetime_prefix(fetch.sent_at).unwrap_or_default()
        };
        let name = renamed_name(&shown, typed, &prefix)?;
        if name == shown {
            return Ok(file.to_owned());
        }
        let new_file = if hashed {
            file.to_owned()
        } else {
            let Some(folder) = file.parent() else {
                return Err("This file has no folder to rename it in.".to_owned());
            };
            let target = folder.join(&name);
            if target.exists() {
                return Err(format!(
                    "A file named {} is already there.",
                    crate::media::shown_name(&name)
                ));
            }
            std::fs::rename(file, &target).map_err(|error| {
                format!(
                    "Could not rename it: {error}. It may be open in another app; close it and try again."
                )
            })?;
            target
        };
        // Fix282: the store (bubble/Global Media) carries the
        // shown name without the date-time; the disk file and
        // the media index below keep the full prefixed name.
        self.send_input(Input::Apply(Box::new(MessageChange::MediaRenamed {
            old_file: file.to_owned(),
            new_file: new_file.clone(),
            name: crate::media::shown_name(&name).to_owned(),
        })));
        self.indexed_files
            .insert(fetch.message_id.clone(), new_file.clone());
        for (entry, path) in &mut self.indexed_entries {
            if *path == *file {
                entry.name = name.clone();
                *path = new_file.clone();
            }
        }
        // Fresh index line under whichever root holds the file,
        // carrying the entry already known when there is one so
        // chat/sender/caption survive; otherwise built like a
        // landed download's. Append-only, last line wins.
        if let Some(root) = [self.download_root(), Some(self.cache_root())]
            .into_iter()
            .flatten()
            .find(|root| new_file.strip_prefix(root).is_ok())
        {
            let relative = new_file
                .strip_prefix(&root)
                .map(|rel| {
                    rel.components()
                        .map(|part| part.as_os_str().to_string_lossy().into_owned())
                        .collect::<Vec<_>>()
                        .join("/")
                })
                .unwrap_or_default();
            let known = super::media_index::read_entries(&root)
                .into_iter()
                .find(|entry| entry.message_id == fetch.message_id);
            let mut entry = known.unwrap_or_else(|| super::media_index::Entry {
                message_id: fetch.message_id.clone(),
                chat: fetch.origin.chat.as_str().to_owned(),
                chat_title: self.chat_title(&fetch.origin.chat),
                sender: fetch
                    .origin
                    .sender
                    .as_ref()
                    .or(fetch.sender_phone.as_ref())
                    .map(|sender| sender.as_str().to_owned())
                    .unwrap_or_default(),
                from_me: Some(fetch.origin.from_me),
                sent_at: fetch.sent_at,
                path: relative.clone(),
                name: name.clone(),
                size: 0,
                sha256: String::new(),
                kind: fetch.kind.label().to_owned(),
                caption: fetch.caption.clone().unwrap_or_default(),
            });
            entry.path = relative;
            entry.name = name.clone();
            entry.size = new_file.metadata().map_or(entry.size, |meta| meta.len());
            let path = new_file.clone();
            cx.background_spawn(async move {
                entry.sha256 = super::media_index::hash_file(&path).unwrap_or(entry.sha256);
                super::media_index::append(&root, &entry);
            })
            .detach();
        }
        natizap_ui::log_note(&format!("media renamed: {} -> {name}", super::tag(&file.display().to_string())));
        cx.notify();
        Ok(new_file)
    }

    /// Relinks the media folder's indexed files to their messages:
    /// read and verified in the background (size and SHA-256), then
    /// each stands as its message's file — recorded in the store
    /// for rows history already filed, and kept here for rows it
    /// files later this run. Nothing is downloaded and nothing in
    /// the folder is moved or overwritten. Runs at startup and
    /// whenever the folder is chosen, pairing included.
    pub(super) fn restore_media_index(&mut self, cx: &mut Context<Self>) {
        // Every root files may already be in, the one in use first:
        // reading only the root in use missed the index of the
        // other (restored media in the chosen folder while the
        // default stood, or the reverse), so bubbles showed the
        // download sign and old media downloaded again beside the
        // copies already on disk.
        let roots = self.download_roots();
        if roots.is_empty() {
            return;
        }
        let index_started = std::time::Instant::now();
        let reading = cx.background_spawn(async move {
            let mut kept = Vec::new();
            let mut seen = std::collections::HashSet::new();
            let mut skipped = 0;
            for root in &roots {
                let (found, missed) = super::media_index::read_verified(root);
                skipped += missed;
                for (entry, file) in found {
                    if seen.insert(entry.message_id.clone()) {
                        kept.push((entry, file));
                    }
                }
            }
            (kept, skipped)
        });
        cx.spawn(async move |this, cx| {
            let (kept, skipped) = reading.await;
            if kept.is_empty() && skipped == 0 {
                return;
            }
            let _ = this.update(cx, |log, cx| {
                let count = kept.len();
                // One batched input, not one per file: thousands of
                // single MediaSaved inputs overflowed the bounded
                // bulk lane and most relinks were dropped, so the
                // database never learned the files the viewer could
                // already open and bubbles stayed placeholders. The
                // dedupe is a set, not a scan per entry.
                let mut known: std::collections::HashSet<String> = log
                    .indexed_entries
                    .iter()
                    .map(|(entry, _)| entry.message_id.clone())
                    .collect();
                let mut relinked = Vec::with_capacity(kept.len());
                let mut landed = false;
                for (entry, file) in kept {
                    log.indexed_files
                        .insert(entry.message_id.clone(), file.clone());
                    if known.insert(entry.message_id.clone()) {
                        landed = true;
                        log.indexed_entries.push((entry.clone(), file.clone()));
                    }
                    relinked.push(MessageChange::MediaSaved {
                        message_id: entry.message_id,
                        file,
                        direct_path: None,
                    });
                }
                // Files named since a miss was cached settle now,
                // not after the miss minute runs out.
                log.reconcile_miss.clear();
                log.send_input(Input::ApplyBatch(relinked));
                if landed {
                    // New entries can name chats already marked
                    // rebuilt against the old (or still empty)
                    // index: that mark must not stand, or their
                    // lost bubbles never rebuild this launch.
                    log.rebuilt_chats.clear();
                }
                // A chat already open (restored tab) gets its
                // lost bubbles rebuilt from disk now; a chat
                // opened later rebuilds on opening.
                let open: Vec<OpenChat> = log
                    .threads
                    .values()
                    .map(|thread| thread.open.clone())
                    .collect();
                for chat in &open {
                    log.rebuild_indexed(chat);
                }
                natizap_ui::log_note(&format!(
                    "media index: {count} files relinked to their messages, {skipped} skipped (missing or changed) ms={}",
                    index_started.elapsed().as_millis()
                ));
                cx.notify();
            });
        })
        .detach();
    }

    /// Rebuilds `chat`'s lost media bubbles from the index: a
    /// sent file already in the Sent folder (or a received one in
    /// Download) whose message row a rolled-back store batch
    /// lost stands again from its index entry alone — id, chat,
    /// time, name, size, kind, caption, file on disk — with no
    /// phone ask and nothing resent. Filing is first-copy-wins,
    /// so a row that already stands is untouched. Scoped to the
    /// chat being opened or recovered, never every indexed chat,
    /// so a cleared chat's files do not resurrect unasked.
    pub(super) fn rebuild_indexed(&mut self, chat: &OpenChat) {
        self.rebuild_indexed_forced(chat, false);
    }

    pub(super) fn rebuild_indexed_forced(&mut self, chat: &OpenChat, force: bool) {
        // No entries yet is not "rebuilt": the index loads in
        // the background, and a chat opened before it lands
        // was marked here and never rebuilt once it did.
        // Scanning an empty index on each open costs nothing;
        // entries landing also clear the marks (above).
        if self.indexed_entries.is_empty() {
            return;
        }
        if !force && !self.rebuilt_chats.insert(chat.id.clone()) {
            return;
        }
        let mut changes = Vec::new();
        for (entry, file) in &self.indexed_entries {
            if entry.sent_at <= 0
                || entry.message_id.is_empty()
                || entry.message_id.starts_with("local-")
                || !chat
                    .addresses
                    .iter()
                    .chain([&chat.id])
                    .any(|address| address.as_str() == entry.chat)
            {
                continue;
            }
            let Some(kind) = ContentKind::ALL
                .into_iter()
                .find(|kind| kind.label() == entry.kind)
            else {
                continue;
            };
            let from_me = entry.from_me.unwrap_or(false);
            changes.push(MessageChange::Received(Message {
                chat: ChatId::new(&entry.chat),
                id: entry.message_id.clone(),
                from_me,
                sender: (!entry.sender.is_empty() && chat.id.is_group() && !from_me)
                    .then(|| ChatId::new(&entry.sender)),
                author: None,
                sent_at: entry.sent_at,
                kind,
                text: (!entry.caption.is_empty()).then(|| entry.caption.clone()),
                quote: None,
                media: Some(Media {
                    file_name: Some(entry.name.clone()),
                    size: (entry.size > 0).then_some(entry.size),
                    ..Media::default()
                }),
                extra: None,
                forwarding: None,
                link: None,
                secret: None,
                view_once: None,
                local_note: None,
        separate: false,
                media_file: Some(file.clone()),
                media_poster: None,
                starred: false,
                pinned_until: None,
                sender_phone: None,
                edited: false,
                deleted: false,
                delivery: Delivery::Sent,
            }));
        }
        if !changes.is_empty() {
            natizap_ui::log_note(&format!(
                "history recovery: {} indexed media bubbles rebuilt from disk for chat={}",
                changes.len(),
                super::tag(chat.id.as_str())
            ));
            // Bulk lane, one transaction: filing these ahead of
            // the chat's own Open, one transaction each, blanked
            // the pane for hundreds of writes after a restore.
            self.send_input(Input::ApplyBatch(changes));
        }
    }

    /// Files message `message_id`'s attachment, downloaded to `path`,
    /// and does what waited on it.
    fn saved(
        &mut self,
        kind: ContentKind,
        message_id: &str,
        path: &Path,
        sound: Option<PathBuf>,
        direct_path: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.failed.recover_next.remove(message_id);
        self.failed.gone.remove(message_id);
        self.failed.resting.remove(message_id);
        self.failed.offline.remove(message_id);
        let waiting = self.fetching.remove(message_id).unwrap_or_default();
        // Redownload (fix479, fix534): `path` is the temp file.
        // Verify it, then keep it beside the old copy under a
        // fresh name — both stay, nothing is overwritten — and
        // open it with its folder shown. On any failure delete
        // the temp, keep the old copy untouched, and say so.
        let mut path = path.to_owned();
        for then in &waiting {
            if let Then::Redownload {
                old,
                expected_size,
            } = then
            {
                let verified = std::fs::metadata(&path).is_ok_and(|meta| {
                    meta.len() > 0
                        && expected_size.is_none_or(|size| meta.len() == size)
                });
                let fresh = Self::fresh_copy_path(old);
                let kept = verified
                    && (path == fresh || std::fs::rename(&path, &fresh).is_ok());
                if kept {
                    path = fresh.clone();
                    // Show the new copy: open it, and reveal it in
                    // its folder (fix534).
                    cx.open_with_system(&fresh);
                    cx.reveal_path(&fresh);
                    cx.emit(RedownloadDone {
                        message_id: message_id.to_owned(),
                        ok: true,
                    });
                } else {
                    let _ = std::fs::remove_file(&path);
                    path = old.clone();
                    natizap_ui::log_note(&format!(
                        "redownload failed, old file kept: {}",
                        super::tag(message_id)
                    ));
                    cx.emit(RedownloadDone {
                        message_id: message_id.to_owned(),
                        ok: false,
                    });
                }
            }
        }
        let path = &path;
        if self.saved_files.len() > 512 {
            self.saved_files.clear();
        }
        self.saved_files
            .insert(message_id.to_owned(), path.to_owned());
        self.forget_job(message_id);
        self.send_input(Input::from(MessageChange::MediaSaved {
            message_id: message_id.to_owned(),
            file: path.to_owned(),
            direct_path,
        }));
        self.media_arrived(kind, message_id, path.to_owned());
        for then in waiting {
            Self::finish(
                kind,
                message_id.to_owned(),
                path.to_owned(),
                sound.clone(),
                then,
                cx,
            );
        }
    }

    /// How far along each attachment downloading is, by message id.
    pub(crate) fn downloads(&self) -> HashMap<String, Download> {
        self.receiving
            .iter()
            .map(|(id, (received, size))| {
                // An unknown size (0) still shows: the page reads
                // the received count and speed from the same entry,
                // and the bubble ring stands empty until the size
                // is known rather than the transfer being invisible.
                let download = Download {
                    received: if *size > 0 {
                        received.bytes().min(*size)
                    } else {
                        received.bytes()
                    },
                    size: *size,
                };
                (id.clone(), download)
            })
            .collect()
    }

    /// How many downloads a press started are running now. An automatic
    /// one, stalled or not, is never counted: the two caps are counted
    /// apart, so neither can hold the other up.
    fn press_slots_taken(&self) -> usize {
        self.running
            .values()
            .filter(|running| !running.background)
            .count()
    }

    /// Starts the presses that waited for a free press slot.
    pub(super) fn next_manual(&mut self, cx: &mut Context<Self>) {
        while self.press_slots_taken() < MANUAL_AT_ONCE {
            let Some((next, then)) = self.jobs.manual_waiting.pop_front() else {
                return;
            };
            self.fetch(next, then, cx);
        }
    }

    /// Starts the next attachments waiting, as many as may go at once.
    pub(super) fn next_background(&mut self, cx: &mut Context<Self>) {
        while !self.background.resting && self.background.running < BACKGROUND_AT_ONCE {
            let Some(next) = self.background.waiting.pop_front() else {
                return;
            };
            self.fetch(next, Then::Keep, cx);
        }
    }

    /// Wakes both queues and heals the background count from the
    /// downloads actually running, so a queue can never sit waiting
    /// behind a slot nobody holds. Called from the progress tick:
    /// the caps themselves are unchanged (manual 3, background 2,
    /// counted apart).
    pub(super) fn wake_download_queues(&mut self, cx: &mut Context<Self>) {
        self.background.running = self
            .running
            .values()
            .filter(|running| running.background)
            .count();
        self.next_manual(cx);
        self.next_background(cx);
    }

    /// Whether any download waits for a slot.
    pub(super) fn downloads_waiting(&self) -> bool {
        !self.jobs.manual_waiting.is_empty() || !self.background.waiting.is_empty()
    }

    /// Holds the attachments nobody asked for while WhatsApp's rate limit
    /// lasts.
    fn rest_background(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.background.resting, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(BACKGROUND_REST).await;
            let _ = this.update(cx, |log, cx| {
                log.background.resting = false;
                log.next_background(cx);
            });
        })
        .detach();
    }

    /// Takes a still from a downloaded video, downloads the sharper
    /// preview WhatsApp keeps, or draws a downloaded document's first
    /// page, then records where it went.
    pub(super) fn make_poster(&mut self, job: PosterJob, cx: &mut Context<Self>) {
        // A sharper preview is a network download, offered only
        // where the automatic-download rules allow the file itself.
        // Also keeps a still that cannot be made from being retried on every
        // refresh, until the connection comes back.
        if !self.posters.insert(job.fetch.message_id.clone()) {
            return;
        }
        let poster = job.fetch.poster_path_in(&self.media_dir);
        let poster = if matches!(job.source, PosterSource::Document(_)) {
            poster.with_file_name(
                poster
                    .file_name()
                    .map(|name| name.to_string_lossy().replace("-poster.jpg", "-still.jpg"))
                    .unwrap_or_default(),
            )
        } else {
            poster
        };
        let file = poster.clone();
        let making: Task<Result<(), String>> = match job.source {
            PosterSource::Video(video) => cx.background_spawn(async move {
                save_poster(&video, &file).map_err(|error| error.to_string())
            }),
            PosterSource::Document(document) => cx.background_spawn(async move {
                first_page::save_still(&document, &file).map_err(|error| error.to_string())
            }),
            PosterSource::HdThumbnail(media) => {
                let downloading = self
                    .protocol
                    .read(cx)
                    .download(ContentKind::Video, *media, cx);
                cx.spawn(async move |_, cx| {
                    let bytes = downloading.await.map_err(|error| error.to_string())?;
                    cx.background_spawn(async move { save(&file, &bytes) })
                        .await
                })
            }
        };
        let message_id = job.fetch.message_id;
        cx.spawn(async move |this, cx| match making.await {
            Ok(()) => {
                let _ = this.update(cx, |log, _| {
                    log.send_input(Input::from(MessageChange::PosterSaved {
                        message_id,
                        file: poster,
                    }));
                });
            }
            Err(error) => {
                tracing::warn!(%error, "could not make a still of a video or document");
                let _ = this.update(cx, |log, _| {
                    log.failed.posters.insert(message_id);
                });
            }
        })
        .detach();
    }

    /// Tries again what failed: the connection is back. Reading the open
    /// chat anew fetches what it shows.
    pub(super) fn retry_failed(&mut self, cx: &mut Context<Self>) {
        // The connection is back: what failed for want of it, and
        // what rested past its due time, tries again. Gone files
        // never do, and a file resting between spaced retries
        // (refused, re-upload timeout) is not woken by every
        // reconnect — that was the once-a-minute loop.
        let now = now_seconds();
        let wake: Vec<String> = self
            .failed
            .fetches
            .iter()
            .filter(|id| {
                !self.failed.gone.contains(*id)
                    && (self.failed.offline.contains(*id)
                        || self
                            .failed
                            .resting
                            .get(*id)
                            .is_none_or(|(_, next_at)| *next_at <= now))
            })
            .cloned()
            .collect();
        let posters = std::mem::take(&mut self.failed.posters);
        if wake.is_empty() && posters.is_empty() {
            return;
        }
        tracing::info!(
            downloads = wake.len(),
            stills = posters.len(),
            "trying failed attachments again"
        );
        self.posters.retain(|id| !posters.contains(id));
        for id in &wake {
            self.failed.fetches.remove(id);
            self.failed.offline.remove(id);
            self.fetching.remove(id);
            self.forget_job(id);
            // The scan judged it once; due again, it may queue it.
            self.backfill.seen.remove(id);
        }
        self.send_input(Input::Refresh);
        cx.notify();
    }

    /// Wakes when the next resting download is due and tries it
    /// again through the ordinary offers (refresh + scan), so a
    /// backoff ends without a restart or a press. One timer at a
    /// time; it re-arms while resting files remain.
    pub(super) fn schedule_rest_wake(&mut self, cx: &mut Context<Self>) {
        if self.failed.rest_wake_scheduled {
            return;
        }
        let now = now_seconds();
        let Some(next_at) = self
            .failed
            .resting
            .values()
            .map(|(_, next_at)| *next_at)
            .filter(|next_at| *next_at > now)
            .min()
        else {
            return;
        };
        self.failed.rest_wake_scheduled = true;
        let wait = std::time::Duration::from_secs(
            u64::try_from(next_at - now)
                .unwrap_or(60)
                .clamp(5, 24 * 60 * 60),
        );
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |log, cx| {
                log.failed.rest_wake_scheduled = false;
                log.retry_failed(cx);
                log.backfill_wanted(cx);
                log.schedule_rest_wake(cx);
            });
        })
        .detach();
    }
}

/// How many attachments download at once without being asked for. Each
/// failed download makes the client ask WhatsApp for its media servers
/// again; a chat's worth of old attachments at once runs into WhatsApp's
/// rate limit, which then refuses everything for a while.
const BACKGROUND_AT_ONCE: usize = 2;

/// How many attachments asked for by hand download at once. Presses have
/// slots of their own, so automatic downloads — and one of those stalled
/// or resting — never hold a press up; only presses queue behind
/// presses.
const MANUAL_AT_ONCE: usize = 3;
/// How long they wait once WhatsApp says it is asked too often.
const BACKGROUND_REST: std::time::Duration = std::time::Duration::from_secs(30);

/// Attachments downloading without being asked for, and those waiting.
#[derive(Debug, Default)]
pub(super) struct Background {
    pub(super) running: usize,
    pub(super) waiting: VecDeque<Fetch>,
    /// Waiting out WhatsApp's rate limit.
    resting: bool,
}

/// A download under way.
#[derive(Debug)]
pub(super) struct Running {
    /// The download itself: dropped, it stops.
    pub(super) task: Task<()>,
    /// Whether it was started without being asked for.
    pub(super) background: bool,
    /// Whether the sender's phone is uploading it again: silent
    /// longer than a host download, so its stall wait is longer.
    recovering: bool,
    /// Bytes arrived when progress was last seen, for the stall
    /// watchdog: a download making no progress for [`STALL_WAIT`]
    /// gives up instead of holding its slot — and every press
    /// waiting on it — forever.
    last_bytes: u64,
    /// When progress was last seen.
    last_progress: Instant,
}

/// How long a download may make no progress before it gives up.
/// An expired link waiting for the sender's phone to upload again
/// counts: no bytes for this long is a stall either way, and a
/// press afterwards tries again.
const STALL_WAIT: std::time::Duration = std::time::Duration::from_secs(90);

/// How long a recovery — the sender's phone uploading again — may
/// sit silent before it gives up: the phone may be waking, on a
/// slow uplink, or waiting its turn, none of which a host download
/// does, so ninety seconds is too short to call it stalled.
const RECOVER_STALL_WAIT: std::time::Duration = std::time::Duration::from_secs(180);

/// How far along an attachment's download is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Download {
    /// How many bytes arrived.
    pub(crate) received: u64,
    /// How many bytes the file has.
    pub(crate) size: u64,
}

impl Download {
    /// How far along it is, 0 to 1.
    #[expect(
        clippy::cast_precision_loss,
        reason = "a file's size is far below f32's exact range"
    )]
    pub(crate) fn fraction(self) -> f32 {
        if self.size == 0 {
            // Size unknown: the ring stands empty; the received
            // count and speed on the Downloads page carry it.
            return 0.0;
        }
        (self.received as f32 / self.size as f32).clamp(0.0, 1.0)
    }

    /// Whole percent for an album's download-all pill, over the
    /// pictures downloading now. Only known-size entries count, in
    /// both sums: an unknown-size entry's bytes against another
    /// picture's size would read 100% long before the album is
    /// here. Any unknown size — or nothing downloading — gives
    /// `None`, and the pill falls back to the remaining count.
    pub(crate) fn album_percent(downloads: impl IntoIterator<Item = Download>) -> Option<u64> {
        let (mut received, mut size) = (0u64, 0u64);
        for download in downloads {
            if download.size == 0 {
                return None;
            }
            received += download.received;
            size += download.size;
        }
        if size == 0 {
            return None;
        }
        // At most 100, so the narrowing cannot fail.
        let percent = u128::from(received.min(size)) * 100 / u128::from(size);
        Some(u64::try_from(percent).unwrap_or(100))
    }
}

/// Downloads and stills that failed, by message id.
#[derive(Debug, Default)]
pub(super) struct Failed {
    pub(super) fetches: HashSet<String>,
    posters: HashSet<String>,
    /// Downloads whose media is gone: the sender's phone was asked to
    /// upload the file again and WhatsApp's hosts still refused it, so
    /// nothing is left to fetch. They rest in `fetches` too, so the
    /// Downloads page lists them; no press and no reconnect asks again.
    /// [`MessageLog::gone`] hands them to the bubbles, which say so.
    gone: HashSet<String>,
    /// Asked-for downloads WhatsApp's media hosts refused although
    /// the link did not read as expired: the next try asks the
    /// sender's phone to upload the file again, as an expired link
    /// does, instead of pressing the same refused hosts forever.
    recover_next: HashSet<String>,
    /// Downloads resting between spaced retries, by message id:
    /// `(attempts, next_at)` in Unix seconds, remembered in the
    /// store (`media_retry`) so a restart, a refresh and the
    /// old-media scan all leave the file alone until it is due.
    /// A press overrides the rest; being offline rests briefly
    /// and resumes on reconnect, never as gone.
    resting: HashMap<String, (u32, i64)>,
    /// Resting only because there was no connection: a reconnect
    /// wakes these at once, whatever their `next_at` says.
    offline: HashSet<String>,
    /// Whether the resting-wake timer is already running.
    rest_wake_scheduled: bool,
}

impl Failed {
    /// The gone and resting sets as the store remembers them, so
    /// a restart does not ask WhatsApp or a sender's phone for
    /// the same dead or resting file all over again.
    pub(super) fn seeded(store_path: &std::path::Path) -> Self {
        let mut failed = Self::default();
        if let Ok(store) = crate::store::MessageStore::open_reading(store_path) {
            failed.gone = store.media_gone_ids().unwrap_or_default();
            failed.resting = store.media_resting().unwrap_or_default();
            failed.fetches = failed.gone.clone();
        }
        failed
    }
}

/// Unix seconds now, for resting/gone stamps.
fn now_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| i64::try_from(since.as_secs()).unwrap_or(0))
}

/// How long a failed download rests before the next automatic
/// try, by attempts so far: minutes, then hours, then a day.
/// A refusal that exhausts [`REFUSED_TRIES`] spaced tries is
/// gone instead; a timeout or being offline only ever rests.
fn rest_for(attempts: u32) -> i64 {
    match attempts {
        0 | 1 => 5 * 60,
        2 => 30 * 60,
        3 => 2 * 60 * 60,
        4 => 6 * 60 * 60,
        _ => 24 * 60 * 60,
    }
}

/// Spaced host refusals after which a file the hosts will not
/// serve is gone for good, re-upload ask or not.
const REFUSED_TRIES: u32 = 3;

/// Why a download did not land, as the page says it. The client reports
/// a media host's refusal as free text inside [`ActionError::Rejected`],
/// so its wording is read here once: everywhere else asks this variant
/// rather than the message.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Refusal {
    /// WhatsApp's rate limit: waiting a little and asking again works.
    Busy,
    /// The media hosts refused the file although its link reads as
    /// live: only the sender's phone uploading it again can fetch it.
    Refused,
    /// There is no connection right now.
    Offline,
    /// The sender's phone answered the re-upload ask with
    /// nothing: it no longer has the file. Gone for good.
    Gone,
    /// The re-upload ask (or the network) timed out: the phone
    /// may be off or unreachable. Rests with backoff and tries
    /// again later; never gone on a timeout alone.
    Timeout,
    /// Anything else, as the client said it.
    Other(String),
}

impl Refusal {
    /// What `error` means for a download.
    fn of(error: &ActionError) -> Self {
        match error {
            ActionError::Busy => Self::Busy,
            ActionError::Offline | ActionError::Interrupted => Self::Offline,
            ActionError::InvalidAddress(_) => Self::Other(error.to_string()),
            ActionError::Rejected(said) => {
                // The client's own wording, read once, here. Each of these
                // is a file the sender's phone can upload again: a host's
                // refusal, every host failing ("every media host failed",
                // "all available media hosts") and a link the hosts no
                // longer know ("media not found/expired", status 404/410).
                let said_lower = said.to_lowercase();
                if said_lower.contains("no longer has the file") {
                    // The phone answered: nothing is left to ask
                    // for, however often anyone presses.
                    Self::Gone
                } else if said_lower.contains("timed out") || said_lower.contains("timeout") {
                    Self::Timeout
                } else if said_lower.contains("refused")
                    || said_lower.contains("media host")
                    || said_lower.contains("media not found")
                    // A reference the CDN rejected is gone, not slow: the
                    // client's own wording for it ("the CDN rejected the
                    // media reference", a 410) used to fall through to
                    // `Other`, so the one recovery that can still fetch the
                    // file — asking the sender's phone to upload it again —
                    // was never tried.
                    || said_lower.contains("rejected the media reference")
                    || (said_lower.contains("media") && said_lower.contains("410"))
                {
                    Self::Refused
                } else {
                    Self::Other(said.clone())
                }
            }
        }
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Busy => write!(f, "WhatsApp asked to slow down; trying again shortly"),
            Self::Refused => write!(
                f,
                "WhatsApp's media hosts refused this file; the sender's phone was asked to upload it again"
            ),
            Self::Offline => write!(f, "not connected to WhatsApp"),
            Self::Gone => write!(f, "the phone that sent it no longer has the file"),
            Self::Timeout => write!(
                f,
                "the sender's phone did not answer the re-upload ask in time; \
                 resting and trying again later"
            ),
            Self::Other(said) => write!(f, "{said}"),
        }
    }
}

#[cfg(test)]
mod refusal_tests {
    use super::*;

    fn rejected(said: &str) -> Refusal {
        Refusal::of(&ActionError::Rejected(said.to_owned()))
    }

    #[test]
    fn phone_no_longer_having_the_file_is_gone_for_good() {
        assert_eq!(
            rejected("the phone that sent it no longer has the file"),
            Refusal::Gone
        );
    }

    #[test]
    fn reupload_timeout_rests_never_gone() {
        assert_eq!(
            rejected("media retry Notification timed out"),
            Refusal::Timeout
        );
        assert!(rest_for(1) < rest_for(2) && rest_for(2) < rest_for(3));
        assert_eq!(rest_for(99), 24 * 60 * 60);
    }

    #[test]
    fn every_media_host_failing_asks_the_phone_again() {
        assert_eq!(rejected("every media host failed: 403"), Refusal::Refused);
    }

    #[test]
    fn no_media_hosts_left_asks_the_phone_again() {
        assert_eq!(
            rejected("Failed to download from all available media hosts"),
            Refusal::Refused
        );
    }

    #[test]
    fn media_not_found_or_expired_asks_the_phone_again() {
        for status in [404, 410] {
            assert_eq!(
                rejected(&format!(
                    "Download media not found/expired with status: {status}"
                )),
                Refusal::Refused
            );
        }
    }

    #[test]
    fn a_host_refusal_asks_the_phone_again() {
        assert_eq!(rejected("a media host refused the file"), Refusal::Refused);
    }

    #[test]
    fn anything_else_stays_as_the_client_said() {
        assert_eq!(
            rejected("auth token expired"),
            Refusal::Other("auth token expired".to_owned())
        );
        assert_eq!(Refusal::of(&ActionError::Busy), Refusal::Busy);
        assert_eq!(Refusal::of(&ActionError::Offline), Refusal::Offline);
    }
}

/// The picture format of `bytes`, if the clipboard can carry it.
fn picture_format(bytes: &[u8]) -> Option<ImageFormat> {
    match image::guess_format(bytes).ok()? {
        image::ImageFormat::Png => Some(ImageFormat::Png),
        image::ImageFormat::Jpeg => Some(ImageFormat::Jpeg),
        image::ImageFormat::WebP => Some(ImageFormat::Webp),
        image::ImageFormat::Gif => Some(ImageFormat::Gif),
        image::ImageFormat::Bmp => Some(ImageFormat::Bmp),
        image::ImageFormat::Tiff => Some(ImageFormat::Tiff),
        _ => None,
    }
}

/// Whether `from` and `dest` are the same file on disk.
fn same_file(from: &Path, dest: &Path) -> bool {
    match (std::fs::canonicalize(from), std::fs::canonicalize(dest)) {
        (Ok(from), Ok(dest)) => from == dest,
        _ => from == dest,
    }
}

fn save(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    }
    std::fs::write(path, bytes).map_err(|error| error.to_string())
}

/// Whether a download with no new bytes for `quiet` has stalled.
/// An unknown size (0) stalls only on silence: bytes flowing at any
/// size are progress, and the caller resets the clock on them. A
/// known size fully arrived is saving, never stalled.
fn has_stalled(bytes: u64, size: u64, quiet: std::time::Duration, recovering: bool) -> bool {
    let wait = if recovering {
        RECOVER_STALL_WAIT
    } else {
        STALL_WAIT
    };
    quiet >= wait && (size == 0 || bytes < size)
}

/// Whether a download press starts a download (and earns its one log
/// line): only for a file not here, not already fetching, and not
/// resting failed. Every other press is a repeat and does nothing.
fn press_starts(on_disk: bool, fetching: bool, failed: bool) -> bool {
    !on_disk && !fetching && !failed
}

#[cfg(test)]
mod tests {
    use super::{Download, RECOVER_STALL_WAIT, STALL_WAIT, has_stalled, press_starts};

    #[test]
    fn a_press_starts_only_a_missing_unfetched_unfailed_file() {
        assert!(press_starts(false, false, false));
        assert!(!press_starts(true, false, false), "already here");
        assert!(!press_starts(false, true, false), "already fetching");
        assert!(!press_starts(false, false, true), "resting failed");
        assert!(!press_starts(false, true, true), "failed, kept in fetching");
    }

    #[test]
    fn an_album_percent_never_counts_unknown_size_bytes() {
        let known = Download {
            received: 100_000,
            size: 1_000_000,
        };
        assert_eq!(Download::album_percent([known]), Some(10));
        // Five megabytes in against no known size must not read as
        // 100% of the known picture: no percent at all, so the pill
        // shows the remaining count instead.
        let unknown = Download {
            received: 5_000_000,
            size: 0,
        };
        assert_eq!(Download::album_percent([known, unknown]), None);
        assert_eq!(Download::album_percent([unknown]), None);
        assert_eq!(Download::album_percent([]), None);
        let done = Download {
            received: 2_000_000,
            size: 1_000_000,
        };
        assert_eq!(Download::album_percent([done]), Some(100), "clamped");
    }

    #[test]
    fn an_unknown_size_stalls_only_on_silence() {
        assert!(
            !has_stalled(500, 0, STALL_WAIT / 2, false),
            "flowing, size unknown"
        );
        assert!(
            has_stalled(500, 0, STALL_WAIT, false),
            "silent, size unknown"
        );
        assert!(
            has_stalled(0, 0, STALL_WAIT, false),
            "nothing arrived at all"
        );
        assert!(
            has_stalled(499, 500, STALL_WAIT, false),
            "short of the size"
        );
        assert!(
            !has_stalled(500, 500, STALL_WAIT * 2, false),
            "arrived: saving"
        );
    }

    #[test]
    fn a_recovery_gets_a_longer_silence_than_a_host_download() {
        // The phone uploading again may sit silent past the host
        // wait; only the longer recovery wait gives it up.
        assert!(!has_stalled(0, 0, STALL_WAIT, true), "phone still waking");
        assert!(
            !has_stalled(0, 0, RECOVER_STALL_WAIT / 2, true),
            "inside the recovery wait"
        );
        assert!(
            has_stalled(0, 0, RECOVER_STALL_WAIT, true),
            "silent past the recovery wait"
        );
    }

    #[test]
    fn an_unknown_size_shows_received_with_an_empty_ring() {
        let download = Download {
            received: 500,
            size: 0,
        };
        assert_eq!(download.received, 500);
        assert_eq!(download.fraction(), 0.0);
    }

    #[test]
    fn pressing_again_while_fetching_or_failed_never_restarts() {
        // One press starts it and logs its one line; the carousel
        // settling on every notify and tick then re-presses, and
        // after a refusal it re-presses still. None may start (or
        // log) again: hundreds of identical log lines in one second
        // was the hang.
        let mut starts = 0;
        let (mut fetching, mut failed) = (false, false);
        for _ in 0..500 {
            if press_starts(false, fetching, failed) {
                starts += 1;
                fetching = true;
            }
        }
        assert_eq!(starts, 1, "one press, one start, one log line");
        // It fails: fetching stays as the resting record, failed set.
        failed = true;
        for _ in 0..500 {
            if press_starts(false, fetching, failed) {
                starts += 1;
            }
        }
        assert_eq!(starts, 1, "a refused file is not retried by re-pressing");
    }
}

/// The new file name for a rename (fix262): the fixed sending
/// date-time `prefix`, then the user's `typed` part, then the
/// old extension — `YYYY-MM-DD_HH-MM-SS_<user name>.ext`. The
/// typed part is the suffix alone (a pasted full name has its
/// prefix/extension stripped back off); Windows-illegal
/// characters and reserved device names are refused, never
/// silently replaced.
fn renamed_name(shown: &str, typed: &str, prefix: &str) -> Result<String, String> {
    let mut typed = typed.trim();
    if let Some(rest) = typed.strip_prefix(prefix) {
        typed = rest;
    } else if super::folder::has_datetime_prefix(typed) {
        typed = &typed[20..];
    }
    if typed.is_empty() {
        return Err("Write a name first.".to_owned());
    }
    if typed.chars().any(|ch| {
        matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || (ch as u32) < 0x20
    }) {
        return Err("A file name cannot contain \\ / : * ? \" < > |".to_owned());
    }
    if typed.ends_with('.') || typed.ends_with(' ') {
        return Err("A file name cannot end with a dot or a space.".to_owned());
    }
    let old_ext = Path::new(shown)
        .extension()
        .map(|ext| ext.to_string_lossy().into_owned());
    let stem = match (&old_ext, Path::new(typed).extension()) {
        (Some(old), Some(new)) if new.to_string_lossy().eq_ignore_ascii_case(old) => {
            Path::new(typed)
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_else(|| typed.to_owned())
        }
        (Some(old), Some(_)) => return Err(format!("Keep the .{old} extension.")),
        _ => typed.to_owned(),
    };
    if stem.trim().is_empty() {
        return Err("Write a name first.".to_owned());
    }
    let reserved = stem.split('.').next().unwrap_or(&stem).to_ascii_uppercase();
    if matches!(reserved.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (reserved.len() == 4
            && (reserved.starts_with("COM") || reserved.starts_with("LPT"))
            && reserved[3..]
                .chars()
                .all(|ch| ch.is_ascii_digit() && ch != '0'))
    {
        return Err(format!("{reserved} is a reserved Windows name."));
    }
    Ok(match old_ext {
        Some(ext) => format!("{prefix}{stem}.{ext}"),
        None => format!("{prefix}{stem}"),
    })
}

#[cfg(test)]
mod block_tests {
    use super::{block_dangerous, unblock_dangerous};
    use std::path::PathBuf;

    fn dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("yayachats-fix562-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
    fn names(dir: &PathBuf) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir).unwrap()
            .flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    #[test]
    fn unblock_renames_only_and_leaves_one_file() {
        let dir = dir("rename");
        let blocked = dir.join("winbox.exe.blocked");
        std::fs::write(&blocked, b"MZ-bytes").unwrap();
        let real = unblock_dangerous(&blocked).unwrap();
        assert_eq!(real, dir.join("winbox.exe"));
        assert_eq!(names(&dir), ["winbox.exe"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unblock_from_stale_plain_path_drops_the_duplicate() {
        // fix562: the blocked file stands beside a same-size
        // plain duplicate a stale record re-downloaded; Remove
        // block addressed by the plain path renames the blocked
        // file and leaves exactly one file.
        let dir = dir("stale");
        std::fs::write(dir.join("winbox.exe.blocked"), b"MZ-bytes").unwrap();
        std::fs::write(dir.join("winbox.exe"), b"MZ-bytes").unwrap();
        let real = unblock_dangerous(&dir.join("winbox.exe")).unwrap();
        assert_eq!(real, dir.join("winbox.exe"));
        assert_eq!(names(&dir), ["winbox.exe"]);
        assert_eq!(std::fs::read(&real).unwrap(), b"MZ-bytes");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn block_with_blocked_twin_leaves_one_file() {
        let dir = dir("block");
        std::fs::write(dir.join("winbox.exe.blocked"), b"MZ-bytes").unwrap();
        std::fs::write(dir.join("winbox.exe"), b"MZ-bytes").unwrap();
        let blocked = block_dangerous(&dir.join("winbox.exe"));
        assert_eq!(blocked, dir.join("winbox.exe.blocked"));
        assert_eq!(names(&dir), ["winbox.exe.blocked"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod rename_tests {
    use super::renamed_name;

    const PREFIX: &str = "2026-12-23_11-19-32_";

    #[test]
    fn prefix_and_extension_are_fixed() {
        assert_eq!(
            renamed_name("2026-12-23_11-19-32_old.pdf", "Site report", PREFIX).unwrap(),
            "2026-12-23_11-19-32_Site report.pdf"
        );
        // An old unprefixed file gains the fixed part.
        assert_eq!(
            renamed_name("old.pdf", "Site report", PREFIX).unwrap(),
            "2026-12-23_11-19-32_Site report.pdf"
        );
        // A pasted full name cannot change the fixed parts.
        assert_eq!(
            renamed_name("old.pdf", "2020-01-01_00-00-00_Site report.pdf", PREFIX).unwrap(),
            "2026-12-23_11-19-32_Site report.pdf"
        );
        assert!(renamed_name("a.pdf", "Site report.docx", PREFIX).is_err());
        assert_eq!(renamed_name("photo", "beach", "").unwrap(), "beach");
    }

    #[test]
    fn illegal_names_are_refused() {
        for bad in ["", "  ", "a/b", "a:b", "name.", "CON", "com1"] {
            assert!(renamed_name("a.pdf", bad, PREFIX).is_err(), "{bad}");
        }
        assert_eq!(
            renamed_name("a.pdf", " تقرير الموقع ", PREFIX).unwrap(),
            "2026-12-23_11-19-32_تقرير الموقع.pdf"
        );
    }
}
