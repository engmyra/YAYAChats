//! A list of actions that floats over the window, e.g. on a right click.
//! An entry can open a submenu beside the menu, as a flyout panel to its
//! right (to its left when the window has no room on the right), while
//! the menu itself stays showing. The flyout hides once the pointer has
//! left both its parent entry and the flyout panel, after a short grace
//! so a diagonal move into the flyout still lands there.

use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    App, Div, Entity, MouseButton, Pixels, Point, SharedString, Window, anchored, deferred, div,
    px, rgb, svg,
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
/// How long a flyout stays after the pointer leaves its parent entry
/// and the flyout panel, so crossing the gap or a row below the parent
/// on the way into the flyout does not close it first.
const FLYOUT_GRACE: Duration = Duration::from_millis(200);
/// How long the pointer must rest on another submenu's parent
/// before the flyout swaps to it. Sweeping across Download, Labels
/// and Snooze on the way somewhere else used to rebuild the whole
/// menu and flyout at every parent crossed, which flickered and
/// lagged; the first flyout still opens at once, and a press always
/// opens at once.
const FLYOUT_SWAP_INTENT: Duration = Duration::from_millis(50);

/// The submenu showing beside a menu: its entries, whether it flipped
/// to the menu's left for want of room on the right, and what hides it
/// once the pointer has moved away from it and its parent entry.
struct Flyout {
    menu: Box<Menu>,
    flipped: bool,
    on_close: Handler,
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
    inside_flyout: bool,
    /// The parent a swap is counting down for, if one is.
    pending: Option<usize>,
}

impl FlyoutHover {
    /// The pointer is somewhere that keeps the flyout: a hide counting
    /// down is called off.
    fn keep(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }

    /// The generation a hide may run under, when the pointer is away
    /// from both the parent entry and the flyout panel.
    fn away(&mut self) -> Option<u64> {
        if self.parent.is_some() || self.inside_flyout {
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

    fn entered_flyout(&self, cx: &mut App) {
        self.hover.update(cx, |hover, _| {
            hover.inside_flyout = true;
            hover.keep();
        });
    }

    fn left_flyout(&self, window: &mut Window, cx: &mut App) {
        self.hover
            .update(cx, |hover, _| hover.inside_flyout = false);
        self.schedule_hide(window, cx);
    }

    /// The pointer reached a row of the menu that opens no submenu:
    /// away from the flyout, whatever order the hover changes arrived
    /// in, so the flyout hides once the grace runs out.
    fn entered_action(&self, window: &mut Window, cx: &mut App) {
        self.hover.update(cx, |hover, _| {
            hover.parent = None;
            hover.inside_flyout = false;
        });
        self.schedule_hide(window, cx);
    }

    /// Swaps the flyout to parent `index` once the pointer has
    /// rested on it for [`FLYOUT_SWAP_INTENT`], unless it moves on
    /// first (leaving, or resting on another parent, calls it off).
    fn intent(&self, index: usize, on_open: Handler, window: &mut Window, cx: &mut App) {
        let generation = self.hover.update(cx, |hover, _| {
            hover.pending = Some(index);
            hover.keep();
            hover.generation
        });
        let hover = self.hover.clone();
        window
            .spawn(cx, async move |cx| {
                cx.background_executor().timer(FLYOUT_SWAP_INTENT).await;
                let _ = cx.update(|window, cx| {
                    let resting = hover.read(cx).pending == Some(index)
                        && hover.read(cx).generation == generation;
                    if resting {
                        on_open(window, cx);
                    }
                });
            })
            .detach();
    }

    /// Calls off a swap counting down for parent `index`.
    fn cancel_intent(&self, index: usize, cx: &mut App) {
        self.hover.update(cx, |hover, _| {
            if hover.pending == Some(index) {
                hover.pending = None;
                hover.keep();
            }
        });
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
    /// level with the open submenu entry: to the right, or to the left
    /// when `flipped`. The caller flips it when the window has no room
    /// on the right (see [`Menu::estimated_width`]) and anchors the pair
    /// so this menu stays where it was clicked. Pressing outside both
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
    /// window when the click was near an edge.
    #[must_use]
    pub fn at(self, position: Point<Pixels>) -> impl IntoElement {
        deferred(
            anchored()
                .position(position)
                .snap_to_window_with_margin(px(8.0))
                .child(rise_in("menu-in", div().child(self), 6.0)),
        )
        .with_priority(1)
    }
}

impl Menu {
    /// The menu rising from `position`, its bottom left corner there: for
    /// a button at the window's foot, such as the composer's.
    #[must_use]
    pub fn above(self, position: Point<Pixels>) -> impl IntoElement {
        deferred(
            anchored()
                .anchor(gpui::Anchor::BottomLeft)
                .position(position)
                .snap_to_window_with_margin(px(8.0))
                .child(rise_in("menu-in", div().child(self), 6.0)),
        )
        .with_priority(1)
    }
}

impl RenderOnce for Menu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = *cx.theme();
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
        // it; the anchored pair is kept inside the window as a whole, so
        // a flyout that would run off the bottom is clamped up with it.
        let level = self
            .entries
            .iter()
            .take_while(|entry| !matches!(entry, Entry::Submenu { open: true, .. }))
            .map(Entry::height)
            .sum::<f32>();
        let any_open = self
            .entries
            .iter()
            .any(|entry| matches!(entry, Entry::Submenu { open: true, .. }));
        let main_panel = panel(self.entries, theme, tracker.as_ref(), any_open);
        let beside = flyout.map(|flyout| {
            let flipped = flyout.flipped;
            // As wide as it was estimated when the pair was placed:
            // swapping to a narrower flyout then does not shrink
            // the pair and shift the menu under the pointer.
            let width = flyout.menu.estimated_width();
            let flyout_panel = div()
                .id("menu-flyout")
                .min_w(width)
                .pt(px(level.max(0.0)))
                // Inside the flyout panel (its rows included) keeps it;
                // leaving it hides it once the grace runs out, unless
                // the pointer is back on the parent entry by then.
                .when_some(tracker, |panel, tracker| {
                    panel.on_hover(move |hovered, window, cx| {
                        if *hovered {
                            tracker.entered_flyout(cx);
                        } else {
                            tracker.left_flyout(window, cx);
                        }
                    })
                })
                // The flyout's own rows open nothing beside it, so they
                // get no tracker: reaching one is inside, not away.
                .child(panel(flyout.menu.entries, theme, None, false));
            (flyout_panel, flipped)
        });
        let mut pair = div()
            .id("menu")
            .flex()
            .items_start()
            .gap(px(FLYOUT_GAP))
            // Pressing outside both panels dismisses; a press on either
            // is inside, so picking from the flyout keeps the pair.
            .when_some(on_dismiss, |pair, on_dismiss| {
                pair.on_mouse_down_out(move |_, window, cx| on_dismiss(window, cx))
            });
        pair = match beside {
            Some((flyout, true)) => pair.child(flyout).child(main_panel),
            Some((flyout, false)) => pair.child(main_panel).child(flyout),
            None => pair.child(main_panel),
        };
        pair
    }
}

/// One menu panel: its entries on glass. `tracker` is the showing
/// flyout's, for the menu panel beside it; the flyout panel itself and
/// a menu with no flyout pass none.
fn panel(
    entries: Vec<Entry>,
    theme: Theme,
    tracker: Option<&FlyoutTracker>,
    any_open: bool,
) -> Div {
    div()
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
                        tracker.cloned(),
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
                        any_open,
                        on_open,
                        tracker.cloned(),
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
#[expect(
    clippy::too_many_arguments,
    reason = "a submenu row is its entry, its state and its handlers"
)]
fn submenu_row(
    index: usize,
    icon: Icon,
    label: SharedString,
    open: bool,
    any_open: bool,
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
            // Hovering a parent opens its flyout at once when none
            // shows, and swaps to it after a brief rest when another
            // shows, so sweeping across parents rebuilds nothing;
            // pressing always opens at once, for a pointer that
            // arrived without hovering. Leaving a parent hides its
            // flyout after the grace, unless the pointer reaches the
            // flyout (or another parent, which swaps) first.
            .on_hover(move |hovered_now, window, cx| {
                if *hovered_now {
                    if let Some(tracker) = &hover_tracker {
                        tracker.entered_parent(index, cx);
                    }
                    match &hover_tracker {
                        Some(tracker) if any_open && !open => {
                            tracker.intent(index, Rc::clone(&hovered), window, cx);
                        }
                        _ => hovered(window, cx),
                    }
                } else if let Some(tracker) = &hover_tracker {
                    tracker.cancel_intent(index, cx);
                    tracker.left_parent(index, window, cx);
                }
            })
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                if let Some(tracker) = &tracker {
                    tracker.cancel_intent(index, cx);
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
