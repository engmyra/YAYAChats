//! The open photo or video, and the chat's other photos and videos around
//! it, as the carousel walks through them.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use gpui::{AnyView, Entity, FocusHandle, Pixels, Point, ScrollHandle, Task};
use natizap_protocol::ChatId;
use natizap_ui::TextInput;
use natizap_ui::Zoom;

use crate::items::MediaView;
use crate::library::Shelved;

/// Which way the carousel last moved, to slide the next item in from that
/// side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Moved {
    /// It just opened: nothing to slide from.
    Opened,
    /// To an older item, which comes in from the left.
    Older,
    /// To a newer item, which comes in from the right.
    Newer,
}

/// A step through the photos and videos.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Toward {
    Older,
    Newer,
}

/// Text scanned from the photo showing, in the viewer's side panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ScanState {
    /// The reading models are not downloaded yet; asking first, as
    /// turning photo search on does.
    NeedsModels,
    /// The models are downloading, then the photo is read.
    Downloading,
    /// The photo is being read.
    Scanning,
    /// What it says, in `scan_input` for selecting and copying.
    Text,
    /// It holds no words the reader knows.
    Empty,
    /// Why it could not be read.
    Failed(String),
}

/// One scan of the photo showing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Scan {
    /// The message the photo came in; a late answer for another is dropped.
    pub(crate) message_id: String,
    pub(crate) state: ScanState,
    /// Set once Copy all has put the text on the clipboard.
    pub(crate) copied: bool,
}

/// The carousel over a chat's photos and videos.
pub(crate) struct Carousel {
    /// Every address of the chat they came in.
    pub(crate) chats: Vec<ChatId>,
    /// The chat's photos and videos, newest first, once read.
    shelf: Arc<[Shelved]>,
    /// What shows: the item opened, until the shelf is read.
    current: MediaView,
    /// Where `current` is on the shelf, once read and found.
    at: Option<usize>,
    pub(crate) moved: Moved,
    /// When this opening began, for the open-to-first-paint
    /// timing line in the log.
    pub(crate) opened_at: Instant,
    /// The first-paint timing line has been logged.
    pub(crate) paint_logged: bool,
    /// Small copies made while it shows, by index into the shelf.
    pub(crate) made: HashMap<usize, PathBuf>,
    /// The video playing, by message id, as the app handed it over.
    player: Option<(String, AnyView)>,
    /// The video a player was last asked for, so it is asked once.
    pub(crate) asked: Option<String>,
    /// Items whose download this opening already asked for: asked
    /// once each, so a refused file is not asked for again on
    /// every redraw the failure itself causes — that loop kept
    /// the view loading and pressed WhatsApp without pause.
    /// Closing and reopening asks again, as a press does.
    pub(crate) download_asked: HashSet<String>,
    /// Items already failed when stepped to in this opening: the
    /// viewer keeps showing their refusal banner instead of
    /// closing with a floating message, as it does for a download
    /// this opening asked for that then failed.
    pub(crate) failed_shown: HashSet<String>,
    /// The strip of small pictures under the stage.
    pub(crate) strip: ScrollHandle,
    pub(crate) focus: FocusHandle,
    /// Where a right click opened its menu.
    pub(crate) menu: Option<Point<Pixels>>,
    /// How far the photo is zoomed and moved.
    pub(crate) zoom: Zoom,
    /// Where the pointer was as the zoomed photo is dragged.
    pub(crate) dragging: Option<Point<Pixels>>,
    /// It shows a photo or video that opens only once: alone, with nothing
    /// to save, copy or step to, and gone once closed.
    pub(crate) view_once: bool,
    /// Text scanned from the photo showing, while its panel shows.
    pub(crate) scan: Option<Scan>,
    /// The scanned text, selectable and correctable before copying.
    pub(crate) scan_input: Option<Entity<TextInput>>,
    /// The scan running, dropped when the carousel moves or closes.
    pub(crate) scanning: Task<()>,
    _reading: Task<()>,
    pub(crate) making: Task<()>,
}

impl std::fmt::Debug for Carousel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Carousel")
            .field("current", &self.current.fetch.message_id)
            .field("at", &self.at)
            .finish_non_exhaustive()
    }
}

impl Carousel {
    /// Opens on `media`, among the photos and videos of `chats` once
    /// `reading` has read them.
    pub(crate) fn new(
        media: MediaView,
        chats: Vec<ChatId>,
        focus: FocusHandle,
        reading: Task<()>,
    ) -> Self {
        Self {
            chats,
            shelf: Arc::from([]),
            current: media,
            at: None,
            moved: Moved::Opened,
            opened_at: Instant::now(),
            paint_logged: false,
            made: HashMap::new(),
            player: None,
            asked: None,
            download_asked: HashSet::new(),
            failed_shown: HashSet::new(),
            strip: ScrollHandle::new(),
            focus,
            menu: None,
            zoom: Zoom::default(),
            dragging: None,
            view_once: false,
            scan: None,
            scan_input: None,
            scanning: Task::ready(()),
            _reading: reading,
            making: Task::ready(()),
        }
    }

    /// Opens on `media` alone, a photo or video that opens only once.
    pub(crate) fn sealed(media: MediaView, focus: FocusHandle) -> Self {
        Self {
            view_once: true,
            ..Self::new(media, Vec::new(), focus, Task::ready(()))
        }
    }

    /// What shows.
    pub(crate) fn current(&self) -> &MediaView {
        &self.current
    }

    /// The chat's photos and videos, newest first; empty until read.
    pub(crate) fn shelf(&self) -> &[Shelved] {
        &self.shelf
    }

    /// Where what shows is on the shelf.
    pub(crate) fn at(&self) -> Option<usize> {
        self.at
    }

    /// Takes the chat's photos and videos as read, finding what shows
    /// among them.
    pub(crate) fn shelve(&mut self, items: Vec<Shelved>) {
        self.at = position_of(&items, &self.current.fetch.message_id);
        self.shelf = Arc::from(items);
    }

    /// The downloaded items a step each way from what shows, once
    /// the shelf is read: preloaded so stepping to either is
    /// instant.
    pub(crate) fn neighbours(&self) -> Vec<MediaView> {
        [Toward::Newer, Toward::Older]
            .into_iter()
            .filter_map(|toward| self.next_downloaded(toward))
            .filter_map(|index| self.shelf.get(index))
            .map(|item| item.media.clone())
            .collect()
    }

    /// Where a step `toward` lands: the nearest downloaded item
    /// that way. Not-downloaded items between downloaded ones are
    /// skipped, never landed on: stepping onto one only showed
    /// its refusal banner ("This file could not be downloaded")
    /// between two pictures that open. Downloading one stays an
    /// explicit press on its bubble or Downloads row, which opens
    /// it directly; what shows now may itself be not downloaded
    /// yet, opened that way.
    fn next_downloaded(&self, toward: Toward) -> Option<usize> {
        let at = self.at?;
        step_to(at, self.shelf.len(), toward, |index| {
            self.shelf[index].downloaded
        })
    }

    /// Whether there is a downloaded item `toward` from what shows.
    pub(crate) fn can_step(&self, toward: Toward) -> bool {
        self.next_downloaded(toward).is_some()
    }

    /// Moves to the nearest downloaded item `toward`, skipping
    /// not-downloaded ones, if there is one. Returns whether it
    /// moved.
    pub(crate) fn step(&mut self, toward: Toward) -> bool {
        match self.next_downloaded(toward) {
            Some(index) => self.go(index),
            None => false,
        }
    }

    /// Moves to the item at `index` on the shelf. Returns whether it moved.
    pub(crate) fn go(&mut self, index: usize) -> bool {
        let (Some(at), Some(item)) = (self.at, self.shelf.get(index)) else {
            return false;
        };
        if index == at {
            return false;
        }
        // Newer items sit earlier on the shelf.
        self.moved = if index < at {
            Moved::Newer
        } else {
            Moved::Older
        };
        self.current = item.media.clone();
        self.at = Some(index);
        self.player = None;
        self.asked = None;
        self.menu = None;
        self.scan = None;
        self.scan_input = None;
        self.scanning = Task::ready(());
        self.zoom = Zoom::default();
        self.dragging = None;
        true
    }

    /// The player for what shows, when it is a video being played.
    pub(crate) fn player(&self) -> Option<&AnyView> {
        self.player
            .as_ref()
            .filter(|(id, _)| *id == self.current.fetch.message_id)
            .map(|(_, player)| player)
    }

    /// Plays `player` if it is for what shows; a late answer for a video
    /// already moved past is dropped.
    pub(crate) fn play(&mut self, message_id: &str, player: AnyView) {
        if self.current.fetch.message_id == message_id {
            self.player = Some((message_id.to_owned(), player));
        }
    }
}

/// Where message `id`'s item is on `shelf`.
fn position_of(shelf: &[Shelved], id: &str) -> Option<usize> {
    shelf
        .iter()
        .position(|item| item.media.fetch.message_id == id)
}

/// The index one step `toward` from `at` on a shelf of `len` items, newest
/// first, if there is one.
fn step(at: usize, len: usize, toward: Toward) -> Option<usize> {
    match toward {
        Toward::Newer => at.checked_sub(1),
        Toward::Older => Some(at + 1).filter(|next| *next < len),
    }
}

/// The index a step `toward` from `at` lands on: the nearest item
/// that way for which `downloaded` holds, skipping the rest, if
/// there is one.
fn step_to(
    at: usize,
    len: usize,
    toward: Toward,
    downloaded: impl Fn(usize) -> bool,
) -> Option<usize> {
    let mut index = step(at, len, toward)?;
    while !downloaded(index) {
        index = step(index, len, toward)?;
    }
    Some(index)
}

#[cfg(test)]
mod tests {
    use super::{Toward, step, step_to};

    #[test]
    fn newer_goes_toward_the_front_of_the_shelf() {
        assert_eq!(step(2, 5, Toward::Newer), Some(1));
        assert_eq!(step(0, 5, Toward::Newer), None);
    }

    #[test]
    fn older_goes_toward_the_back_and_stops_at_the_oldest() {
        assert_eq!(step(2, 5, Toward::Older), Some(3));
        assert_eq!(step(4, 5, Toward::Older), None);
    }

    #[test]
    fn a_lone_item_goes_nowhere() {
        assert_eq!(step(0, 1, Toward::Newer), None);
        assert_eq!(step(0, 1, Toward::Older), None);
    }

    #[test]
    fn stepping_skips_not_downloaded_items_between_downloaded_ones() {
        // Newest first: downloaded, missing, missing, downloaded.
        let downloaded = [true, false, false, true];
        let is_downloaded = |index: usize| downloaded[index];
        assert_eq!(step_to(0, 4, Toward::Older, is_downloaded), Some(3));
        assert_eq!(step_to(3, 4, Toward::Newer, is_downloaded), Some(0));
    }

    #[test]
    fn stepping_stops_when_only_not_downloaded_items_remain() {
        let downloaded = [true, false, false];
        let is_downloaded = |index: usize| downloaded[index];
        assert_eq!(step_to(0, 3, Toward::Older, is_downloaded), None);
        // What shows may itself be not downloaded, opened by an
        // explicit press: stepping away still finds downloaded.
        assert_eq!(step_to(2, 3, Toward::Newer, is_downloaded), Some(0));
    }
}
