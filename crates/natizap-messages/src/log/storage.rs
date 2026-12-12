//! The storage page's work on the log: scanning what attachments
//! take, finding duplicates, and deleting files so their messages
//! show as not downloaded again. All of it off the UI thread.

use std::collections::{HashMap, HashSet};

use gpui::{App, AppContext as _, Context, Task};
use natizap_protocol::ChatId;

use super::{Input, MessageLog};
use crate::message::MessageChange;
use crate::storage::{self, DeleteOutcome, DuplicateGroup, ScanRoots, StorageReport, StoredFile};

impl MessageLog {
    /// What downloaded attachments take, scanned off the UI thread.
    /// `titles` names chats by address and `locked` is every address
    /// the locked chats go by, as the chat list knows them.
    pub(crate) fn storage_scan(
        &self,
        titles: HashMap<ChatId, String>,
        locked: HashSet<ChatId>,
        cx: &App,
    ) -> Task<StorageReport> {
        let store_path = self.store_path.clone();
        let roots = ScanRoots {
            media_dir: self.media_dir.clone(),
            download_folder: self.prefs.media_copies.clone(),
            account_folder: self.account_folder.clone(),
        };
        cx.background_spawn(async move { storage::scan(&store_path, &roots, &titles, &locked) })
    }

    /// The duplicate groups among `files`, hashed off the UI thread;
    /// the flag says the hashing cap left some ungrouped.
    pub(crate) fn storage_duplicates(
        &self,
        files: Vec<StoredFile>,
        cx: &App,
    ) -> Task<(Vec<DuplicateGroup>, bool)> {
        cx.background_spawn(async move { storage::duplicates(&files) })
    }

    /// Deletes `files` off the UI thread and clears every recorded
    /// path to the ones that went, so their messages show as not
    /// downloaded; they do not download on their own after this, in
    /// this run or a later one (the store remembers them as
    /// forgotten), only when asked for in their chat. A file that
    /// could not be deleted keeps its recorded path, so no second
    /// copy is downloaded beside it. Returns what the deletion did.
    pub(crate) fn delete_stored(
        &mut self,
        files: Vec<StoredFile>,
        cx: &mut Context<Self>,
    ) -> Task<DeleteOutcome> {
        for file in &files {
            if let Some(id) = &file.message_id {
                self.stopped.insert(id.clone());
                // A queued download of the same message would only
                // put the file back; take it out of the queue.
                self.background
                    .waiting
                    .retain(|waiting| waiting.message_id != *id);
                self.background
                    .asked
                    .retain(|(waiting, _)| waiting.message_id != *id);
            }
        }
        let deleting = cx.background_spawn(async move { storage::delete_files(&files) });
        let inputs = self.input_sender();
        cx.spawn(async move |log, cx| {
            let outcome = deleting.await;
            for path in &outcome.removed {
                super::enqueue_to(
                    &inputs,
                    Input::from(MessageChange::MediaForgotten { file: path.clone() }),
                );
            }
            let _ = log.update(cx, |_, cx| cx.notify());
            outcome
        })
    }
}
