//! How the window's parts are sized: the sizes the user drags their
//! edges to and whether the chat list is hidden, kept between runs in
//! `layout.conf`, for every account alike, and the panes the chat area
//! is split into.

mod panes;
mod settings;
mod tabs;

pub use panes::{
    Axis, Edge, GUTTER, Gutter, GutterId, LEAST_PANE, Landing, NotATree, PaneId, PaneTree, Rect,
    Tile,
};
pub use settings::StartupSettings;
pub use tabs::Tabs;

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use gpui::{App, AppContext as _};
use natizap_ui::Span;

/// A part of the window the user resizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// The side column: the chat list, or the place the rail shows. It
    /// folds to a column of pictures.
    Side,
    /// A profile open beside the conversation.
    Profile,
}

impl Part {
    const ALL: [Self; 2] = [Self::Side, Self::Profile];

    /// The part's name in the file.
    fn key(self) -> &'static str {
        match self {
            Self::Side => "side",
            Self::Profile => "profile",
        }
    }

    /// How big the part is before the user resizes it, and its bounds.
    fn first(self) -> Span {
        match self {
            Self::Side => Span::new(380.0, LEAST_SIDE, 480.0, 200.0, 72.0),
            Self::Profile => Span::new(380.0, 320.0, 480.0, 0.0, 0.0),
        }
    }
}

/// The lines an older version kept its one space in: the panes' tree,
/// and the chat each pane showed, the pane's number following the start.
const OLD_PANES: &str = "panes";
const OLD_PANE_CHAT: &str = "pane_chat.";
/// The line saying which space was shown.
const SPACE_SHOWN: &str = "space_shown";
/// The line saying the user hid the chat list.
const CHAT_LIST_HIDDEN: &str = "chat_list_hidden";
/// The line saying the last run's chats reopen on start.
const OPEN_LAST_CHAT: &str = "open_last_chat";
/// The line saying how far the view is zoomed, in percent.
const VIEW_ZOOM: &str = "view_zoom";

/// The narrowest the side column opens: the chat list's filter chips
/// fit side by side, in English and in Portuguese.
const LEAST_SIDE: f32 = 330.0;

/// A space as the last run left it: its panes, and the chats each held
/// as tabs, by their address.
#[derive(Debug, Clone, PartialEq)]
pub struct KeptSpace {
    /// How the panes were laid out.
    pub tree: PaneTree,
    /// The tabs of each pane; a pane holding none is left out.
    pub tabs: Vec<(PaneId, Tabs<String>)>,
}

/// The chat area's spaces as the last run left them, and the one shown.
#[derive(Debug, Clone, PartialEq)]
pub struct KeptSpaces {
    /// Every space, in order; never empty.
    pub spaces: Vec<KeptSpace>,
    /// Where the space shown is.
    pub shown: usize,
}

/// The sizes of the window's parts, the one being resized, whether the
/// chat list is hidden, and the panes the chat area was split into.
#[derive(Debug)]
pub struct Layout {
    path: PathBuf,
    side: Span,
    profile: Span,
    /// Whether the user hid the chat list, leaving the chat area the
    /// side column's room; its kept size is untouched, so showing it
    /// again restores it as it was.
    chat_list_hidden: bool,
    /// Whether the chats open last run reopen on start; off, the app
    /// starts with no chat open.
    open_last_chat: bool,
    /// How far the view is zoomed, in percent (Ctrl+plus/minus).
    view_zoom: u32,
    /// The part whose edge is being dragged, if one is.
    resizing: Option<Part>,
    spaces: Option<KeptSpaces>,
}

impl Layout {
    /// The sizes kept in the file at `path`, or the first ones when it
    /// holds none or cannot be read.
    #[must_use]
    pub fn new(path: PathBuf) -> Self {
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) => {
                if error.kind() != std::io::ErrorKind::NotFound {
                    tracing::warn!(%error, "could not read the window's layout");
                }
                String::new()
            }
        };
        let mut layout = Self {
            path,
            side: Part::Side.first(),
            profile: Part::Profile.first(),
            chat_list_hidden: false,
            open_last_chat: false,
            view_zoom: 100,
            resizing: None,
            spaces: None,
        };
        layout.parse(&text);
        layout
    }

    /// How `part` is sized.
    #[must_use]
    pub fn span(&self, part: Part) -> Span {
        match part {
            Part::Side => self.side,
            Part::Profile => self.profile,
        }
    }

    fn span_mut(&mut self, part: Part) -> &mut Span {
        match part {
            Part::Side => &mut self.side,
            Part::Profile => &mut self.profile,
        }
    }

    /// The part whose edge is being dragged, if one is.
    #[must_use]
    pub fn resizing(&self) -> Option<Part> {
        self.resizing
    }

    /// Sizes `part` as its edge, being dragged, asks.
    pub fn drag(&mut self, part: Part, wanted: f32) {
        self.span_mut(part).drag_to(wanted);
        self.resizing = Some(part);
    }

    /// Ends a drag, keeping the size it left; whether one was under way.
    pub fn settle(&mut self, cx: &App) -> bool {
        let dragged = self.resizing.take().is_some();
        if dragged {
            self.keep(cx);
        }
        dragged
    }

    /// Grows `part` by `delta`, or shrinks it, as the arrow keys do.
    pub fn nudge(&mut self, part: Part, delta: f32, cx: &App) {
        self.span_mut(part).nudge(delta);
        self.keep(cx);
    }

    /// Folds `part`, or opens it again to its last size.
    pub fn toggle(&mut self, part: Part, cx: &App) {
        self.span_mut(part).toggle();
        self.keep(cx);
    }

    /// Whether the user hid the chat list.
    #[must_use]
    pub fn chat_list_hidden(&self) -> bool {
        self.chat_list_hidden
    }

    /// Hides the chat list, or shows it again at its kept size.
    pub fn set_chat_list_hidden(&mut self, hidden: bool, cx: &App) {
        if self.chat_list_hidden != hidden {
            self.chat_list_hidden = hidden;
            self.keep(cx);
        }
    }

    /// Whether the chats open last run reopen on start.
    #[must_use]
    pub fn open_last_chat(&self) -> bool {
        self.open_last_chat
    }

    /// Chooses whether the last run's chats reopen on start.
    pub fn set_open_last_chat(&mut self, open: bool, cx: &App) {
        if self.open_last_chat != open {
            self.open_last_chat = open;
            self.keep(cx);
        }
    }

    /// How far the view is zoomed, in percent.
    #[must_use]
    pub fn view_zoom(&self) -> u32 {
        self.view_zoom
    }

    /// Zooms the view to `percent`, kept between runs.
    pub fn set_view_zoom(&mut self, percent: u32, cx: &App) {
        let percent = percent.clamp(natizap_ui::LEAST_ZOOM, natizap_ui::MOST_ZOOM);
        if self.view_zoom != percent {
            self.view_zoom = percent;
            self.keep(cx);
        }
    }

    /// The spaces the last run left, if it left any.
    #[must_use]
    pub fn spaces(&self) -> Option<&KeptSpaces> {
        self.spaces.as_ref()
    }

    /// Keeps `spaces`, when they changed since they were last kept.
    pub fn keep_spaces(&mut self, spaces: KeptSpaces, cx: &App) {
        // Compared as written: which pane is maximized is not kept.
        let written = |spaces: &KeptSpaces| {
            let mut text = String::new();
            write_spaces(&mut text, spaces);
            text
        };
        if self.spaces.as_ref().map(written) == Some(written(&spaces)) {
            return;
        }
        self.spaces = Some(spaces);
        self.keep(cx);
    }

    /// Writes the sizes to the file, off the UI thread.
    fn keep(&self, cx: &App) {
        let (path, text) = (self.path.clone(), self.format());
        cx.background_spawn(async move {
            if let Err(error) = std::fs::write(&path, text) {
                tracing::warn!(%error, "could not keep the window's layout");
            }
        })
        .detach();
    }

    /// The file's `text`. Unknown lines, such as ones a newer version
    /// wrote, are skipped, and missing ones keep the first sizes.
    fn parse(&mut self, text: &str) {
        let value = |key: &str| {
            text.lines()
                .filter_map(|line| line.split_once('='))
                .find(|(found, _)| found.trim() == key)
                .map(|(_, value)| value.trim())
        };
        for part in Part::ALL {
            let span = self.span_mut(part);
            if let Some(size) = value(part.key()).and_then(|size| size.parse::<f32>().ok()) {
                span.drag_to(size);
            }
            if value(&format!("{}_folded", part.key())) == Some("true") {
                span.toggle();
            }
        }
        self.chat_list_hidden = value(CHAT_LIST_HIDDEN) == Some("true");
        self.open_last_chat = value(OPEN_LAST_CHAT) == Some("true");
        if let Some(percent) = value(VIEW_ZOOM).and_then(|v| v.parse::<u32>().ok()) {
            self.view_zoom = percent.clamp(natizap_ui::LEAST_ZOOM, natizap_ui::MOST_ZOOM);
        }
        self.spaces = read_spaces(&value).or_else(|| read_old_space(&value));
    }

    fn format(&self) -> String {
        let mut text = String::new();
        for part in Part::ALL {
            let span = self.span(part);
            // Writing to a String cannot fail.
            let _ = writeln!(text, "{}={}", part.key(), span.open_size());
            if span.is_folded() {
                let _ = writeln!(text, "{}_folded=true", part.key());
            }
        }
        if self.chat_list_hidden {
            let _ = writeln!(text, "{CHAT_LIST_HIDDEN}=true");
        }
        if self.open_last_chat {
            let _ = writeln!(text, "{OPEN_LAST_CHAT}=true");
        }
        if self.view_zoom != 100 {
            let _ = writeln!(text, "{VIEW_ZOOM}={}", self.view_zoom);
        }
        if let Some(spaces) = &self.spaces {
            write_spaces(&mut text, spaces);
        }
        text
    }

    /// Where the file is, in `data_dir`.
    #[must_use]
    pub fn path_in(data_dir: &Path) -> PathBuf {
        data_dir.join("layout.conf")
    }
}

/// Writes `spaces` as lines: each space's tree, then each pane's tabs,
/// their addresses parted by commas, then the one shown and the passing
/// one, if any, each after a semicolon.
fn write_spaces(text: &mut String, spaces: &KeptSpaces) {
    // Writing to a String cannot fail.
    let _ = writeln!(text, "{SPACE_SHOWN}={}", spaces.shown);
    for (index, space) in spaces.spaces.iter().enumerate() {
        let _ = writeln!(text, "space.{index}.panes={}", space.tree);
        for (pane, tabs) in &space.tabs {
            let _ = write!(
                text,
                "space.{index}.tabs.{}={};{}",
                pane.0,
                tabs.items().join(","),
                tabs.active_index()
            );
            if let Some(passing) = tabs.passing_index() {
                let _ = write!(text, ";{passing}");
            }
            text.push('\n');
        }
    }
}

/// The spaces `value` finds, if it finds any.
fn read_spaces<'a>(value: &impl Fn(&str) -> Option<&'a str>) -> Option<KeptSpaces> {
    let spaces: Vec<KeptSpace> = (0..)
        .map_while(|index| {
            let tree = value(&format!("space.{index}.panes"))?
                .parse::<PaneTree>()
                .ok()?;
            let tabs = tree
                .panes()
                .into_iter()
                .filter_map(|pane| {
                    let mut fields = value(&format!("space.{index}.tabs.{}", pane.0))?.split(';');
                    let (chats, active) = (fields.next()?, fields.next()?);
                    let passing = fields.next().and_then(|passing| passing.parse().ok());
                    let chats: Vec<String> = chats
                        .split(',')
                        .filter(|chat| !chat.is_empty())
                        .map(str::to_owned)
                        .collect();
                    let active = active.parse().unwrap_or(0);
                    (!chats.is_empty())
                        .then(|| (pane, Tabs::from_items(chats, active).passing_at(passing)))
                })
                .collect();
            Some(KeptSpace { tree, tabs })
        })
        .collect();
    let shown = value(SPACE_SHOWN)
        .and_then(|shown| shown.parse().ok())
        .unwrap_or(0);
    (!spaces.is_empty()).then(|| KeptSpaces {
        shown: usize::min(shown, spaces.len() - 1),
        spaces,
    })
}

/// The one space an older version kept, each pane showing one chat.
fn read_old_space<'a>(value: &impl Fn(&str) -> Option<&'a str>) -> Option<KeptSpaces> {
    let tree = value(OLD_PANES)?.parse::<PaneTree>().ok()?;
    let tabs = tree
        .panes()
        .into_iter()
        .filter_map(|pane| {
            let chat = value(&format!("{OLD_PANE_CHAT}{}", pane.0))?;
            (!chat.is_empty()).then(|| (pane, Tabs::from_items(vec![chat.to_owned()], 0)))
        })
        .collect();
    Some(KeptSpaces {
        spaces: vec![KeptSpace { tree, tabs }],
        shown: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::{Edge, KeptSpace, KeptSpaces, Layout, PaneId, PaneTree, Part, Rect, Tabs};

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    /// A file of its own for test `name`, in a folder made for it.
    fn scratch(name: &str) -> std::io::Result<std::path::PathBuf> {
        let dir =
            std::env::temp_dir().join(format!("natizap-layout-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        Ok(Layout::path_in(&dir))
    }

    #[test]
    fn reads_back_the_sizes_it_wrote() -> std::io::Result<()> {
        let path = scratch("round-trip")?;
        let mut layout = Layout::new(path.clone());
        layout.drag(Part::Side, 420.0);
        layout.drag(Part::Side, 120.0);
        layout.drag(Part::Profile, 350.0);
        layout.chat_list_hidden = true;
        std::fs::write(&path, layout.format())?;

        let read = Layout::new(path);
        assert!(read.chat_list_hidden());
        assert!(read.span(Part::Side).is_folded());
        assert!(close(read.span(Part::Side).open_size(), 420.0));
        assert!(close(read.span(Part::Profile).size(), 350.0));
        Ok(())
    }

    #[test]
    fn keeps_sizes_from_the_file_within_their_bounds() -> std::io::Result<()> {
        let path = scratch("bounds")?;
        std::fs::write(&path, "side=9000\nprofile=nonsense\nwhat=1\n")?;
        let read = Layout::new(path);
        assert!(close(read.span(Part::Side).size(), 480.0));
        assert!(close(read.span(Part::Profile).size(), 380.0));
        Ok(())
    }

    #[test]
    fn reads_back_the_spaces_and_their_tabs() -> std::io::Result<()> {
        let path = scratch("spaces")?;
        let mut tree = PaneTree::new();
        let _ = tree.split(PaneId(0), Edge::Right, Rect::sized(1600.0, 900.0));
        let chats = vec!["1@s.whatsapp.net".to_owned(), "2@g.us".to_owned()];
        let spaces = KeptSpaces {
            spaces: vec![
                KeptSpace {
                    tree: PaneTree::new(),
                    tabs: Vec::new(),
                },
                KeptSpace {
                    tree,
                    tabs: vec![(PaneId(1), Tabs::from_items(chats, 1).passing_at(Some(0)))],
                },
            ],
            shown: 1,
        };
        let mut layout = Layout::new(path.clone());
        layout.spaces = Some(spaces.clone());
        std::fs::write(&path, layout.format())?;

        let read = Layout::new(path);
        let written = |spaces: &KeptSpaces| {
            let mut text = String::new();
            super::write_spaces(&mut text, spaces);
            text
        };
        assert_eq!(read.spaces().map(written), Some(written(&spaces)));
        Ok(())
    }

    #[test]
    fn reads_the_one_space_an_older_version_kept() -> std::io::Result<()> {
        let path = scratch("old-panes")?;
        std::fs::write(
            &path,
            "panes=1|a[0@0.5,1@0.5]\npane_chat.1=1@s.whatsapp.net\n",
        )?;
        let read = Layout::new(path);
        let spaces = read.spaces();
        assert_eq!(spaces.map(|kept| kept.spaces.len()), Some(1));
        let tabs = spaces.and_then(|kept| kept.spaces[0].tabs.first().cloned());
        assert_eq!(
            tabs,
            Some((
                PaneId(1),
                Tabs::from_items(vec!["1@s.whatsapp.net".to_owned()], 0)
            ))
        );
        Ok(())
    }
}
