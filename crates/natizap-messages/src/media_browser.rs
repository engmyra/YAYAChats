//! Everything a chat shared, in one window: photos and videos, documents
//! and audio files, and links, each in a tab of its own, grouped by month
//! and searchable, as the phone's "Media, links and docs" screen. The
//! all-chats window adds a Status tab of its own: status photos and
//! videos live there, never among the Media tab's images and videos,
//! and the whole tab goes while the owner's remote switch disables
//! status downloading.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{Datelike as _, Local, NaiveDate, TimeZone as _};
use gpui::prelude::*;
use gpui::{
    App, Context, Entity, EventEmitter, Focusable as _, ListAlignment, ListState, Pixels, Point,
    SharedString, Task, Window, px,
};
use natizap_ui::Tr as _;
use natizap_ui::{DateTimePicker, TextInput};

use crate::items::MediaView;
use crate::library::{
    GlobalContact, GlobalPage, Library, LibraryQuery, RecordingFile, SharedLink, Shelf,
    ShelfTotals, Shelved, Starred,
};
use crate::log::DateFilter;
use crate::thumbs;
use natizap_protocol::ChatId;

use filters::KindFilter;

mod filters;
mod menu;
mod remove;
mod render;
mod select;
mod starred;

/// Photos and videos in a row of the grid.
const COLUMNS: usize = 6;
/// Items on one page of the all-chats browser: 47 media
/// (Boss's count, under his 50 maximum; rows fill across
/// month headings, fix276), or
/// fifty rows of a list. The browser holds one page at a
/// time, however long the history is, so opening it never
/// loads every chat's media at once.
const PAGE_MEDIA: usize = 47;
const PAGE_LIST: usize = 50;

/// Reads one page of the all-chats browser under a query; the
/// second argument asks for the recordings folder too, which
/// paging otherwise never rescans.
pub(crate) type GlobalLoader = Arc<dyn Fn(LibraryQuery, bool, &App) -> Task<GlobalPage>>;

/// The user chose a photo, video, document or audio file, what to do
/// with it, and the chats its viewer's strip is read from (the
/// item's own chat in the all-chats browser, `status@broadcast`
/// for a status item, the open chat's addresses in its own).
#[derive(Debug, Clone)]
pub(crate) struct MediaChosen(
    pub(crate) MediaView,
    pub(crate) MediaUse,
    pub(crate) Vec<ChatId>,
    /// The shelf the viewer's strip walks: in the all-chats
    /// browser, the page showing (47 media), so the viewer
    /// count and strip are the Global Media set it was opened
    /// from — not the item's own chat, whose shelf showed
    /// 23 of 36 with camera tiles for its not-downloaded
    /// items while the grid held ~1000 (Boss, build 9da41c5).
    /// Empty in a chat's own browser, whose strip is read
    /// from that chat as before.
    pub(crate) Vec<Shelved>,
);

/// What the user wants done with a chosen attachment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MediaUse {
    Open,
    SaveAs,
    CopyImage,
    /// Rename the downloaded file on disk (fix262).
    Rename,
}

/// The user asked to go to the message something in the window came in.
#[derive(Debug, Clone)]
pub(crate) struct MessageWanted {
    pub(crate) id: SharedString,
    /// When it was sent, in Unix seconds.
    pub(crate) sent_at: i64,
    /// Every address of its chat.
    pub(crate) chats: Vec<ChatId>,
}

/// The user chose several items together, and what to do with them:
/// download the files where downloads live, or save copies of the
/// files (and the links, as a text file) into a folder they pick.
#[derive(Debug, Clone)]
pub(crate) struct MediaBatchChosen {
    pub(crate) items: Vec<MediaView>,
    pub(crate) links: Vec<SharedString>,
    pub(crate) save_as: bool,
}

/// The user closed the window.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BrowserClosed;

/// A time the lines rose in.
#[derive(Debug, Clone, Copy)]
struct Entrance {
    /// Which time, naming its animations so each plays once.
    count: u32,
    at: Instant,
}

impl Entrance {
    /// How long lines keep entering after it starts: long enough for the
    /// last line on screen to start late and finish rising.
    const LASTS: Duration = Duration::from_millis(900);
}

/// One of the window's tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tab {
    Media,
    Docs,
    Links,
    /// Status photos and videos: only in the all-chats browser,
    /// and only while status downloading is enabled.
    Status,
    Starred,
    /// Call recordings: only in the all-chats browser.
    Recordings,
}

impl Tab {
    const ALL: [Self; 6] = [
        Self::Media,
        Self::Docs,
        Self::Links,
        Self::Status,
        Self::Starred,
        Self::Recordings,
    ];

    /// The shelf the store pages for this tab; recordings are
    /// files in a folder and page in the window instead.
    fn shelf(self) -> Option<Shelf> {
        match self {
            Self::Media => Some(Shelf::Media),
            Self::Docs => Some(Shelf::Docs),
            Self::Links => Some(Shelf::Links),
            Self::Status => Some(Shelf::Status),
            Self::Starred => Some(Shelf::Starred),
            Self::Recordings => None,
        }
    }

    fn page_size(self) -> usize {
        match self {
            Self::Media => PAGE_MEDIA,
            _ => PAGE_LIST,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Media => "Media",
            Self::Docs => "Docs",
            Self::Links => "Links",
            Self::Status => "Status",
            Self::Starred => "Starred",
            Self::Recordings => "Recordings",
        }
    }
}

/// Something in the window, by its shelf and index into it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Pick {
    Media(usize),
    Doc(usize),
    Link(usize),
    Status(usize),
    Recording(usize),
}

/// A line of the list: a month's heading, a row of the media grid, a
/// document or a link, by index into the library's shelf.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Line {
    /// A month's heading, by year and month; `None` for messages with no
    /// readable time.
    Month(Option<(i32, u32)>),
    Tiles(Vec<Cell>),
    Doc(usize),
    Link(usize),
    Status(usize),
    Starred(usize),
    Recording(usize),
}

/// One cell of the media grid: a tile, or a month's heading
/// standing in the grid flow. Headings used to break the row:
/// a month ending with four tiles left two free spaces, then
/// the next month's heading and a fresh row (Boss's grid).
/// As a cell, the heading fills the next place and the new
/// month's tiles continue the same row, so rows fill across
/// date sections with no gaps but the last row's end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cell {
    Month(Option<(i32, u32)>),
    Tile(usize),
}

/// The window showing a chat's media, docs and links.
pub(crate) struct MediaBrowser {
    title: SharedString,
    /// Every address of the chat whose things these are; empty in
    /// the all-chats browser, where each thing names its own chat.
    chats: Vec<ChatId>,
    /// Whether this is every chat's media, docs and links, rather
    /// than one chat's. Either way only downloaded media and docs
    /// show; links need no download and always show.
    global: bool,
    /// Where a right click opened a menu, and on what.
    menu: Option<(Point<Pixels>, Pick)>,
    /// Files asked about removing, waiting for the answer.
    removing: Option<remove::Removing>,
    /// Whether clicks choose items instead of opening them.
    selecting: bool,
    /// The items chosen while selecting, across tabs.
    selected: HashSet<Pick>,
    /// The last item chosen, for Shift-click ranges.
    select_anchor: Option<Pick>,
    /// What the chat shared, once read.
    library: Option<Arc<Library>>,
    tab: Tab,
    search: Entity<TextInput>,
    /// The all-chats filters: the contacts ticked in the droplist
    /// (empty keeps every chat), where the droplist hangs while it
    /// is open (under the Contacts chip), when and where a press
    /// outside last shut it (so that same press, landing on the
    /// chip, does not reopen it on the click), its search field,
    /// and the Media tab's photo/video choice.
    contact_filter: HashSet<ChatId>,
    contact_panel: Option<Point<Pixels>>,
    contact_dismissed: Option<(Instant, Point<Pixels>)>,
    contact_search: Entity<TextInput>,
    kind_filter: KindFilter,
    /// The all-chats page reader, and the page it last read:
    /// which page shows, how much the filters hold in all, every
    /// shelf's total in the chosen dates, and the chosen shelf's
    /// contacts over those dates — every such contact, not only
    /// the page's. `None` loader in a chat's own browser, which
    /// holds that chat's whole library as before.
    loader: Option<GlobalLoader>,
    page: usize,
    total: usize,
    totals: ShelfTotals,
    contacts: Vec<GlobalContact>,
    recordings_read: bool,
    loading: bool,
    /// Which read is newest, so a slow page never lands over a
    /// newer filter's page.
    generation: u64,
    /// The all-chats date filter: a quick range, or the fixed
    /// From/To days typed beside it; neither keeps all dates.
    date_quick: Option<DateFilter>,
    date_custom: Option<(Option<NaiveDate>, Option<NaiveDate>)>,
    date_from: Entity<TextInput>,
    date_to: Entity<TextInput>,
    /// The small From/To calendars panel: where it hangs
    /// while open (under its chip), when a press outside
    /// last shut it, and its two small date pickers.
    date_panel: Option<Point<Pixels>>,
    date_dismissed: Option<(Instant, Point<Pixels>)>,
    date_from_picker: Entity<DateTimePicker>,
    date_to_picker: Entity<DateTimePicker>,
    lines: Arc<[Line]>,
    list: ListState,
    /// Whether the search field took the keyboard yet: it does at the
    /// first draw, the first moment a window is at hand.
    focused: bool,
    /// The latest time the lines rose in.
    entrance: Option<Entrance>,
    /// Small copies made while the window shows, by the pick
    /// they belong to (media and status items alike).
    made: Arc<HashMap<Pick, PathBuf>>,
    _reading: Task<()>,
    /// Waiting to read the page a search settles on, so typing
    /// does not read the store on every key.
    searching: Task<()>,
    /// Making the small copies the grid lacks; dropped with the window.
    making: Task<()>,
}

impl std::fmt::Debug for MediaBrowser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaBrowser")
            .field("title", &self.title)
            .field("tab", &self.tab)
            .finish_non_exhaustive()
    }
}

impl EventEmitter<MediaChosen> for MediaBrowser {}
impl EventEmitter<MediaBatchChosen> for MediaBrowser {}
impl EventEmitter<BrowserClosed> for MediaBrowser {}
impl EventEmitter<MessageWanted> for MediaBrowser {}

impl MediaBrowser {
    /// Shows `library` once it is read, under the chat's `title`, open on
    /// `tab`.
    pub(crate) fn new(
        title: SharedString,
        chats: Vec<ChatId>,
        library: Task<Library>,
        tab: Tab,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::showing(title, chats, false, Some(library), None, tab, cx)
    }

    /// Opens the all-chats browser: every chat's downloaded media,
    /// docs and links in one window, each naming its chat, one
    /// page at a time through `loader`.
    pub(crate) fn new_global(
        title: SharedString,
        loader: GlobalLoader,
        tab: Tab,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::showing(title, Vec::new(), true, None, Some(loader), tab, cx)
    }

    /// The page's media (or status) items as the viewer's
    /// shelf, in the all-chats browser only.
    pub(crate) fn viewer_shelf(&self) -> Vec<Shelved> {
        if !self.global {
            return Vec::new();
        }
        let Some(library) = &self.library else {
            return Vec::new();
        };
        match self.tab {
            Tab::Media => library.media.clone(),
            Tab::Status => library.status.clone(),
            _ => Vec::new(),
        }
    }

    fn showing(
        title: SharedString,
        chats: Vec<ChatId>,
        global: bool,
        library: Option<Task<Library>>,
        loader: Option<GlobalLoader>,
        tab: Tab,
        cx: &mut Context<Self>,
    ) -> Self {
        // Never open on the Recordings tab while the owner's
        // remote switch disables recording, nor on the Status
        // tab while it disables status downloading (or in a
        // chat's own browser, which has no Status tab): those
        // tabs are hidden.
        let tab = if (tab == Tab::Recordings && !natizap_ui::recording_enabled())
            || (tab == Tab::Status && (!global || !natizap_ui::status_download_enabled()))
        {
            Tab::Media
        } else {
            tab
        };
        let search = cx.new(|cx| TextInput::new("Search", cx));
        cx.observe(&search, |this, _, cx| this.on_search(cx))
            .detach();
        let contact_search = cx.new(|cx| TextInput::new("Search contacts", cx));
        cx.observe(&contact_search, |_, _, cx| cx.notify()).detach();
        let date_from = cx.new(|cx| TextInput::new("From YYYY-MM-DD", cx));
        let date_to = cx.new(|cx| TextInput::new("To YYYY-MM-DD", cx));
        let today = Local::now().date_naive();
        let date_from_picker =
            cx.new(|_| DateTimePicker::small_date(today - chrono::Duration::days(30)));
        let date_to_picker = cx.new(|_| DateTimePicker::small_date(today));
        let reading = cx.spawn(async move |this, cx| {
            let Some(library) = library else {
                return;
            };
            let mut library = library.await;
            // Channels are not chats: their posts never show here,
            // in a chat's browser or the all-chats one.
            library.drop_channels();
            // While status downloading is disabled, no status
            // item shows anywhere in the browser.
            if !natizap_ui::status_download_enabled() {
                library.drop_status();
            }
            let _ = this.update(cx, |this, cx| {
                this.library = Some(Arc::new(library));
                this.arrange(cx);
                this.enter();
                this.make_small_copies(cx);
            });
        });
        let mut this = Self {
            title,
            chats,
            global,
            menu: None,
            removing: None,
            selecting: false,
            selected: HashSet::new(),
            select_anchor: None,
            library: None,
            tab,
            search,
            contact_filter: HashSet::new(),
            contact_panel: None,
            contact_dismissed: None,
            contact_search,
            kind_filter: KindFilter::All,
            loader,
            page: 0,
            total: 0,
            totals: ShelfTotals::default(),
            contacts: Vec::new(),
            recordings_read: false,
            loading: false,
            generation: 0,
            date_quick: None,
            date_custom: None,
            date_from,
            date_to,
            date_panel: None,
            date_dismissed: None,
            date_from_picker,
            date_to_picker,
            lines: Arc::from([]),
            list: ListState::new(0, ListAlignment::Top, px(800.0)),
            focused: false,
            entrance: None,
            made: Arc::default(),
            _reading: reading,
            searching: Task::ready(()),
            making: Task::ready(()),
        };
        if this.global {
            this.reload(true, cx);
        }
        this
    }

    /// The search words changed: a chat's own browser narrows
    /// what it holds; the all-chats browser reads the first
    /// page the words match, once typing settles, with the
    /// search applied in the store.
    fn on_search(&mut self, cx: &mut Context<Self>) {
        if !self.global {
            self.arrange(cx);
            return;
        }
        if self.tab == Tab::Recordings {
            self.page = 0;
            self.selected.clear();
            self.select_anchor = None;
            self.arrange(cx);
            return;
        }
        self.searching = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.page = 0;
                this.reload(false, cx);
            });
        });
    }

    /// The Unix-second span the date filter covers, both ends
    /// as the store takes them: from the first day's midnight,
    /// before the day after the last.
    fn date_bounds(&self) -> (Option<i64>, Option<i64>) {
        if let Some(quick) = self.date_quick {
            return match quick.range() {
                Some((from, until)) => (Some(from), Some(until)),
                None => (None, None),
            };
        }
        match self.date_custom {
            Some((from, to)) => (
                from.and_then(midnight),
                to.and_then(|to| midnight(to + chrono::Duration::days(1))),
            ),
            None => (None, None),
        }
    }

    /// How many pages the filters hold, at least one.
    pub(super) fn pages(&self) -> usize {
        self.total.div_ceil(self.tab.page_size()).max(1)
    }

    /// Reads the page the filters now name, in the store.
    /// `index` also recounts the tabs and the contacts list,
    /// which only the tab, kind and dates can change. The
    /// selection is spent: picks name places on the page that
    /// was showing, so batch actions only ever act on the page
    /// in front of the user.
    pub(super) fn reload(&mut self, index: bool, cx: &mut Context<Self>) {
        let Some(loader) = self.loader.clone() else {
            return;
        };
        self.selected.clear();
        self.select_anchor = None;
        if self.tab == Tab::Recordings && self.recordings_read {
            self.arrange(cx);
            return;
        }
        let (from, until) = self.date_bounds();
        let recordings = !self.recordings_read;
        let query = LibraryQuery {
            // Recordings not read yet ride on a one-item media
            // read; its page is not shown on that tab.
            shelf: self.tab.shelf().unwrap_or(Shelf::Media),
            kind: match (self.tab, self.kind_filter) {
                (Tab::Media | Tab::Status, KindFilter::Images) => {
                    Some(natizap_protocol::ContentKind::Photo)
                }
                (Tab::Media | Tab::Status, KindFilter::Videos) => {
                    Some(natizap_protocol::ContentKind::Video)
                }
                _ => None,
            },
            search: self.search.read(cx).text().trim().to_lowercase(),
            chats: self.contact_filter.iter().cloned().collect(),
            from,
            until,
            page: if self.tab == Tab::Recordings {
                0
            } else {
                self.page
            },
            page_size: if self.tab == Tab::Recordings {
                1
            } else {
                self.tab.page_size()
            },
            index,
        };
        self.generation += 1;
        let generation = self.generation;
        self.loading = true;
        let reading = loader(query, recordings, &**cx);
        self._reading = cx.spawn(async move |this, cx| {
            let mut page = reading.await;
            let _ = this.update(cx, |this, cx| {
                if generation != this.generation {
                    return;
                }
                this.loading = false;
                if page.recordings_read {
                    this.recordings_read = true;
                } else if let Some(old) = &this.library {
                    page.library.recordings = old.recordings.clone();
                }
                // Channels are not chats, and no status item
                // shows while status downloading is disabled,
                // as on the first read.
                page.library.drop_channels();
                if !natizap_ui::status_download_enabled() {
                    page.library.drop_status();
                }
                if let Some(contacts) = page.contacts {
                    this.contacts = contacts;
                }
                if let Some(totals) = page.totals {
                    this.totals = totals;
                }
                if this.tab != Tab::Recordings {
                    this.total = page.total;
                }
                let first = this.library.is_none();
                this.library = Some(Arc::new(page.library));
                Arc::make_mut(&mut this.made).clear();
                if this.tab != Tab::Recordings && this.page >= this.pages() {
                    // The filters hold fewer pages than the one
                    // asked for: show the last, not an empty
                    // page past the end.
                    this.page = this.pages() - 1;
                    this.reload(false, cx);
                    return;
                }
                this.arrange(cx);
                if first || this.global {
                    this.enter();
                }
                this.make_small_copies(cx);
            });
        });
        cx.notify();
    }

    /// Shows page `page` of the filters, if it is another one.
    pub(super) fn show_page(&mut self, page: usize, cx: &mut Context<Self>) {
        if page != self.page && page < self.pages() && !self.loading {
            self.page = page;
            self.reload(false, cx);
        }
    }

    /// What a tab's label counts: a chat's own shelf, or every
    /// shelf's total in the chosen dates in the all-chats
    /// browser. Nothing until the first page lands.
    pub(super) fn tab_count(&self, tab: Tab) -> Option<usize> {
        if !self.global {
            return self.library.as_ref().map(|library| library.count(tab));
        }
        match tab {
            Tab::Recordings => self.library.as_ref().map(|library| library.count(tab)),
            _ if self.library.is_none() => None,
            Tab::Media => Some(self.totals.media),
            Tab::Docs => Some(self.totals.docs),
            Tab::Links => Some(self.totals.links),
            Tab::Status => Some(self.totals.status),
            Tab::Starred => Some(self.totals.starred),
        }
    }

    /// Makes the small copies the grid lacks, newest first, showing each
    /// batch as it is done.
    fn make_small_copies(&mut self, cx: &mut Context<Self>) {
        let Some(library) = self.library.clone() else {
            return;
        };
        // Media and status thumbnails alike, each batch's
        // copies handed back under the pick they belong to.
        let mut picks: Vec<Pick> = Vec::new();
        let mut wanted: Vec<thumbs::Wanted> = Vec::new();
        for (pick, item) in library
            .media
            .iter()
            .enumerate()
            .map(|(index, item)| (Pick::Media(index), item))
            .chain(
                library
                    .status
                    .iter()
                    .enumerate()
                    .map(|(index, item)| (Pick::Status(index), item)),
            )
        {
            if let Some(original) = &item.original {
                wanted.push((picks.len(), original.clone(), item.small_path.clone()));
                picks.push(pick);
            }
        }
        let picks = Arc::new(picks);
        // Picks name places on this page: a batch landing
        // after the page changed would put its small copies
        // under another page's places, so it is dropped and
        // the making stops.
        let generation = self.generation;
        self.making = cx.spawn(async move |this, cx| {
            thumbs::make_in_batches(wanted, cx, |made, cx| {
                let made: Vec<(Pick, PathBuf)> = made
                    .into_iter()
                    .filter_map(|(index, path)| picks.get(index).map(|pick| (*pick, path)))
                    .collect();
                let mut current = false;
                let updated = this.update(cx, |this, cx| {
                    if this.generation == generation {
                        Arc::make_mut(&mut this.made).extend(made);
                        cx.notify();
                        current = true;
                    }
                });
                updated.is_ok() && current
            })
            .await;
        });
    }

    /// Has the lines on screen rise in, one after another, as the window
    /// opens or a tab is chosen; typing a search only narrows them.
    fn enter(&mut self) {
        self.entrance = Some(Entrance {
            count: self.entrance.map_or(0, |entrance| entrance.count + 1),
            at: Instant::now(),
        });
    }

    fn choose_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab != tab {
            self.tab = tab;
            if self.global {
                self.page = 0;
                // The old shelf's lines go at once: keeping them
                // while the new shelf reads, and replaying the
                // entrance over them, refreshed the tab just left
                // a second time before the chosen one landed
                // (fix325). The entrance plays when the new page
                // arrives, in reload.
                self.lines = Arc::from([]);
                self.list.reset(0);
                self.reload(true, cx);
            } else {
                self.arrange(cx);
                self.enter();
            }
            window.focus(&self.search.focus_handle(cx), cx);
        }
    }

    /// Lays out the chosen tab's items that match the search, by month.
    /// In the all-chats browser the shelf already is the page the
    /// store read under the search, contacts, kind and dates, so
    /// it is laid out as it stands; recordings, read from their
    /// folder, are searched and paged here.
    fn arrange(&mut self, cx: &mut Context<Self>) {
        let Some(library) = self.library.clone() else {
            return;
        };
        if self.global {
            let lines = match self.tab {
                Tab::Media => lay_out_tiles(&library.media, |item| item.downloaded),
                Tab::Docs => lay_out(
                    &library.docs,
                    |item| item.downloaded,
                    |items| items.iter().map(|&index| Line::Doc(index)).collect(),
                ),
                Tab::Links => lay_out(
                    &library.links,
                    |_| true,
                    |items| items.iter().map(|&index| Line::Link(index)).collect(),
                ),
                Tab::Status => lay_out(
                    &library.status,
                    |_| natizap_ui::status_download_enabled(),
                    |items| items.iter().map(|&index| Line::Status(index)).collect(),
                ),
                Tab::Starred => lay_out(
                    &library.starred,
                    |_| true,
                    |items| items.iter().map(|&index| Line::Starred(index)).collect(),
                ),
                Tab::Recordings => {
                    let query = self.search.read(cx).text().trim().to_lowercase();
                    let matching: Vec<usize> = library
                        .recordings
                        .iter()
                        .enumerate()
                        .filter(|(_, recording)| {
                            !recording.removed
                                && (query.is_empty()
                                    || recording.words.to_lowercase().contains(&query))
                        })
                        .map(|(index, _)| index)
                        .collect();
                    self.total = matching.len();
                    if self.page >= self.pages() {
                        self.page = self.pages() - 1;
                    }
                    let start = self.page * self.tab.page_size();
                    let page: Vec<usize> = matching
                        .into_iter()
                        .skip(start)
                        .take(self.tab.page_size())
                        .collect();
                    lay_out_picked(&library.recordings, &page, |items| {
                        items.iter().map(|&index| Line::Recording(index)).collect()
                    })
                }
            };
            self.lines = lines.into();
            self.list.reset(self.lines.len());
            cx.notify();
            return;
        }
        let query = self.search.read(cx).text().trim().to_lowercase();
        let matches = |words: &str| query.is_empty() || words.to_lowercase().contains(&query);
        let lines = match self.tab {
            Tab::Media => lay_out_tiles(&library.media, |item| {
                item.downloaded
                    && matches(&item.words)
                    && self.contact_kept(&item.chat)
                    && self.kind_filter.keeps(item.media.fetch.kind)
            }),
            Tab::Docs => lay_out(
                &library.docs,
                |item| item.downloaded && matches(&item.words) && self.contact_kept(&item.chat),
                |items| items.iter().map(|&index| Line::Doc(index)).collect(),
            ),
            Tab::Links => lay_out(
                &library.links,
                |link| {
                    self.contact_kept(&link.chat)
                        && matches(&format!(
                            "{} {} {}",
                            link.shown, link.message, link.chat_title
                        ))
                },
                |items| items.iter().map(|&index| Line::Link(index)).collect(),
            ),
            Tab::Status => lay_out(
                &library.status,
                |item| {
                    natizap_ui::status_download_enabled()
                        && matches(&item.words)
                        && self.contact_kept(&item.chat)
                        && self.kind_filter.keeps(item.media.fetch.kind)
                },
                |items| items.iter().map(|&index| Line::Status(index)).collect(),
            ),
            Tab::Recordings => lay_out(
                &library.recordings,
                |recording| !recording.removed && matches(&recording.words),
                |items| items.iter().map(|&index| Line::Recording(index)).collect(),
            ),
            Tab::Starred => lay_out(
                &library.starred,
                |starred| {
                    self.contact_kept(&starred.chat)
                        && matches(&format!(
                            "{} {}",
                            starred.summary.read(|text| cx.tr(text)),
                            starred.chat_title
                        ))
                },
                |items| items.iter().map(|&index| Line::Starred(index)).collect(),
            ),
        };
        self.lines = lines.into();
        self.list.reset(self.lines.len());
        cx.notify();
    }
}

impl Library {
    /// How many things `tab` shows: downloaded media and docs only.
    fn count(&self, tab: Tab) -> usize {
        match tab {
            Tab::Media => self.media.iter().filter(|item| item.downloaded).count(),
            Tab::Docs => self.docs.iter().filter(|item| item.downloaded).count(),
            Tab::Links => self.links.len(),
            Tab::Status => self.status.len(),
            Tab::Starred => self.starred.len(),
            Tab::Recordings => self.recordings.iter().filter(|r| !r.removed).count(),
        }
    }
}

/// Something that was sent at a time, to group by month.
trait Dated {
    fn sent_at(&self) -> i64;
}

impl Dated for Shelved {
    fn sent_at(&self) -> i64 {
        self.sent_at
    }
}

impl Dated for SharedLink {
    fn sent_at(&self) -> i64 {
        self.sent_at
    }
}

impl Dated for RecordingFile {
    fn sent_at(&self) -> i64 {
        self.sent_at
    }
}

impl Dated for Starred {
    fn sent_at(&self) -> i64 {
        self.sent_at
    }
}

/// The lines for `items` that pass `keep`: each month's heading, then
/// that month's items as `lines_of` lays them out.
fn lay_out<T: Dated>(
    items: &[T],
    keep: impl Fn(&T) -> bool,
    lines_of: impl Fn(&[usize]) -> Vec<Line>,
) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut month: Option<Option<(i32, u32)>> = None;
    let mut batch: Vec<usize> = Vec::new();
    for (index, item) in items.iter().enumerate().filter(|(_, item)| keep(item)) {
        let this_month = month_of(item.sent_at());
        if month != Some(this_month) {
            lines.extend(lines_of(&batch));
            batch.clear();
            lines.push(Line::Month(this_month));
            month = Some(this_month);
        }
        batch.push(index);
    }
    lines.extend(lines_of(&batch));
    lines
}

/// The media grid's lines: every kept item a tile cell, each
/// month's heading a cell where its month starts, chunked
/// into rows of [`COLUMNS`] across month boundaries — a row
/// a month ends part-way is filled by the heading and the
/// next month's first tiles, never left with free spaces.
fn lay_out_tiles<T: Dated>(items: &[T], keep: impl Fn(&T) -> bool) -> Vec<Line> {
    let mut cells: Vec<Cell> = Vec::new();
    let mut month: Option<Option<(i32, u32)>> = None;
    for (index, item) in items.iter().enumerate().filter(|(_, item)| keep(item)) {
        let this_month = month_of(item.sent_at());
        if month != Some(this_month) {
            cells.push(Cell::Month(this_month));
            month = Some(this_month);
        }
        cells.push(Cell::Tile(index));
    }
    cells
        .chunks(COLUMNS)
        .map(|row| Line::Tiles(row.to_vec()))
        .collect()
}

/// The lines for the picked `indices` of `items`, in that
/// order, each month headed once: one page of the recordings.
fn lay_out_picked<T: Dated>(
    items: &[T],
    indices: &[usize],
    lines_of: impl Fn(&[usize]) -> Vec<Line>,
) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut month: Option<Option<(i32, u32)>> = None;
    let mut batch: Vec<usize> = Vec::new();
    for &index in indices {
        let Some(item) = items.get(index) else {
            continue;
        };
        let this_month = month_of(item.sent_at());
        if month != Some(this_month) {
            lines.extend(lines_of(&batch));
            batch.clear();
            lines.push(Line::Month(this_month));
            month = Some(this_month);
        }
        batch.push(index);
    }
    lines.extend(lines_of(&batch));
    lines
}

/// Local midnight at the start of `date`, as a Unix timestamp.
fn midnight(date: NaiveDate) -> Option<i64> {
    Local
        .from_local_datetime(&date.and_hms_opt(0, 0, 0)?)
        .earliest()
        .map(|at| at.timestamp())
}

/// The year and month `sent_at` falls in, if its time reads.
fn month_of(sent_at: i64) -> Option<(i32, u32)> {
    Local
        .timestamp_opt(sent_at, 0)
        .single()
        .map(|time| (time.year(), time.month()))
}

#[cfg(test)]
mod tests {
    use chrono::{Local, TimeZone as _};

    use super::{Cell, Dated, Line, Tab, lay_out, lay_out_picked, lay_out_tiles};

    struct Sent(i64);

    impl Dated for Sent {
        fn sent_at(&self) -> i64 {
            self.0
        }
    }

    fn at(year: i32, month: u32, day: u32) -> Sent {
        Sent(
            Local
                .with_ymd_and_hms(year, month, day, 12, 0, 0)
                .single()
                .map_or(0, |time| time.timestamp()),
        )
    }

    fn one_per_line(items: &[usize]) -> Vec<Line> {
        items.iter().map(|&index| Line::Doc(index)).collect()
    }

    #[test]
    fn heads_each_month_once() {
        let items = [at(2026, 11, 20), at(2026, 11, 3), at(2026, 10, 30)];
        assert_eq!(
            lay_out(&items, |_| true, one_per_line),
            vec![
                Line::Month(Some((2026, 11))),
                Line::Doc(0),
                Line::Doc(1),
                Line::Month(Some((2026, 10))),
                Line::Doc(2),
            ]
        );
    }

    #[test]
    fn leaves_out_months_without_matches() {
        let items = [at(2026, 11, 20), at(2026, 10, 30)];
        assert_eq!(
            lay_out(&items, |item| item.0 == items[1].0, one_per_line),
            vec![Line::Month(Some((2026, 10))), Line::Doc(1)]
        );
    }

    #[test]
    fn a_page_of_recordings_keeps_its_places_and_months() {
        let items = [at(2026, 11, 20), at(2026, 11, 3), at(2026, 10, 30)];
        assert_eq!(
            lay_out_picked(&items, &[1, 2], one_per_line),
            vec![
                Line::Month(Some((2026, 11))),
                Line::Doc(1),
                Line::Month(Some((2026, 10))),
                Line::Doc(2),
            ]
        );
        assert_eq!(Tab::Media.page_size(), 47);
        assert_eq!(Tab::Docs.page_size(), 50);
        assert_eq!(Tab::Recordings.shelf(), None);
    }

    #[test]
    fn fills_grid_rows_across_months() {
        // Four November tiles, then December: the heading and
        // December's first tile fill November's row — no two
        // free spaces (Boss's grid) — and rows stay six wide.
        let mut items: Vec<Sent> = (1..=4).map(|day| at(2026, 11, day)).collect();
        items.extend((1..=3).map(|day| at(2026, 12, day)));
        assert_eq!(
            lay_out_tiles(&items, |_| true),
            vec![
                Line::Tiles(vec![
                    Cell::Month(Some((2026, 11))),
                    Cell::Tile(0),
                    Cell::Tile(1),
                    Cell::Tile(2),
                    Cell::Tile(3),
                    Cell::Month(Some((2026, 12))),
                ]),
                Line::Tiles(vec![Cell::Tile(4), Cell::Tile(5), Cell::Tile(6)]),
            ]
        );
        // A month with no kept items leaves no heading cell.
        assert_eq!(
            lay_out_tiles(&items, |item| item.0 == items[6].0),
            vec![Line::Tiles(vec![
                Cell::Month(Some((2026, 12))),
                Cell::Tile(6),
            ])]
        );
    }
}

/// Shows `file` selected in its folder. GPUI's reveal silently does
/// nothing for some Windows paths (long names, a folder renamed under
/// it), so on Windows Explorer is asked directly, and the parent
/// folder opened when even that fails; elsewhere GPUI's reveal, with
/// the parent as fallback when the file itself is gone.
pub(crate) fn reveal(file: &std::path::Path, cx: &mut App) {
    // Paths recorded by the media index join with `/` on every OS,
    // and a stored path may keep them: Explorer's `/select,` does
    // not parse a mixed-separator path and opens Desktop instead
    // of the file's folder. Rebuild from components so every
    // separator is the OS one before anything is asked.
    let normalized = normalized_path(file);
    let file = normalized.as_path();
    if !file.exists() {
        if let Some(parent) = file.parent() {
            cx.open_with_system(parent);
        }
        return;
    }
    #[cfg(target_os = "windows")]
    {
        // Explorer wants `/select,"C:\path with spaces\file"` as
        // one raw argument. Handing it through the normal argument
        // quoting wraps the whole `/select,...` in quotes, Explorer
        // cannot parse that, and it opens Documents instead of the
        // file's folder.
        use std::os::windows::process::CommandExt as _;
        let absolute = if file.is_absolute() {
            file.to_path_buf()
        } else {
            std::env::current_dir()
                .map(|dir| dir.join(file))
                .unwrap_or_else(|_| file.to_path_buf())
        };
        let selected = format!("/select,\"{}\"", absolute.display());
        if std::process::Command::new("explorer.exe")
            .raw_arg(selected)
            .spawn()
            .is_ok()
        {
            return;
        }
    }
    cx.reveal_path(file);
}

/// `file` rebuilt component by component: separators become the
/// OS ones (a `/` recorded by the media index or a stored path
/// becomes `\` on Windows), and a `\\?\` verbatim prefix, which
/// Explorer's `/select,` also refuses, is dropped.
fn normalized_path(file: &std::path::Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for part in file.components() {
        match part {
            Component::Prefix(prefix) => {
                let text = prefix.as_os_str().to_string_lossy();
                let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
                out.push(text);
            }
            Component::RootDir => out.push(std::path::MAIN_SEPARATOR.to_string()),
            Component::CurDir => {}
            Component::ParentDir => out.push(".."),
            Component::Normal(name) => out.push(name),
        }
    }
    if out.as_os_str().is_empty() {
        file.to_path_buf()
    } else {
        out
    }
}

#[cfg(test)]
mod reveal_tests {
    use super::normalized_path;
    use std::path::{Path, PathBuf};

    #[test]
    fn separators_become_the_os_ones() {
        let mixed = Path::new("media").join("chat/2026-12-20/Download/photo 1.jpg");
        let normalized = normalized_path(&mixed);
        let expected: PathBuf = ["media", "chat", "2026-12-20", "Download", "photo 1.jpg"]
            .iter()
            .collect();
        assert_eq!(normalized, expected);
        #[cfg(target_os = "windows")]
        assert!(!normalized.to_string_lossy().contains('/'));
    }
}
