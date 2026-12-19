//! Photos read on this computer, so a search finds them by the words in
//! them: once the user turns it on, the reading models are downloaded and
//! every photo downloaded is read in turn, newest first, and kept.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use gpui::{AppContext as _, Context, Task};
use natizap_ocr::{TextModels, TextReader};
use natizap_protocol::ContentKind;

use super::MessageLog;
use crate::store::MessageStore;

/// How many photos are read between telling the settings how many are
/// left: each telling redraws every view of the log.
const TOLD_EVERY: usize = 25;

/// Photos read before the models are let go and reloaded: the queue
/// is every unread downloaded photo plus each new arrival, so on a
/// big backlog it may not empty for hours, and the models (and the
/// allocator pages each reading churned) were held the whole time —
/// the sustained ~600 MB. Letting go every batch hands the pages
/// back; reloading 29 MB of models per batch is the price.
const BATCH: usize = 25;

/// Where reading photos stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PhotoReading {
    /// Turned off.
    Off,
    /// The reading models are downloading.
    Fetching,
    /// Reading, about this many photos still to go.
    Reading(usize),
    /// Every photo downloaded is read; new ones are read as they come.
    Done,
    /// The models could not be had.
    Failed,
}

/// The photo reader, while turned on.
pub(super) struct Photos {
    models: TextModels,
    state: PhotoReading,
    /// Hands the reader photos as they finish downloading.
    arrivals: Option<async_channel::Sender<(String, PathBuf)>>,
    reading: Option<Task<()>>,
}

impl std::fmt::Debug for Photos {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Photos")
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

impl Photos {
    /// The reader of photos, its models kept in `models`; off until
    /// started.
    pub(super) fn new(models: TextModels) -> Self {
        Self {
            models,
            state: PhotoReading::Off,
            arrivals: None,
            reading: None,
        }
    }
}

impl MessageLog {
    /// Whether photos are read, so a search finds them by their words.
    pub(crate) fn reads_photos(&self) -> bool {
        self.prefs.photo_text
    }

    /// The models a photo is read with, for reading one on request in
    /// the viewer whether or not search reading is turned on.
    pub(crate) fn text_models(&self) -> TextModels {
        self.photos.models.clone()
    }

    /// Where reading photos stands.
    pub(crate) fn photo_reading(&self) -> PhotoReading {
        self.photos.state
    }

    /// Reads photos from now on, downloading the models first if need be,
    /// or stops, and keeps the choice.
    pub(crate) fn set_reads_photos(&mut self, on: bool, cx: &mut Context<Self>) {
        self.prefs.photo_text = on;
        self.keep_prefs(cx);
        if on {
            self.read_photos(cx);
        } else {
            self.photos.reading = None;
            self.photos.arrivals = None;
            self.photos.state = PhotoReading::Off;
            // Turning it off let go of the task but not the models:
            // the shared reader stayed loaded for the whole run.
            self.photos.models.release();
            gpui::process_memory::trim_process_memory();
            cx.notify();
        }
    }

    /// Hands the reader `message_id`, just downloaded to `file`, when it
    /// is a photo.
    pub(super) fn media_arrived(&self, kind: ContentKind, message_id: &str, file: PathBuf) {
        if kind == ContentKind::Photo
            && let Some(arrivals) = &self.photos.arrivals
        {
            let _ = arrivals.try_send((message_id.to_owned(), file));
        }
    }

    fn tell_reading(&mut self, state: PhotoReading, cx: &mut Context<Self>) {
        let worth_telling = match (self.photos.state, state) {
            (PhotoReading::Reading(_), PhotoReading::Reading(left)) => left % TOLD_EVERY == 0,
            (before, now) => before != now,
        };
        self.photos.state = state;
        if worth_telling {
            cx.notify();
        }
    }

    /// Goes on reading photos, at launch, when the user turned it on.
    pub(super) fn resume_reading_photos(&mut self, cx: &mut Context<Self>) {
        if self.prefs.photo_text {
            self.read_photos(cx);
        }
    }

    /// Starts reading every photo downloaded and not read yet, then each
    /// one as it arrives.
    fn read_photos(&mut self, cx: &mut Context<Self>) {
        let (arrivals, arrived) = async_channel::unbounded();
        self.photos.arrivals = Some(arrivals);
        let models = self.photos.models.clone();
        let path = self.store_path.clone();
        self.photos.state = if models.is_ready() {
            PhotoReading::Reading(0)
        } else {
            PhotoReading::Fetching
        };
        cx.notify();
        self.photos.reading = Some(cx.spawn(async move |this, cx| {
            let prepared = cx
                .background_spawn(async move {
                    models.download().map_err(|error| error.to_string())?;
                    let store = MessageStore::open(&path).map_err(|error| error.to_string())?;
                    let waiting = store.unread_photos().map_err(|error| error.to_string())?;
                    Ok::<_, String>((models, Arc::new(Mutex::new(store)), waiting))
                })
                .await;
            let (models, store, waiting) = match prepared {
                Ok(prepared) => prepared,
                Err(error) => {
                    tracing::warn!(%error, "photos are not read");
                    let _ = this.update(cx, |log, cx| log.tell_reading(PhotoReading::Failed, cx));
                    return;
                }
            };
            let mut queue = VecDeque::from(waiting);
            // Loaded only while photos wait, dropped when the queue
            // empties: the four models and their sessions were held
            // for the whole run, idle or not, after the first scan.
            let mut reader: Option<Arc<TextReader>> = None;
            let mut since_release = 0_usize;
            loop {
                // Photos just downloaded go first: they are the ones the
                // user is likeliest to look for.
                while let Ok(photo) = arrived.try_recv() {
                    queue.push_front(photo);
                }
                let state = match queue.len() {
                    0 => PhotoReading::Done,
                    left => PhotoReading::Reading(left),
                };
                if this
                    .update(cx, |log, cx| log.tell_reading(state, cx))
                    .is_err()
                {
                    return;
                }
                let Some((message_id, file)) = queue.pop_front() else {
                    reader = None;
                    models.release();
                    gpui::process_memory::trim_process_memory();
                    match arrived.recv().await {
                        Ok(photo) => queue.push_back(photo),
                        Err(_) => return,
                    }
                    continue;
                };
                if reader.is_none() {
                    let models = models.clone();
                    match cx
                        .background_spawn(async move { models.load_shared() })
                        .await
                    {
                        Ok(loaded) => reader = Some(loaded),
                        Err(error) => {
                            tracing::warn!(%error, "photos are not read");
                            let _ = this
                                .update(cx, |log, cx| log.tell_reading(PhotoReading::Failed, cx));
                            return;
                        }
                    }
                }
                let Some(reading) = reader.clone() else {
                    continue;
                };
                let store = Arc::clone(&store);
                cx.background_spawn(async move {
                    // Gone from disk: read when it is downloaded again.
                    if !file.is_file() {
                        return;
                    }
                    let text = reading.read(&file).unwrap_or_else(|error| {
                        tracing::warn!(%error, "a photo could not be read");
                        String::new()
                    });
                    let store = store.lock().unwrap_or_else(PoisonError::into_inner);
                    if let Err(error) = store.keep_photo_text(&message_id, &text) {
                        tracing::warn!(%error, "could not keep what a photo says");
                    }
                })
                .await;
                since_release += 1;
                if since_release >= BATCH {
                    since_release = 0;
                    reader = None;
                    models.release();
                    gpui::process_memory::trim_process_memory();
                }
            }
        }));
    }
}
