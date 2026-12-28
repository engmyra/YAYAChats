//! A list of actions that floats over the window, e.g. on a right click.
//! An entry can open a submenu beside the menu, as a flyout panel to its
//! right (to its left when the window has no room on the right), while
//! the menu itself stays showing. The flyout's first row sits level with
//! its parent entry, shifted up inside the window when there is no room
//! below that row for the whole flyout. The flyout hides once the pointer has
//! left both its parent entry and the flyout panel, after a short grace
//! so a diagonal move into the flyout still lands there.

use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    App, Div, Entity, MouseButton, Pixels, Point, SharedString, Stateful, Window, anchored,
    deferred, div, px, rgb, svg,
};

use crate::Icon;
use crate::components::separator::separator;
use crate::motion::rise_in;
use crate::theme::{ActiveTheme as _, Theme};

type Handler = Rc<dyn Fn(&mut Window, &mut App)>;

enum Entry {
    Action {
        icon: Icon,
        label: SharedString,
        danger: bool,
        /// Greyed out and unpickable, e.g. Paste image with no picture
        /// on the clipboard.
        disabled: bool,
        on_select: Handler,
    },
    /// An entry whose submenu is showing beside the menu, or would on
    /// hover or a press: `open` says it is the one showing.
    Submenu {
        icon: Icon,
        label: SharedString,
        open: bool,
        on_open: Handler,
    },
    Separator,
}

impl Entry {
    /// How tall the entry draws, for placing a flyout beside its parent.
    fn height(&self) -> f32 {
        match self {
            Self::Action { .. } | Self::Submenu { .. } => ROW_HEIGHT,
            Self::Separator => SEPARATOR_HEIGHT,
        }
    }

    fn label(&self) -> Option<&str> {
        match self {
            Self::Action { label, .. } | Self::Submenu { label, .. } => Some(label),
            Self::Separator => None,
        }
    }
}

/// How tall one action row is.
const ROW_HEIGHT: f32 = 34.0;
/// How tall a separator draws, its hairline and the room around it.
const SEPARATOR_HEIGHT: f32 = 9.0;
/// The least wide a menu draws; a long entry grows it past this.
const LEAST_WIDTH: f32 = 224.0;
/// The room between a menu and its flyout.
const FLYOUT_GAP: f32 = 4.0;
/// The margin [`Menu::at`] and [`Menu::above`] keep from the window's
/// edges when snapping the menu inside it, on top of the client inset.
const WINDOW_MARGIN: f32 = 8.0;
/// A panel's height beyond its entries: its border and the padding
/// above and below them.
const PANEL_CHROME_Y: f32 = 10.0;
/// How long a flyout stays after the pointer leaves its parent entry
/// and the flyout panel, so crossing the gap or a row below the parent
/// on the way into the flyout does not close it first.
const FLYOUT_GRACE: Duration = Duration::from_millis(300);

/// The submenu showing beside a menu: its entries, whether it flipped
/// to the menu's left for want of room on the right, and what hides it
/// once the pointer has moved away from it and its parent entry.
struct Flyout {
    menu: Box<Menu>,
    flipped: bool,
    on_close: Handler,
}

/// Where a menu was placed in the window, kept so its flyout can be
/// kept inside the window too: the anchored snap in [`Menu::at`] and
/// [`Menu::above`] only measures the menu itself, the flyout hanging
/// absolute beside it, so without this a flyout opening near the
/// window's foot ran off the bottom and was cut.
#[derive(Clone, Copy)]
enum Placement {
    /// The menu's top left corner at the point, as [`Menu::at`] puts it.
    At(Point<Pixels>),
    /// The menu's bottom left corner at the point, as [`Menu::above`]
    /// puts it.
    Above(Point<Pixels>),
}

/// Where a flyout sits beside its menu: how far below the menu's top
/// its panel starts (negative when it must rise above the menu), and
/// how tall it may draw before scrolling. `level` is the parent
/// entry's place in the menu, where the flyout starts while the whole
/// flyout fits below it; only when it would run past the window's
/// bottom margin is it shifted up, and never above the top margin, so
/// a menu at the window's top or middle keeps its flyout exactly
/// where it was. A menu placed nowhere (inline, as the gallery draws
/// one) keeps the level start and the old height cap.
fn flyout_place(
    viewport_height: f32,
    client_inset: f32,
    placement: Option<Placement>,
    menu_height: f32,
    level: f32,
    flyout_height: f32,
) -> (f32, f32) {
    let Some(placement) = placement else {
        return (level, (viewport_height - 16.0).max(120.0));
    };
    let margin = WINDOW_MARGIN + client_inset;
    let max_height = (viewport_height - 2.0 * margin).max(120.0);
    let shown = flyout_height.min(max_height);
    // The menu's top once the anchored snap has kept it inside the
    // window, worked the same way the snap works it: past the
    // window's foot it rises to the bottom margin, and a menu taller
    // than the window (or placed above a point near the top) then
    // starts at the top margin instead.
    let mut menu_top = match placement {
        Placement::At(at) => f32::from(at.y),
        Placement::Above(at) => f32::from(at.y) - menu_height,
    };
    if menu_top + menu_height > viewport_height {
        menu_top = viewport_height - margin - menu_height;
    }
    if menu_top < 0.0 {
        menu_top = margin;
    }
    let flyout_top = menu_top + level;
    if flyout_top + shown <= viewport_height - margin {
        return (level, max_height);
    }
    let shifted = (viewport_height - margin - shown).max(margin);
    (shifted - menu_top, max_height)
}

/// Where the pointer is around a showing flyout, kept across frames
/// while the flyout shows. Entering the parent entry or the flyout
/// panel bumps `generation`, cancelling a hide already counting down;
/// leaving both schedules one under the generation it bumped to, and
/// only that generation may hide the flyout when its grace runs out.
/// The parent is named by entry index, not just present or not, so
/// leaving the old parent after entering another one (the two hover
/// changes arrive in either order) does not hide the new flyout.
#[derive(Default)]
struct FlyoutHover {
    generation: u64,
    parent: Option<usize>,
    /// The pointer is on the bridge around the flyout panel: the gap
    /// padding and the room above it, where the wrapper's own hitbox
    /// is the front one.
    on_bridge: bool,
    /// The pointer is on the flyout panel itself, its rows included.
    /// Kept apart from `on_bridge`: the panel occludes the wrapper
    /// behind it, so crossing from the bridge onto a choice reports
    /// the wrapper left (in either order against the panel entered),
    /// and one shared flag would read that as leaving the flyout.
    on_panel: bool,
}

impl FlyoutHover {
    /// The pointer is somewhere that keeps the flyout: a hide counting
    /// down is called off.
    fn keep(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }

    /// Whether the pointer is on the parent entry, the bridge
    /// or the flyout panel: inside the pair, wherever it is.
    fn inside(&self) -> bool {
        self.parent.is_some() || self.on_bridge || self.on_panel
    }

    /// The generation a hide may run under, when the pointer is away
    /// from both the parent entry and the flyout panel.
    fn away(&mut self) -> Option<u64> {
        if self.inside() {
            return None;
        }
        self.keep();
        Some(self.generation)
    }
}

/// A showing flyout's hover state and what hides it, handed to the
/// parent entries, the menu's other rows and the flyout panel.
#[derive(Clone)]
struct FlyoutTracker {
    hover: Entity<FlyoutHover>,
    on_close: Handler,
}

impl FlyoutTracker {
    /// Whether the pointer is inside the pair: on the parent
    /// entry, the bridge or the flyout panel.
    fn inside(&self, cx: &App) -> bool {
        self.hover.read(cx).inside()
    }

    fn entered_parent(&self, index: usize, cx: &mut App) {
        self.hover.update(cx, |hover, _| {
            hover.parent = Some(index);
            hover.keep();
        });
    }

    fn left_parent(&self, index: usize, window: &mut Window, cx: &mut App) {
        self.hover.update(cx, |hover, _| {
            if hover.parent == Some(index) {
                hover.parent = None;
            }
        });
        self.schedule_hide(window, cx);
    }

    fn entered_bridge(&self, cx: &mut App) {
        self.hover.update(cx, |hover, _| {
            hover.on_bridge = true;
            hover.keep();
        });
    }

    fn left_bridge(&self, window: &mut Window, cx: &mut App) {
        self.hover.update(cx, |hover, _| hover.on_bridge = false);
        self.schedule_hide(window, cx);
    }

    fn entered_panel(&self, cx: &mut App) {
        self.hover.update(cx, |hover, _| {
            hover.on_panel = true;
            hover.keep();
        });
    }

    fn left_panel(&self, window: &mut Window, cx: &mut App) {
        self.hover.update(cx, |hover, _| hover.on_panel = false);
        self.schedule_hide(window, cx);
    }

    /// The pointer reached a row of the menu that opens no submenu:
    /// away from the flyout, whatever order the hover changes arrived
    /// in, so the flyout hides once the grace runs out.
    fn entered_action(&self, window: &mut Window, cx: &mut App) {
        self.hover.update(cx, |hover, _| {
            hover.parent = None;
            hover.on_bridge = false;
            hover.on_panel = false;
        });
        self.schedule_hide(window, cx);
    }

    /// Hides the flyout after [`FLYOUT_GRACE`], unless the pointer
    /// comes back to the parent entry or the flyout panel first.
    fn schedule_hide(&self, window: &mut Window, cx: &mut App) {
        let Some(generation) = self.hover.update(cx, |hover, _| hover.away()) else {
            return;
        };
        let hover = self.hover.clone();
        let on_close = Rc::clone(&self.on_close);
        window
            .spawn(cx, async move |cx| {
                cx.background_executor().timer(FLYOUT_GRACE).await;
                let _ = cx.update(|window, cx| {
                    if hover.read(cx).generation == generation {
                        on_close(window, cx);
                    }
                });
            })
            .detach();
    }
}

/// A menu of actions. Build it with [`Menu::new`], then show it where the
/// user clicked with [`Menu::at`], or inline (as the gallery does).
#[derive(IntoElement)]
pub struct Menu {
    entries: Vec<Entry>,
    on_dismiss: Option<Handler>,
    /// The submenu showing beside this menu, if one is.
    flyout: Option<Flyout>,
    /// Where the menu was placed in the window, once [`Menu::at`] or
    /// [`Menu::above`] placed it; `None` while it is drawn inline.
    placement: Option<Placement>,
}

impl std::fmt::Debug for Menu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Menu")
            .field("entries", &self.entries.len())
            .finish_non_exhaustive()
    }
}

impl Default for Menu {
    fn default() -> Self {
        Self::new()
    }
}

impl Menu {
    /// An empty menu.
    #[must_use]
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            on_dismiss: None,
            flyout: None,
            placement: None,
        }
    }

    /// An action; picking it runs `on_select`.
    #[must_use]
    pub fn action(
        mut self,
        icon: Icon,
        label: impl Into<SharedString>,
        on_select: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.entries.push(Entry::Action {
            icon,
            label: label.into(),
            danger: false,
            disabled: false,
            on_select: Rc::new(on_select),
        });
        self
    }

    /// An action that destroys something, set apart in the alert color.
    #[must_use]
    pub fn danger(
        mut self,
        icon: Icon,
        label: impl Into<SharedString>,
        on_select: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.entries.push(Entry::Action {
            icon,
            label: label.into(),
            danger: true,
            disabled: false,
            on_select: Rc::new(on_select),
        });
        self
    }

    /// An action that cannot be picked now, greyed out: it stays in
    /// place so the menu does not change shape, e.g. Paste image with
    /// no picture on the clipboard.
    #[must_use]
    pub fn disabled_action(mut self, icon: Icon, label: impl Into<SharedString>) -> Self {
        self.entries.push(Entry::Action {
            icon,
            label: label.into(),
            danger: false,
            disabled: true,
            on_select: Rc::new(|_, _| {}),
        });
        self
    }

    /// An entry opening a submenu beside the menu: hovering or pressing
    /// it runs `on_open`, which shows the submenu with
    /// [`Menu::flyout`]; `open` marks it while its submenu shows. The
    /// chevron saying a submenu opens is drawn for the caller.
    #[must_use]
    pub fn submenu(
        mut self,
        icon: Icon,
        label: impl Into<SharedString>,
        open: bool,
        on_open: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.entries.push(Entry::Submenu {
            icon,
            label: label.into(),
            open,
            on_open: Rc::new(on_open),
        });
        self
    }

    /// Shows `submenu` as a flyout panel beside this menu, its first row
    /// level with the open submenu entry while the whole flyout fits
    /// below that row, shifted up inside the window when it would not:
    /// to the right, or to the left when `flipped`. The caller flips it
    /// when the window has no room on the right (see
    /// [`Menu::estimated_width`]) and anchors the pair so this menu
    /// stays where it was clicked. Pressing outside both
    /// panels dismisses, as pressing outside the menu alone does.
    /// `on_close` hides the flyout, leaving the menu showing, once the
    /// pointer has left the parent entry and the flyout panel (a row
    /// that opens no submenu counts as away, another submenu's parent
    /// swaps the flyout to it instead) and a short grace for a diagonal
    /// move into the flyout has run out.
    #[must_use]
    pub fn flyout(
        mut self,
        submenu: Menu,
        flipped: bool,
        on_close: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.flyout = Some(Flyout {
            menu: Box::new(submenu),
            flipped,
            on_close: Rc::new(on_close),
        });
        self
    }

    /// How wide the menu will draw, near enough to place a flyout beside
    /// it: its least width, or room for its longest entry. The panel
    /// itself sizes to its entries; this only guides the placing.
    #[must_use]
    pub fn estimated_width(&self) -> Pixels {
        let longest = self
            .entries
            .iter()
            .filter_map(Entry::label)
            .map(|label| label.chars().count())
            .max()
            .unwrap_or(0);
        // The icon, the gaps and the padding around the text, at about
        // seven pixels a character of 14px text.
        px((longest as f32 * 7.0 + 84.0).clamp(LEAST_WIDTH, 380.0))
    }

    /// How tall the menu will draw: its entries at their row heights,
    /// with the panel's border and padding around them. Near enough to
    /// place a flyout beside it and keep both inside the window.
    fn estimated_height(&self) -> f32 {
        PANEL_CHROME_Y + self.entries.iter().map(Entry::height).sum::<f32>()
    }

    /// A hairline between groups of actions.
    #[must_use]
    pub fn separator(mut self) -> Self {
        self.entries.push(Entry::Separator);
        self
    }

    /// Runs `on_dismiss` when the user presses outside the menu.
    #[must_use]
    pub fn on_dismiss(mut self, on_dismiss: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(on_dismiss));
        self
    }

    /// The menu floating at `position` in the window, kept inside the
    /// window when the click was near an edge. Priority 7: over
    /// dialogs (2, viewer 3, over-dialog 5) and the photo viewer
    /// (6) — a dropdown opened inside the settings dialog was
    /// drawn behind that dialog at priority 1.
    #[must_use]
    pub fn at(mut self, position: Point<Pixels>) -> impl IntoElement {
        self.placement = Some(Placement::At(position));
        deferred(
            anchored()
                .position(position)
                .snap_to_window_with_margin(px(WINDOW_MARGIN))
                .child(rise_in("menu-in", div().child(self), 6.0)),
        )
        .with_priority(7)
    }
}

impl Menu {
    /// The menu rising from `position`, its bottom left corner there: for
    /// a button at the window's foot, such as the composer's.
    #[must_use]
    pub fn above(mut self, position: Point<Pixels>) -> impl IntoElement {
        self.placement = Some(Placement::Above(position));
        deferred(
            anchored()
                .anchor(gpui::Anchor::BottomLeft)
                .position(position)
                .snap_to_window_with_margin(px(WINDOW_MARGIN))
                .child(rise_in("menu-in", div().child(self), 6.0)),
        )
        .with_priority(7)
    }
}

impl RenderOnce for Menu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = *cx.theme();
        let menu_height = self.estimated_height();
        let placement = self.placement;
        let on_dismiss = self.on_dismiss;
        let flyout = self.flyout;
        // The flyout's hover state lives as long as it keeps showing,
        // across the menu's redraws, so a hide counting down can still
        // be called off by the pointer coming back.
        let tracker = flyout.as_ref().map(|flyout| FlyoutTracker {
            hover: window.use_keyed_state("menu-flyout-hover", cx, |_, _| FlyoutHover::default()),
            on_close: Rc::clone(&flyout.on_close),
        });
        // The flyout's first row sits level with the entry that opened
        // it while the whole flyout fits below that row. The anchored
        // snap measures the main menu alone (the flyout hangs absolute
        // beside it), so a flyout opening near the window's foot is
        // shifted up inside the window here instead, by however much
        // it would have run off the bottom.
        let level = self
            .entries
            .iter()
            .take_while(|entry| !matches!(entry, Entry::Submenu { open: true, .. }))
            .map(Entry::height)
            .sum::<f32>();
        let viewport_height = f32::from(window.viewport_size().height);
        let client_inset = window.client_inset().map_or(0.0, f32::from);
        let main_panel = panel(self.entries, theme, tracker.as_ref(), false);
        let beside = flyout.map(|flyout| {
            let flipped = flyout.flipped;
            let (offset, max_height) = flyout_place(
                viewport_height,
                client_inset,
                placement,
                menu_height,
                level,
                flyout.menu.estimated_height(),
            );
            let flyout_panel = div()
                .id("menu-flyout")
                // Absolute beside the main panel: in flow, a tall
                // flyout (Labels) grew the anchored pair and the
                // snap-to-window clamp dragged the main menu up.
                // Now the pair is the main menu alone, anchored
                // where clicked, and the flyout scrolls itself.
                // Shifted up, it may rise above the menu's top; the
                // room above its panel stays as the hover bridge
                // while any of it is left.
                .absolute()
                .top(px(offset.min(0.0)))
                .when(flipped, |panel| panel.right_full().pr(px(FLYOUT_GAP)))
                .when(!flipped, |panel| panel.left_full().pl(px(FLYOUT_GAP)))
                .pt(px(offset.max(0.0)))
                // The bridge around the panel (gap and room above)
                // keeps it; leaving bridge and panel hides it once
                // the grace runs out, unless the pointer is back on
                // the parent entry by then.
                .when_some(tracker.clone(), |panel, tracker| {
                    panel.on_hover(move |hovered, window, cx| {
                        if *hovered {
                            tracker.entered_bridge(cx);
                        } else {
                            tracker.left_bridge(window, cx);
                        }
                    })
                })
                // The panel itself reports the pointer on it (its rows
                // included): it occludes this wrapper, so the wrapper
                // alone reads a choice touched as the flyout left.
                .child(
                    div()
                        .id("menu-flyout-scroll")
                        .max_h(px(max_height))
                        .overflow_y_scroll()
                        .child(panel(flyout.menu.entries, theme, tracker.as_ref(), true)),
                );
            (flyout_panel, flipped)
        });
        // Pressing outside both panels dismisses. The pair's own
        // bounds are the main panel alone, the flyout hanging
        // absolute beside it, so a press in the flyout read as
        // outside and dismissed in the capture phase, before the
        // row pressed could run: a choice that only acts (mute
        // for an hour) still landed, but one that swaps the
        // flyout (Select tone, Edit labels) found the menu
        // already closed and showed nothing, and picking several
        // labels closed the menu at the first. The hover state
        // knows where the pointer is: a press while it is on the
        // parent entry, the bridge or the flyout panel is inside
        // the pair and never dismisses.
        let dismiss_tracker = tracker.clone();
        let mut pair = div().id("menu").relative().flex().items_start().when_some(
            on_dismiss,
            |pair, on_dismiss| {
                pair.on_mouse_down_out(move |_, window, cx| {
                    if dismiss_tracker
                        .as_ref()
                        .is_some_and(|tracker| tracker.inside(cx))
                    {
                        return;
                    }
                    on_dismiss(window, cx);
                })
            },
        );
        pair = match beside {
            Some((flyout, true)) => pair.child(flyout).child(main_panel),
            Some((flyout, false)) => pair.child(main_panel).child(flyout),
            None => pair.child(main_panel),
        };
        pair
    }
}

/// One menu panel: its entries on glass. `tracker` is the showing
/// flyout's: beside it (`inside_flyout` false) the menu's rows report
/// reaching one that opens no submenu as away; the flyout panel
/// itself (`inside_flyout` true) reports the pointer on it, rows
/// included, as inside, and its rows get no tracker. A menu with no
/// flyout passes none.
fn panel(
    entries: Vec<Entry>,
    theme: Theme,
    tracker: Option<&FlyoutTracker>,
    inside_flyout: bool,
) -> Stateful<Div> {
    // The flyout panel's own hover, apart from the bridge around it.
    let panel_tracker = if inside_flyout {
        tracker.cloned()
    } else {
        None
    };
    let row_tracker = if inside_flyout {
        None
    } else {
        tracker.cloned()
    };
    div()
        .id(if inside_flyout {
            "menu-flyout-panel"
        } else {
            "menu-panel"
        })
        .when_some(panel_tracker, |surface, tracker| {
            surface.on_hover(move |hovered, window, cx| {
                if *hovered {
                    tracker.entered_panel(cx);
                } else {
                    tracker.left_panel(window, cx);
                }
            })
        })
        // Grows past its usual width for a long item, as translations
        // often are, rather than letting it spill out.
        .min_w(px(LEAST_WIDTH))
        .py_1()
        .flex()
        .flex_col()
        .rounded_xl()
        .bg(rgb(theme.panel))
        .map(|surface| theme.glass(surface))
        .occlude()
        .children(
            entries
                .into_iter()
                .enumerate()
                .map(|(index, entry)| match entry {
                    Entry::Separator => div().mx_3().my_1().child(separator(theme)),
                    Entry::Action {
                        icon,
                        label,
                        danger,
                        disabled,
                        on_select,
                    } => action_row(
                        index,
                        icon,
                        label,
                        danger,
                        disabled,
                        on_select,
                        row_tracker.clone(),
                        theme,
                    ),
                    Entry::Submenu {
                        icon,
                        label,
                        open,
                        on_open,
                    } => submenu_row(
                        index,
                        icon,
                        label,
                        open,
                        on_open,
                        row_tracker.clone(),
                        theme,
                    ),
                }),
        )
}

fn action_row(
    index: usize,
    icon: Icon,
    label: SharedString,
    danger: bool,
    disabled: bool,
    on_select: Handler,
    tracker: Option<FlyoutTracker>,
    theme: Theme,
) -> Div {
    let (ink, glyph) = if disabled {
        (theme.muted, theme.muted)
    } else if danger {
        (theme.alert, theme.alert)
    } else {
        (theme.text, theme.muted)
    };
    div().px_1().child(
        div()
            .id(("menu-action", index))
            .h(px(ROW_HEIGHT))
            .px_3()
            .flex()
            .items_center()
            .gap_3()
            .rounded_md()
            .text_size(px(14.0))
            .text_color(rgb(ink))
            .when(!disabled, |row| {
                row.cursor_pointer()
                    .hover(|row| row.bg(rgb(theme.raised)))
                    // A row opening no submenu is away from a showing
                    // flyout: reaching it hides the flyout after the
                    // grace, unless the pointer is only crossing it
                    // on the way into the flyout.
                    .when_some(tracker, |row, tracker| {
                        row.on_hover(move |hovered, window, cx| {
                            if *hovered {
                                tracker.entered_action(window, cx);
                            }
                        })
                    })
                    // On press, so the action runs even when the press
                    // also counts as a click outside another floating
                    // element.
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        on_select(window, cx);
                    })
            })
            .child(
                svg()
                    .path(icon.path())
                    .size(px(16.0))
                    .flex_none()
                    .text_color(rgb(glyph)),
            )
            .child(label),
    )
}

/// A submenu's parent entry: lit while its flyout shows, opening it on
/// hover or a press, with a chevron saying more opens beside it.
fn submenu_row(
    index: usize,
    icon: Icon,
    label: SharedString,
    open: bool,
    on_open: Handler,
    tracker: Option<FlyoutTracker>,
    theme: Theme,
) -> Div {
    let hovered = Rc::clone(&on_open);
    let hover_tracker = tracker.clone();
    div().px_1().child(
        div()
            .id(("menu-submenu", index))
            .h(px(ROW_HEIGHT))
            .px_3()
            .flex()
            .items_center()
            .gap_3()
            .rounded_md()
            .text_size(px(14.0))
            .text_color(rgb(theme.text))
            .cursor_pointer()
            .when(open, |row| row.bg(rgb(theme.raised)))
            .hover(|row| row.bg(rgb(theme.raised)))
            // Hovering another parent swaps the flyout to it; pressing
            // opens it too, for a pointer that arrived without hovering.
            // Leaving a parent hides its flyout after the grace, unless
            // the pointer reaches the flyout (or another parent, which
            // swaps) first.
            .on_hover(move |hovered_now, window, cx| {
                if *hovered_now {
                    if let Some(tracker) = &hover_tracker {
                        tracker.entered_parent(index, cx);
                    }
                    hovered(window, cx);
                } else if let Some(tracker) = &hover_tracker {
                    tracker.left_parent(index, window, cx);
                }
            })
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                if let Some(tracker) = &tracker {
                    tracker.entered_parent(index, cx);
                }
                on_open(window, cx);
            })
            .child(
                svg()
                    .path(icon.path())
                    .size(px(16.0))
                    .flex_none()
                    .text_color(rgb(theme.muted)),
            )
            .child(div().flex_1().child(label))
            .child(
                svg()
                    .path(Icon::ChevronRight.path())
                    .size(px(14.0))
                    .flex_none()
                    .text_color(rgb(theme.muted)),
            ),
    )
}

#[cfg(test)]
mod tests;
