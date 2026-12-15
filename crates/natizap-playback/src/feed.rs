//! The newest picture of a live video, handed from the thread that makes
//! pictures to the view that draws them: older ones never drawn are
//! dropped, so a slow screen shows the present, not a backlog.

use std::sync::{Arc, Mutex, PoisonError};

use crate::Picture;

/// A live video's newest picture, to draw.
#[derive(Debug, Clone)]
pub struct VideoFeed {
    newest: Arc<Mutex<Option<Picture>>>,
    arrived: async_channel::Receiver<()>,
    tap: Arc<Mutex<Option<async_channel::Sender<Picture>>>>,
}

impl VideoFeed {
    /// The newest picture since the last one taken, if any.
    #[must_use]
    pub fn take(&self) -> Option<Picture> {
        self.newest
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    /// Ready each time a new picture arrived; closed once the video ended.
    #[must_use]
    pub fn arrivals(&self) -> async_channel::Receiver<()> {
        self.arrived.clone()
    }

    /// Every picture from now on, copied to the returned end as it is
    /// shown, for a call recording: the view still takes the newest
    /// as before. One tap at a time; a new one replaces the old, and
    /// pictures are dropped rather than queued when the tap's reader
    /// falls behind, so recording can never slow the call's video.
    #[must_use]
    pub fn tap(&self) -> async_channel::Receiver<Picture> {
        // Two seconds of pictures at the call's cadence.
        let (sender, receiver) = async_channel::bounded(30);
        *self.tap.lock().unwrap_or_else(PoisonError::into_inner) = Some(sender);
        receiver
    }
}

/// The making end of a [`VideoFeed`].
#[derive(Debug)]
pub(crate) struct FeedWriter {
    newest: Arc<Mutex<Option<Picture>>>,
    arrive: async_channel::Sender<()>,
    tap: Arc<Mutex<Option<async_channel::Sender<Picture>>>>,
}

impl FeedWriter {
    /// Makes `picture` the newest, replacing one never taken.
    pub(crate) fn show(&self, picture: Picture) {
        {
            let mut tap = self.tap.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(sender) = tap.as_ref()
                && sender.try_send(picture.clone()).is_err()
                && sender.is_closed()
            {
                // The recording ended; stop copying pictures for it.
                *tap = None;
            }
        }
        *self.newest.lock().unwrap_or_else(PoisonError::into_inner) = Some(picture);
        // Full means a wake-up is already waiting.
        let _ = self.arrive.try_send(());
    }
}

/// A feed and its making end.
pub(crate) fn feed() -> (FeedWriter, VideoFeed) {
    let newest: Arc<Mutex<Option<Picture>>> = Arc::default();
    let tap: Arc<Mutex<Option<async_channel::Sender<Picture>>>> = Arc::default();
    let (arrive, arrived) = async_channel::bounded(1);
    (
        FeedWriter {
            newest: Arc::clone(&newest),
            arrive,
            tap: Arc::clone(&tap),
        },
        VideoFeed {
            newest,
            arrived,
            tap,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::feed;
    use crate::Picture;

    fn picture(width: u32) -> Picture {
        Picture {
            width,
            height: 2,
            bgra: vec![0; width as usize * 8],
        }
    }

    #[test]
    fn shows_only_the_newest_picture_once() {
        let (writer, feed) = feed();
        writer.show(picture(2));
        writer.show(picture(4));
        assert_eq!(feed.take().map(|picture| picture.width), Some(4));
        assert_eq!(feed.take(), None);
        assert!(feed.arrivals().try_recv().is_ok());
    }

    #[test]
    fn a_tap_copies_every_picture_and_the_view_still_takes_the_newest() {
        let (writer, feed) = feed();
        writer.show(picture(2));
        let tap = feed.tap();
        writer.show(picture(4));
        writer.show(picture(6));
        // Only pictures shown after the tap was made.
        assert_eq!(tap.try_recv().map(|picture| picture.width), Ok(4));
        assert_eq!(tap.try_recv().map(|picture| picture.width), Ok(6));
        assert_eq!(feed.take().map(|picture| picture.width), Some(6));
    }
}
