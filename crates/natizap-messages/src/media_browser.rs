//! Everything a chat shared, in one window: photos and videos, documents
//! and audio files, and links, each in a tab of its own, grouped by month
//! and searchable, as the phone's "Media, links and docs" screen.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{Datelike as _, Local, TimeZone as _};
use gpui::prelude::*;
use gpui::{
    Context, Entity, EventEmitter, Focusable as _, ListAlignment, ListState, Pixels, Point,
    SharedString, Task, Window, px,
};
use natizap_ui::TextInput;
use natizap_ui::Tr as _;

use crate::items::MediaView;
use crate::library::{Library, SharedLink, Shelved, Starred};
use crate::thumbs;
use natizap_protocol::ChatId;

use global::{CAP, Global, shelve};
pub use global::{
    GlobalChannelAction, GlobalMedia, GlobalMediaAccount, GlobalMediaChannel, GlobalMediaChat,
    GlobalMediaKind, GlobalMediaWanted,
};

mod global;
mod menu;
mod render;
mod starred;

/// Photos and videos in a row of the grid.
const COLUMNS: usize = 6;
/// The user chose a photo, video, document or audio file, and what to do
/// with it.
#[derive(Debug, Clone)]
pub(crate) struct MediaChosen(pub(crate) MediaView, pub(crate) MediaUse);

/// What the user wants done with a chosen attachment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MediaUse {
    Open,
    SaveAs,
    CopyImage,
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

/// The user closed the window.
#[derive(Debug, Clone, Copy)]
pub struct BrowserClosed;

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
    Starred,
}

impl Tab {
    const ALL: [Self; 4] = [Self::Media, Self::Docs, Self::Links, Self::Starred];

    fn label(self) -> &'static str {
        match self {
            Self::Media => "Media",
            Self::Docs => "Docs",
            Self::Links => "Links",
            Self::Starred => "Starred",
        }
    }
}

/// Something in the window, by its shelf and index into it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pick {
    Media(usize),
    Doc(usize),
    Link(usize),
}

/// A line of the list: a month's heading, a row of the media grid, a
/// document or a link, by index into the library's shelf.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Line {
    /// A month's heading, by year and month; `None` for messages with no
    /// readable time.
    Month(Option<(i32, u32)>),
    Tiles(Vec<usize>),
    Doc(usize),
    Link(usize),
    Starred(usize),
}

/// The window showing a chat's media, docs and links.
pub struct MediaBrowser {
    title: SharedString,
    /// Every address of the chat whose things these are.
    chats: Vec<ChatId>,
    /// Where a right click opened a menu, and on what.
    menu: Option<(Point<Pixels>, Pick)>,
    /// What the chat shared, once read.
    library: Option<Arc<Library>>,
    tab: Tab,
    search: Entity<TextInput>,
    /// The chat picker's own search, in the all-chats browser.
    picker_search: Entity<TextInput>,
    lines: Arc<[Line]>,
    list: ListState,
    /// Whether the search field took the keyboard yet: it does at the
    /// first draw, the first moment a window is at hand.
    focused: bool,
    /// The latest time the lines rose in.
    entrance: Option<Entrance>,
    /// Small copies made while the window shows, by index into the media.
    made: Arc<HashMap<usize, PathBuf>>,
    /// The all-chats browser's state, when this is that window rather
    /// than a chat's own.
    global: Option<Global>,
    /// Which search the lines answer, so a debounced search that a
    /// newer keystroke replaced does nothing.
    search_generation: u64,
    _reading: Task<()>,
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
impl EventEmitter<BrowserClosed> for MediaBrowser {}
impl EventEmitter<MessageWanted> for MediaBrowser {}
impl EventEmitter<GlobalMediaWanted> for MediaBrowser {}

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
        let search = cx.new(|cx| TextInput::new("Search", cx));
        let reading = cx.spawn(async move |this, cx| {
            let library = library.await;
            let _ = this.update(cx, |this, cx| {
                this.library = Some(Arc::new(library));
                this.arrange(cx);
                this.enter();
                this.make_small_copies(cx);
            });
        });
        let mut browser = Self {
            title,
            chats,
            menu: None,
            library: None,
            tab,
            search,
            picker_search: cx.new(|cx| TextInput::new("Search chats", cx)),
            lines: Arc::from([]),
            list: ListState::new(0, ListAlignment::Top, px(800.0)),
            focused: false,
            entrance: None,
            made: Arc::default(),
            global: None,
            search_generation: 0,
            _reading: reading,
            making: Task::ready(()),
        };
        browser.watch_search(cx);
        browser
    }

    /// Opens the all-chats browser over `accounts`: every chat's
    /// media, docs, links and starred messages together, the locked
    /// chats left out, the channels' kept posts behind their switch.
    /// Chat names blur while `blur_names` holds, as the privacy blur
    /// asks.
    pub fn new_global(
        accounts: Vec<GlobalMediaAccount>,
        blur_names: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| TextInput::new("Search", cx));
        let channel_acts = accounts
            .iter()
            .enumerate()
            .flat_map(|(index, account)| {
                account.channels.iter().map(move |post| {
                    (
                        (index, post.channel.clone(), post.server_id),
                        post.act.clone(),
                    )
                })
            })
            .collect();
        let reading_accounts = accounts.clone();
        let tasks: Vec<_> = accounts
            .iter()
            .map(|account| {
                account
                    .log
                    .read(cx)
                    .all_library(account.excluded.clone(), CAP, cx)
            })
            .collect();
        let reading = cx.spawn(async move |this, cx| {
            let mut libraries = Vec::new();
            for task in tasks {
                libraries.push(task.await);
            }
            let library = shelve(&reading_accounts, libraries);
            let _ = this.update(cx, |this, cx| {
                this.library = Some(Arc::new(library));
                this.arrange(cx);
                this.enter();
                this.make_small_copies(cx);
            });
        });
        let mut browser = Self {
            title: "All chats".into(),
            chats: Vec::new(),
            menu: None,
            library: None,
            tab: Tab::Media,
            search,
            picker_search: cx.new(|cx| TextInput::new("Search chats", cx)),
            lines: Arc::from([]),
            list: ListState::new(0, ListAlignment::Top, px(800.0)),
            focused: false,
            entrance: None,
            made: Arc::default(),
            global: Some(Global {
                accounts,
                account: None,
                chats: Vec::new(),
                pending_chats: Vec::new(),
                channels: false,
                blur_names,
                filter: None,
                channel_acts,
            }),
            search_generation: 0,
            _reading: reading,
            making: Task::ready(()),
        };
        browser.watch_search(cx);
        browser
    }

    /// Narrows the lines as the search is typed in, a beat after the
    /// last keystroke, so a long library is not laid out per letter.
    fn watch_search(&mut self, cx: &mut Context<Self>) {
        let picker_search = self.picker_search.clone();
        cx.observe(&picker_search, |_, _, cx| cx.notify()).detach();
        let search = self.search.clone();
        cx.observe(&search, |this, _, cx| {
            this.search_generation += 1;
            let generation = this.search_generation;
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(180))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if this.search_generation == generation {
                        this.arrange(cx);
                    }
                });
            })
            .detach();
        })
        .detach();
    }

    /// Makes the small copies the grid lacks, newest first, showing each
    /// batch as it is done.
    fn make_small_copies(&mut self, cx: &mut Context<Self>) {
        let Some(library) = self.library.clone() else {
            return;
        };
        let wanted = library.small_copies_wanted();
        self.making = cx.spawn(async move |this, cx| {
            thumbs::make_in_batches(wanted, cx, |made, cx| {
                this.update(cx, |this, cx| {
                    Arc::make_mut(&mut this.made).extend(made);
                    cx.notify();
                })
                .is_ok()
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
            self.arrange(cx);
            self.enter();
            window.focus(&self.search.focus_handle(cx), cx);
        }
    }

    /// Lays out the chosen tab's items that match the search, by month.
    fn arrange(&mut self, cx: &mut Context<Self>) {
        let Some(library) = self.library.clone() else {
            return;
        };
        let query = self.search.read(cx).text().trim().to_lowercase();
        let global = &self.global;
        let matches = |origin: &crate::library::Origin, words: &str| {
            let Some(global) = global else {
                return query.is_empty() || words.to_lowercase().contains(&query);
            };
            if !global.passes(origin) {
                return false;
            }
            if query.is_empty() {
                return true;
            }
            let haystack = format!("{} {}", global.words(origin), words).to_lowercase();
            query.split_whitespace().all(|word| haystack.contains(word))
        };
        let lines = match self.tab {
            Tab::Media => lay_out(
                &library.media,
                |item| matches(&item.origin, &item.words),
                |items| {
                    items
                        .chunks(COLUMNS)
                        .map(|row| Line::Tiles(row.to_vec()))
                        .collect()
                },
            ),
            Tab::Docs => lay_out(
                &library.docs,
                |item| matches(&item.origin, &item.words),
                |items| items.iter().map(|&index| Line::Doc(index)).collect(),
            ),
            Tab::Links => lay_out(
                &library.links,
                |link| matches(&link.origin, &format!("{} {}", link.shown, link.message)),
                |items| items.iter().map(|&index| Line::Link(index)).collect(),
            ),
            Tab::Starred => lay_out(
                &library.starred,
                |starred| matches(&starred.origin, &starred.summary.read(|text| cx.tr(text))),
                |items| items.iter().map(|&index| Line::Starred(index)).collect(),
            ),
        };
        self.lines = lines.into();
        self.list.reset(self.lines.len());
        cx.notify();
    }
}

impl MediaBrowser {
    /// How many things `tab` holds under the filters (the search
    /// aside, as the phone's counts stay while searching).
    fn count(&self, tab: Tab) -> usize {
        let Some(library) = &self.library else {
            return 0;
        };
        let Some(global) = &self.global else {
            return match tab {
                Tab::Media => library.media.len(),
                Tab::Docs => library.docs.len(),
                Tab::Links => library.links.len(),
                Tab::Starred => library.starred.len(),
            };
        };
        match tab {
            Tab::Media => library
                .media
                .iter()
                .filter(|item| global.passes(&item.origin))
                .count(),
            Tab::Docs => library
                .docs
                .iter()
                .filter(|item| global.passes(&item.origin))
                .count(),
            Tab::Links => library
                .links
                .iter()
                .filter(|link| global.passes(&link.origin))
                .count(),
            Tab::Starred => library
                .starred
                .iter()
                .filter(|starred| global.passes(&starred.origin))
                .count(),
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

    use super::{Dated, Line, lay_out};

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
    fn fills_grid_rows_within_a_month() {
        let items: Vec<Sent> = (1..=8).map(|day| at(2026, 11, day)).collect();
        let rows = lay_out(
            &items,
            |_| true,
            |items| {
                items
                    .chunks(6)
                    .map(|row| Line::Tiles(row.to_vec()))
                    .collect()
            },
        );
        assert_eq!(
            rows,
            vec![
                Line::Month(Some((2026, 11))),
                Line::Tiles(vec![0, 1, 2, 3, 4, 5]),
                Line::Tiles(vec![6, 7]),
            ]
        );
    }
}
