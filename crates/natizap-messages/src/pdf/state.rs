//! The reader's tabs and their state: which documents are open, where
//! each is read to, and what of it is drawn and read so far.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use gpui::{Bounds, Entity, FocusHandle, Pixels, Point, ScrollHandle};
use natizap_ui::TextInput;

use super::{FIT_WIDTH, MAX_HEIGHT, PdfError, SearchHit, Written};
use crate::items::MediaView;
use crate::office::{DocumentKind, TextDocument};

/// Why a tab's document cannot be shown: a PDF's reason, which the
/// reader translates, or a text document's, already in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReaderError {
    Pdf(PdfError),
    Text(String),
}

/// The reader open over a conversation: its tabs, and the one showing.
/// Opening another document adds a tab; closing the reader closes
/// them all.
#[derive(Debug)]
pub(crate) struct Reader {
    pub(crate) tabs: Vec<PdfView>,
    pub(crate) active: usize,
}

impl Reader {
    pub(crate) fn new(tab: PdfView) -> Self {
        Self {
            tabs: vec![tab],
            active: 0,
        }
    }

    /// The tab showing.
    pub(crate) fn tab(&self) -> Option<&PdfView> {
        self.tabs.get(self.active)
    }

    /// The tab showing, to change.
    pub(crate) fn tab_mut(&mut self) -> Option<&mut PdfView> {
        self.tabs.get_mut(self.active)
    }

    /// The tab with identity `id`, wherever it stands now, to change:
    /// work asked for a tab answers to that tab even after the reader
    /// switched to another.
    pub(crate) fn tab_by_id(&mut self, id: u64) -> Option<&mut PdfView> {
        self.tabs.iter_mut().find(|tab| tab.id == id)
    }
}

/// Names each tab once, so background work for a closed or switched-away
/// tab is never taken for the tab now showing.
static NEXT_TAB: AtomicU64 = AtomicU64::new(1);

/// The gap between stacked pages, in points.
pub(crate) const PAGE_GAP: f32 = 16.0;

/// How tall each page stands at `width`, and where each starts in the
/// stack, gap included: the layout continuous scrolling stands on,
/// known before a page is drawn. A page whose size is not known yet
/// stands at a common page's ratio until it is.
pub(crate) fn stack(sizes: &[(f32, f32)], pages: usize, width: f32) -> (Vec<f32>, Vec<f32>) {
    let mut tops = Vec::with_capacity(pages);
    let mut heights = Vec::with_capacity(pages);
    let mut top = 0.0;
    for index in 0..pages {
        let height = match sizes.get(index) {
            Some((page_width, page_height)) if *page_width > 0.0 && *page_height > 0.0 => {
                (width * page_height / page_width).min(MAX_HEIGHT)
            }
            _ => width * 1.3,
        };
        tops.push(top);
        heights.push(height);
        top += height + PAGE_GAP;
    }
    (tops, heights)
}

/// The page a scroll position is on: the last page starting at or
/// before `probe`, how far down the stack the reader is looking.
pub(crate) fn page_at(tops: &[f32], probe: f32) -> usize {
    tops.iter().rposition(|top| *top <= probe).unwrap_or(0)
}

/// One tab of the reader: a document, where it is read to, and what of
/// it is drawn and read so far.
#[derive(Debug)]
pub(crate) struct PdfView {
    /// Which tab this is, once and for all.
    pub(crate) id: u64,
    /// What kind of document it is.
    pub(crate) kind: DocumentKind,
    /// What the document is called, for the header and its tab.
    pub(crate) name: String,
    /// Where it is on disk, for opening it outside.
    pub(crate) path: PathBuf,
    /// Where its drawn pages are kept.
    pub(crate) dir: PathBuf,
    /// The attachment it came in, when known, for the header's Reply,
    /// Forward and Go to message.
    pub(crate) media: Option<MediaView>,
    /// How many pages it has; a text document has none.
    pub(crate) pages: usize,
    /// Every page's size in points, once the document is read.
    pub(crate) page_sizes: Vec<(f32, f32)>,
    /// The page showing, from zero; follows the scroll.
    pub(crate) page: usize,
    /// How wide a page is drawn, in points; a text document's zoom
    /// scales its text from the same width.
    pub(crate) width: f32,
    /// The pages drawn, each with the width it was drawn at and the
    /// file it was drawn into: the pages near the one showing, never
    /// the whole document.
    pub(crate) drawn: HashMap<usize, (f32, PathBuf)>,
    /// The pages being drawn now.
    pub(crate) drawing: HashSet<usize>,
    /// The pages that could not be drawn, at the width they failed.
    pub(crate) page_errors: HashMap<usize, (f32, PdfError)>,
    /// The document is still being read open.
    pub(crate) loading: bool,
    /// Why the document cannot be shown.
    pub(crate) error: Option<ReaderError>,
    /// Counts the drawings asked for, so a late one at an old zoom is
    /// dropped.
    pub(crate) generation: u64,
    /// The field a page number is typed into, once asked for.
    pub(crate) jump: Option<Entity<TextInput>>,
    /// The page's or the document's text is being read for copying.
    pub(crate) copying: bool,
    /// What copying last did, in the reader's words, once it did.
    pub(crate) copy_notice: Option<&'static str>,
    /// The keyboard while the reader shows, so Left and Right turn
    /// pages instead of moving the composer caret behind it.
    pub(crate) focus: FocusHandle,
    /// The written characters of the pages near the one showing, with
    /// their places, for selecting text and lighting search hits.
    pub(crate) words: HashMap<usize, Vec<Written>>,
    /// The pages whose written characters are being read now.
    pub(crate) words_loading: HashSet<usize>,
    /// The selected characters: their page, and anchor and moving end
    /// as places in that page's words, while text is selected.
    pub(crate) selection: Option<(usize, usize, usize)>,
    /// A press on a page being followed: a click turns the page, a
    /// drag past a few points selects text instead.
    pub(crate) drag: Option<PdfDrag>,
    /// Where each showing page stands in the window, last painted, so
    /// a press can be placed on it. Shared with the measuring canvas:
    /// it paints while this view is already borrowed for rendering, so
    /// writing through the entity there silently failed and no press
    /// could ever be placed on a page (fix537).
    pub(crate) bounds: Rc<RefCell<HashMap<usize, Bounds<Pixels>>>>,
    /// The body scroll, so zooming can keep the point under the cursor
    /// where it is, and the page can follow the scroll.
    pub(crate) scroll: ScrollHandle,
    /// How far down the stack the body was scrolled at the last
    /// showing, so a scroll the reader made moves the page number and
    /// a jump the reader asked for is not read back as one.
    pub(crate) scrolled_to: f32,
    /// The search field, while search shows.
    pub(crate) search: Option<Entity<TextInput>>,
    /// The words last searched for.
    pub(crate) search_query: String,
    /// Where they were found, in reading order.
    pub(crate) search_hits: Vec<SearchHit>,
    /// The hit the search stands on.
    pub(crate) search_at: Option<usize>,
    /// A search is being read through the document.
    pub(crate) searching: bool,
    /// The current search has answered, so no hits means none there.
    pub(crate) searched: bool,
    /// Counts the searches asked for, so a late one is dropped.
    pub(crate) search_generation: u64,
    /// A text document read whole, once it is.
    pub(crate) text: Option<TextDocument>,
    /// How much of a text document shows, by block weight; "Show
    /// more" raises it instead of drawing a long document whole.
    pub(crate) text_shown: usize,
}

/// A press on a drawn page, followed until it lifts.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PdfDrag {
    /// The page pressed.
    pub(crate) page: usize,
    /// Where the press began, in the window.
    pub(crate) start: Point<Pixels>,
    /// The character the press began on, as a place in the words.
    pub(crate) anchor: usize,
    /// The press has moved far enough to be a selection, not a click.
    pub(crate) moved: bool,
}

impl PdfView {
    /// A tab for the document at `path`, at its first page and fit
    /// width, with nothing read yet; `dir` is where its pages are kept.
    pub(crate) fn new(
        kind: DocumentKind,
        name: String,
        path: PathBuf,
        dir: PathBuf,
        media: Option<MediaView>,
        focus: FocusHandle,
    ) -> Self {
        Self {
            id: NEXT_TAB.fetch_add(1, Ordering::Relaxed),
            kind,
            name,
            path,
            dir,
            media,
            pages: 0,
            page_sizes: Vec::new(),
            page: 0,
            width: FIT_WIDTH,
            drawn: HashMap::new(),
            drawing: HashSet::new(),
            page_errors: HashMap::new(),
            loading: true,
            error: None,
            generation: 0,
            jump: None,
            copying: false,
            copy_notice: None,
            focus,
            words: HashMap::new(),
            words_loading: HashSet::new(),
            selection: None,
            drag: None,
            bounds: Rc::new(RefCell::new(HashMap::new())),
            scroll: ScrollHandle::new(),
            scrolled_to: 0.0,
            search: None,
            search_query: String::new(),
            search_hits: Vec::new(),
            search_at: None,
            searching: false,
            searched: false,
            search_generation: 0,
            text: None,
            text_shown: 400,
        }
    }

    /// Whether page `index` is already drawn at the width it would be
    /// drawn at.
    pub(crate) fn is_drawn(&self, index: usize, width: f32) -> bool {
        self.drawn
            .get(&index)
            .is_some_and(|(at, file)| (at - width).abs() < 0.5 && file.exists())
    }

    /// Where page `index` starts in the stack, at the width showing.
    pub(crate) fn page_top(&self, index: usize) -> f32 {
        let (tops, _) = stack(&self.page_sizes, self.pages, self.width);
        tops.get(index).copied().unwrap_or(0.0)
    }
}
