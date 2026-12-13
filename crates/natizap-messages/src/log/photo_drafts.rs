//! Photo drafts beside the message store: saving the files staged in
//! the preview, listing a chat's drafts, and forgetting them once sent
//! or deleted. All of it off the UI thread; the files live under
//! `drafts/` in the account's folder, the index in the store.

use std::path::PathBuf;

use gpui::{App, AppContext as _, Task};

use super::{MessageLog, Pane};
use crate::photo_drafts::{self, PhotoDraft};
use crate::store::MessageStore;

impl MessageLog {
    /// Where the message store lives; the drafts folder is beside it.
    pub(crate) fn store_path(&self) -> std::path::PathBuf {
        self.store_path.clone()
    }

    /// The photo drafts kept for the chat `pane` shows, oldest first.
    /// One whose files are no longer whole is forgotten, folder and
    /// index alike, rather than offered broken.
    pub(crate) fn photo_drafts_here(&self, pane: Pane, cx: &App) -> Task<Vec<PhotoDraft>> {
        let chats: Vec<String> = self
            .open_chat(pane)
            .map(|chat| {
                chat.addresses
                    .iter()
                    .map(|address| address.as_str().to_owned())
                    .collect()
            })
            .unwrap_or_default();
        let path = self.store_path.clone();
        cx.background_spawn(async move {
            let root = photo_drafts::drafts_dir(&path);
            let Ok(store) = MessageStore::open_reading(&path) else {
                return Vec::new();
            };
            let addresses: Vec<&str> = chats.iter().map(String::as_str).collect();
            let kept = store.photo_drafts(&addresses).unwrap_or_else(|error| {
                tracing::warn!(%error, "could not read the photo drafts");
                Vec::new()
            });
            let mut whole = Vec::new();
            for draft in kept {
                if draft.whole(&root) {
                    whole.push(draft);
                } else {
                    let _ = store.forget_photo_draft(&draft.id);
                    photo_drafts::remove(&root, &draft.id);
                }
            }
            whole
        })
    }

    /// Keeps `files` (path and caption each) as the photo draft for
    /// `chat`: copied into the drafts folder and indexed, so they
    /// survive a restart whatever happens to the originals. With
    /// `replace`, that draft is updated in place under its own id, so
    /// keeping the draft on every change copies nothing twice.
    pub(crate) fn save_photo_draft(
        &self,
        chat: String,
        files: Vec<(PathBuf, String)>,
        as_document: bool,
        view_once: bool,
        replace: Option<String>,
        cx: &App,
    ) -> Task<Result<PhotoDraft, String>> {
        let path = self.store_path.clone();
        cx.background_spawn(async move {
            let root = photo_drafts::drafts_dir(&path);
            let id = replace
                .filter(|id| photo_drafts::plain_id(id))
                .unwrap_or_else(photo_drafts::new_id);
            let kept = photo_drafts::copy_in_replacing(&root, &id, &files)
                .map_err(|error| error.to_string())?;
            let draft = PhotoDraft {
                id,
                chat,
                created_at: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |since| i64::try_from(since.as_secs()).unwrap_or(0)),
                as_document,
                view_once,
                files: kept,
            };
            let indexed = MessageStore::open(&path)
                .and_then(|store| store.keep_photo_draft(&draft))
                .map_err(|error| error.to_string());
            if let Err(error) = indexed {
                photo_drafts::remove(&root, &draft.id);
                return Err(error);
            }
            Ok(draft)
        })
    }

    /// Forgets the photo draft `id`, folder and index alike.
    pub(crate) fn delete_photo_draft(&self, id: String, cx: &App) -> Task<()> {
        let path = self.store_path.clone();
        cx.background_spawn(async move {
            forget(&path, &id);
        })
    }

    /// Takes the photo draft `id` to send its `files` (path and caption
    /// each, as the preview handed them over): the files are copied out
    /// first, and only then is the draft forgotten, so a copy that
    /// fails leaves the draft whole to try again, and deleting the
    /// draft cannot take the files from under the send that reads them.
    pub(crate) fn take_photo_draft(
        &self,
        id: String,
        files: Vec<(PathBuf, Option<String>)>,
        cx: &App,
    ) -> Task<Result<Vec<(PathBuf, Option<String>)>, String>> {
        let path = self.store_path.clone();
        cx.background_spawn(async move {
            let copied = photo_drafts::copy_out(&files).map_err(|error| error.to_string())?;
            forget(&path, &id);
            Ok(copied)
        })
    }
}

/// Forgets one draft's folder and index row.
fn forget(store_path: &std::path::Path, id: &str) {
    photo_drafts::remove(&photo_drafts::drafts_dir(store_path), id);
    match MessageStore::open(store_path).and_then(|store| store.forget_photo_draft(id)) {
        Ok(()) => {}
        Err(error) => tracing::warn!(%error, "could not forget a photo draft"),
    }
}
