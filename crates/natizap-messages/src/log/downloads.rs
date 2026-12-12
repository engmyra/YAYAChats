//! Downloading attachments, opening, saving and copying them, and taking
//! stills of videos.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

use gpui::{AppContext as _, ClipboardItem, Context, Image, ImageFormat, Task};
use natizap_playback::save_poster;
use natizap_protocol::{ActionError, ContentKind, Received};

use super::jobs::DownloadState;
use super::{Input, MessageLog, SoundReady};
use crate::first_page;
use crate::media::{Fetch, PosterJob, PosterSource};
use crate::message::MessageChange;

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
    OpenExternal,
    /// Play a sticker's sound in its bubble once both are on disk.
    PlaySound,
}

impl MessageLog {
    /// Opens an attachment, downloading it first if needed.
    pub(crate) fn open_media(&mut self, fetch: Fetch, file: Option<&Path>, cx: &mut Context<Self>) {
        self.when_on_disk(fetch, file, Then::Open, cx);
    }

    /// Downloads a photo to be shown large, if it is not here yet.
    pub(crate) fn download(&mut self, fetch: Fetch, cx: &mut Context<Self>) {
        if self.saved_file(&fetch).is_none() {
            self.fetch(fetch, Then::Manual, cx);
        }
    }

    /// Plays a sticker's sound in its bubble, downloading the sticker
    /// and its sound first if either is missing. The sound is its own
    /// file beside the sticker, so one already here plays at once and
    /// one missing alone is fetched alone.
    pub(crate) fn open_sticker_sound(&mut self, fetch: Fetch, cx: &mut Context<Self>) {
        let Some(sound_path) = fetch.sound_path_in(&self.media_dir) else {
            return;
        };
        if sound_path.exists() {
            cx.emit(SoundReady {
                message_id: fetch.message_id,
                file: sound_path,
            });
            return;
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
        self.when_on_disk(fetch, file, Then::OpenExternal, cx);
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
            Then::Keep | Then::Manual => {}
            Then::PlaySound => {
                if let Some(file) = sound.filter(|file| file.exists()) {
                    cx.emit(SoundReady { message_id, file });
                }
            }
            Then::Open => Self::reveal(kind, message_id, file, cx),
            Then::ShowInFolder => cx.reveal_path(&file),
            Then::OpenExternal => cx.open_with_system(&file),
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

    /// Where `fetch`'s attachment was downloaded to, once it was.
    pub(crate) fn saved_file(&self, fetch: &Fetch) -> Option<PathBuf> {
        Some(fetch.path_in(&self.media_dir))
            .filter(|path| path.exists())
            .or_else(|| self.in_download_folder(fetch))
    }

    /// Sound plays in its bubble; other files open in the system's app for
    /// them. Photos and videos open in the carousel, never here.
    fn reveal(kind: ContentKind, message_id: String, file: PathBuf, cx: &mut Context<Self>) {
        match kind {
            ContentKind::VoiceMessage | ContentKind::Audio => {
                cx.emit(SoundReady { message_id, file });
            }
            _ => cx.open_with_system(&file),
        }
    }

    /// Downloads an attachment to the media folder, then records where it
    /// went and does `then` with it. A download already under way does
    /// `then` too when it lands.
    pub(super) fn fetch(&mut self, fetch: Fetch, then: Then, cx: &mut Context<Self>) {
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
        self.stopped.remove(&fetch.message_id);
        // Already on disk — in its date folder, where downloads went
        // before date folders, or natizap's media folder: keep that
        // file where it is, record it, and do what waited on it,
        // rather than fetching a second copy beside it.
        let sound = fetch.sound_path_in(&self.media_dir);
        // A sticker whose sound is still missing downloads for the
        // sound, as before: the sticker alone does not settle it.
        let sound_missing = then == Then::PlaySound && !sound.as_deref().is_some_and(Path::exists);
        if !sound_missing
            && !self.fetching.contains_key(&fetch.message_id)
            && let Some(file) = self.saved_file(&fetch)
        {
            self.fetching.insert(fetch.message_id.clone(), vec![then]);
            self.saved(fetch.kind, &fetch.message_id, &file, sound, None, cx);
            return;
        }
        let background = then == Then::Keep;
        if !background {
            // Asked for now: it no longer waits its turn.
            self.background
                .waiting
                .retain(|waiting| waiting.message_id != fetch.message_id);
        }
        if background && !self.fetching.contains_key(&fetch.message_id) {
            if self.background.running >= BACKGROUND_AT_ONCE || self.background.resting {
                if !self
                    .background
                    .waiting
                    .iter()
                    .any(|waiting| waiting.message_id == fetch.message_id)
                {
                    self.background.waiting.push_back(fetch.clone());
                }
                self.note_job(&fetch, &then, DownloadState::Queued);
                cx.notify();
                return;
            }
            self.background.running += 1;
        }
        if let Some(waiting) = self.fetching.get_mut(&fetch.message_id) {
            if then != Then::Keep {
                waiting.push(then.clone());
            }
            self.note_job(&fetch, &then, DownloadState::Active);
            cx.notify();
            return;
        }
        // Asked for by hand still waits its turn past a few at once:
        // an album's Download all, or a run of old files in an
        // archived chat whose links expired, otherwise starts every
        // fetch (and every re-upload request to the sender's phone)
        // together, and the decrypting and hashing of them all at
        // once is what froze the app. Queued ones show as queued on
        // the Downloads page and start as running ones finish.
        if !background && self.running.len() >= AT_ONCE {
            match self
                .background
                .asked
                .iter_mut()
                .find(|(waiting, _)| waiting.message_id == fetch.message_id)
            {
                Some((_, thens)) => {
                    if !thens.contains(&then) {
                        thens.push(then.clone());
                    }
                }
                None => self
                    .background
                    .asked
                    .push_back((fetch.clone(), vec![then.clone()])),
            }
            self.note_job(&fetch, &then, DownloadState::Queued);
            cx.notify();
            return;
        }
        self.note_job(&fetch, &then, DownloadState::Active);
        self.fetching.insert(fetch.message_id.clone(), vec![then]);
        let retry = background.then(|| fetch.clone());
        let path = self.download_target(&fetch);
        let protocol = self.protocol.read(cx);
        // A sticker's sound travels with it: fetched beside the sticker
        // so the badge plays at once, and never holding the sticker up
        // when it fails. One already here is not fetched again, and an
        // expired one waits for a tap rather than asking the sender's
        // phone to upload it again for every chat shown.
        let sound_path = fetch.sound_path_in(&self.media_dir);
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
        let expired = fetch.media.link_expired();
        let downloading: Task<Result<Downloaded, ActionError>> = if expired {
            // Old media, as an archived chat holds, waits on the
            // sender's phone uploading it again: show the ring (and
            // its stop button) meanwhile, as a tracked download
            // does, instead of leaving the download disc up with
            // nothing seeming to happen.
            if let Some(size) = fetch.media.size.filter(|size| *size > 0) {
                self.receiving
                    .insert(fetch.message_id.clone(), (Received::default(), size));
            }
            let recovering = protocol.recover(fetch.kind, fetch.media, fetch.origin, cx);
            cx.background_spawn(async move {
                let (bytes, media) = recovering.await?;
                Ok((bytes, Some(media.direct_path)))
            })
        } else {
            let received = Received::default();
            if let Some(size) = fetch.media.size.filter(|size| *size > 0) {
                self.receiving
                    .insert(fetch.message_id.clone(), (received.clone(), size));
            }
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
                }
                Err(error) => Err(error.to_string()),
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
                }
                if let Some(retry) = retry.filter(|_| busy) {
                    // WhatsApp asked to slow down: this one waits its turn
                    // again, and the rest wait with it.
                    log.fetching.remove(&message_id);
                    log.background.waiting.push_front(retry);
                    log.set_job_state(&message_id, DownloadState::Queued);
                    log.rest_background(cx);
                    log.next_asked(cx);
                    cx.notify();
                    return;
                }
                match saved {
                    Ok(direct_path) => {
                        log.saved(kind, &message_id, &path, sound_path, direct_path, cx)
                    }
                    // Stays in `fetching` so a failing file is not retried on
                    // every refresh, until the connection comes back; what
                    // waited on it is dropped.
                    Err(error) => {
                        tracing::warn!(%error, "could not download an attachment");
                        if let Some(waiting) = log.fetching.get_mut(&message_id) {
                            waiting.clear();
                        }
                        log.fail_job(&message_id, &error);
                        log.failed.fetches.insert(message_id);
                    }
                }
                cx.notify();
                log.next_asked(cx);
                if background {
                    log.next_background(cx);
                }
            });
        });
        let started = std::time::Instant::now();
        self.running.insert(
            id.clone(),
            Running {
                task,
                background,
                started,
            },
        );
        if expired {
            // The phone may never answer the re-upload request (off,
            // or the file gone): without a bound this download, its
            // progress tick and its queue slot hang for good, which
            // in an archived chat read as the whole app hanging.
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(REUPLOAD_WAIT).await;
                let _ = this.update(cx, |log, cx| log.expire_fetch(&id, started, cx));
            })
            .detach();
        }
        self.tick_downloads(cx);
        cx.notify();
    }

    /// Stops downloading message `message_id`'s attachment, as its ring's
    /// button asked. It downloads again only when asked for.
    pub(crate) fn stop_download(&mut self, message_id: &str, cx: &mut Context<Self>) {
        let Some(running) = self.running.remove(message_id) else {
            // Queued behind the cap, not running yet: stopping takes
            // it out of the queue.
            let queued = self.background.asked.len();
            self.background
                .asked
                .retain(|(waiting, _)| waiting.message_id != message_id);
            if self.background.asked.len() != queued {
                self.forget_job(message_id);
                self.stopped.insert(message_id.to_owned());
                cx.notify();
            }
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
        }
        self.next_asked(cx);
        cx.notify();
    }

    /// Gives up on the expired-link download of `message_id` that
    /// started at `started`: the sender's phone did not upload it
    /// again in time. It fails as a download that could not land
    /// does, freeing its place for the next queued one; asking
    /// again by hand retries it.
    fn expire_fetch(
        &mut self,
        message_id: &str,
        started: std::time::Instant,
        cx: &mut Context<Self>,
    ) {
        if self
            .running
            .get(message_id)
            .is_none_or(|running| running.started != started)
        {
            return;
        }
        let Some(running) = self.running.remove(message_id) else {
            return;
        };
        drop(running.task);
        self.receiving.remove(message_id);
        if let Some(waiting) = self.fetching.get_mut(message_id) {
            waiting.clear();
        }
        self.fail_job(
            message_id,
            "the phone that sent it did not upload it again in time",
        );
        self.failed.fetches.insert(message_id.to_owned());
        if running.background {
            self.background.running = self.background.running.saturating_sub(1);
            self.next_background(cx);
        }
        self.next_asked(cx);
        cx.notify();
    }

    /// Starts what was asked for by hand and queued behind the cap,
    /// as many as may go at once.
    pub(super) fn next_asked(&mut self, cx: &mut Context<Self>) {
        while self.running.len() < AT_ONCE {
            let Some((fetch, thens)) = self.background.asked.pop_front() else {
                return;
            };
            for then in thens {
                self.fetch(fetch.clone(), then, cx);
            }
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
        let waiting = self.fetching.remove(message_id).unwrap_or_default();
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
                let download = Download {
                    received: received.bytes().min(*size),
                    size: *size,
                };
                (id.clone(), download)
            })
            .collect()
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
        // Also keeps a still that cannot be made from being retried on every
        // refresh, until the connection comes back.
        if !self.posters.insert(job.fetch.message_id.clone()) {
            return;
        }
        let poster = job.fetch.poster_path_in(&self.media_dir);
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
        let failed = std::mem::take(&mut self.failed);
        if failed.fetches.is_empty() && failed.posters.is_empty() {
            return;
        }
        tracing::info!(
            downloads = failed.fetches.len(),
            stills = failed.posters.len(),
            "trying failed attachments again"
        );
        self.fetching.retain(|id, _| !failed.fetches.contains(id));
        self.posters.retain(|id| !failed.posters.contains(id));
        self.forget_failed_jobs();
        self.send_input(Input::Refresh);
        cx.notify();
    }
}

/// How many attachments download at once without being asked for. Each
/// failed download makes the client ask WhatsApp for its media servers
/// again; a chat's worth of old attachments at once runs into WhatsApp's
/// rate limit, which then refuses everything for a while.
const BACKGROUND_AT_ONCE: usize = 2;
/// How many attachments download at once in all, asked for by hand
/// included; the rest queue. Each one is decrypted and hashed as it
/// lands, and an expired link also asks the sender's phone to upload
/// it again, so an album or an archived chat's old media started
/// together saturates the machine and WhatsApp alike.
const AT_ONCE: usize = 3;
/// How long an expired link's download waits for the sender's phone
/// to upload the file again (and for it to arrive) before giving up.
const REUPLOAD_WAIT: std::time::Duration = std::time::Duration::from_secs(120);
/// How long they wait once WhatsApp says it is asked too often.
const BACKGROUND_REST: std::time::Duration = std::time::Duration::from_secs(30);

/// Attachments downloading without being asked for, and those waiting.
#[derive(Debug, Default)]
pub(super) struct Background {
    pub(super) running: usize,
    pub(super) waiting: VecDeque<Fetch>,
    /// Asked for by hand, queued behind [`AT_ONCE`], with what waits
    /// on each.
    pub(super) asked: VecDeque<(Fetch, Vec<Then>)>,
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
    /// When it started, so a re-upload watchdog only ever gives up
    /// on the attempt it was set for.
    pub(super) started: std::time::Instant,
}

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
        (self.received as f32 / self.size.max(1) as f32).clamp(0.0, 1.0)
    }
}

/// Downloads and stills that failed, by message id.
#[derive(Debug, Default)]
pub(super) struct Failed {
    pub(super) fetches: HashSet<String>,
    posters: HashSet<String>,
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
