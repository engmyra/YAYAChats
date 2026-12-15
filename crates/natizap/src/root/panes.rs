//! The chat area split into panes, as an editor splits its own: each pane
//! a conversation of its own, the focused one taking what the list and
//! the keyboard open, the gaps between them dragged to resize them.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

use gpui::Focusable as _;
use gpui::prelude::*;
use gpui::{
    Bounds, ClickEvent, Context, Div, DragMoveEvent, Entity, Pixels, Window, canvas, div, px, rgb,
};
use natizap_chats::ChatRow;
use natizap_layout::{Axis, Edge, GutterId, Landing, PaneId, PaneTree, Rect, Tabs};
use natizap_messages::{ConversationView, OpenChat, Pane, Tiling};
use natizap_ui::theme::{ActiveTheme as _, Theme};
use natizap_ui::{HandleState, ResizeAxis, resize_handle};

use super::Root;
use super::home::home;
use dropping::landing_shade;

mod blur;
mod dropping;
mod keeping;
mod keys;
mod spaces;
mod tab_drag;
mod tabs;
mod wiring;

pub(super) use spaces::Spaces;
use tabs::TabChat;
pub(super) use wiring::{Wiring, open_chat};

/// How round a pane's focus rim is.
const RIM_RADIUS: f32 = 14.0;

/// The panes, the conversation each shows, and where they were drawn.
pub(super) struct Panes {
    tree: PaneTree,
    /// A conversation for every pane of the tree, and only those.
    views: BTreeMap<PaneId, Entity<ConversationView>>,
    /// Each pane's tabs; a pane without an entry holds none.
    tabs: BTreeMap<PaneId, Tabs<TabChat>>,
    /// Where the chat area was last drawn, which splits and drags measure.
    area: Rc<Cell<Bounds<Pixels>>>,
    /// The gap between panes being dragged, if one is.
    dragging: Option<GutterId>,
    /// Where the chat being dragged over the panes would land.
    landing: Option<Landing>,
    /// The pane last given the keyboard, so it follows a pane newly
    /// focused; none while it is still to be given, as when the space
    /// shown changes.
    keyboard_at: Option<PaneId>,
    /// The tabs the panes held last run, waiting for the chat list to
    /// load to come back.
    waiting: Vec<(PaneId, Tabs<String>)>,
}

impl Panes {
    /// One pane, showing `first`.
    pub(super) fn new(first: Entity<ConversationView>) -> Self {
        let tree = PaneTree::new();
        Self {
            views: BTreeMap::from([(tree.focused(), first)]),
            tabs: BTreeMap::new(),
            area: Rc::default(),
            dragging: None,
            landing: None,
            keyboard_at: Some(tree.focused()),
            tree,
            waiting: Vec::new(),
        }
    }

    /// Whether the chat area holds more than one pane.
    pub(super) fn is_split(&self) -> bool {
        self.tree.is_split()
    }

    /// The chat area as last drawn, from its corner.
    fn rect(&self) -> Rect {
        let size = self.area.get().size;
        Rect::sized(f32::from(size.width), f32::from(size.height))
    }
}

/// The messages' pane a pane of the tree is.
fn pane(id: PaneId) -> Pane {
    Pane::numbered(id.0)
}

/// A gap between panes being dragged.
#[derive(Debug, Clone)]
struct GutterDrag(GutterId);

impl Root {
    /// The pane holding the keyboard, which the list and the keys open in.
    pub(super) fn focused_pane(&self) -> Pane {
        pane(self.panes.tree.focused())
    }

    /// The conversation holding the keyboard.
    #[expect(
        clippy::expect_used,
        reason = "the panes keep a conversation for every pane of the tree, and the tree never \
                  loses its last pane"
    )]
    pub(super) fn focused_view(&self) -> Entity<ConversationView> {
        let panes = &self.panes;
        panes
            .views
            .get(&panes.tree.focused())
            .or_else(|| panes.views.values().next())
            .cloned()
            .expect("there is always a pane")
    }

    /// Every pane's conversation.
    pub(super) fn pane_views(&self) -> impl Iterator<Item = &Entity<ConversationView>> {
        self.panes.views.values().chain(self.spaces.views())
    }

    /// Every shown pane's conversation with the pane it shows, so what
    /// is told to a conversation can be read from its open chat.
    pub(super) fn numbered_pane_views(&self) -> Vec<(Pane, Entity<ConversationView>)> {
        self.panes
            .views
            .iter()
            .map(|(id, view)| (pane(*id), view.clone()))
            .collect()
    }

    /// Reads `row`'s chat in a pane split off the focused one, or focuses
    /// the pane already showing it; in the focused pane when it shows no
    /// chat, or when there is no room to split.
    pub(super) fn open_beside(
        &mut self,
        row: &ChatRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let showing = self
            .messages
            .read(cx)
            .open_chats()
            .find(|(_, open)| open.id == row.id)
            .map(|(pane, _)| PaneId(pane.number()));
        if let Some(showing) = showing {
            self.focus_pane(showing, cx);
            return;
        }
        let focused = self.panes.tree.focused();
        if self.messages.read(cx).open_chat(pane(focused)).is_some() {
            let area = self.panes.rect();
            let tree = &mut self.panes.tree;
            if let Some(split) = tree
                .split(focused, Edge::Right, area)
                .or_else(|| tree.split(focused, Edge::Bottom, area))
            {
                let view = Self::pane_view(
                    pane(split),
                    &self.wiring(),
                    self.shared.spelling.clone(),
                    window,
                    cx,
                );
                self.panes.views.insert(split, view);
                self.offer_plans(cx);
            }
        }
        self.history.visit(row.id.clone());
        self.open_chat(row, cx);
    }

    /// Closes the tab `pane` shows, and the pane with its last tab.
    pub(super) fn close_in(&mut self, closed: Pane, cx: &mut Context<Self>) {
        let id = PaneId(closed.number());
        let shown = self.panes.tabs.get(&id).map_or(0, Tabs::active_index);
        self.close_tab(id, shown, cx);
    }

    /// Shows `chat` in the focused pane, in its passing tab, and lights it
    /// in the list.
    pub(super) fn show_chat(&mut self, chat: OpenChat, cx: &mut Context<Self>) {
        self.chats.read(cx).open(Some(chat.id.clone()));
        let (id, pane) = (chat.id.clone(), self.focused_pane());
        let focused = self.panes.tree.focused();
        self.tabs_mut(focused).look_at(TabChat(chat.clone()));
        self.messages
            .update(cx, |messages, cx| messages.open(pane, chat, cx));
        self.chat_list
            .update(cx, |list, cx| list.show(Some(&id), cx));
    }

    /// Maximizes `pane`, or gives the other panes their room back.
    pub(super) fn toggle_maximized(&mut self, pane: Pane, cx: &mut Context<Self>) {
        let id = PaneId(pane.number());
        self.panes.tree.toggle_maximized(id);
        self.panes.tree.focus(id);
        self.light_focused(cx);
        cx.notify();
    }

    /// Gives the keyboard to the pane newly focused: to its conversation,
    /// or to the window while it shows no chat. Left where it was, the
    /// keyboard would type into the chat before, or into one no longer
    /// drawn, where no shortcut reaches.
    pub(super) fn keep_keyboard_on_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self.panes.tree.focused();
        if self.panes.keyboard_at == Some(focused) {
            return;
        }
        self.panes.keyboard_at = Some(focused);
        if self.messages.read(cx).open_chat(pane(focused)).is_some() {
            let handle = self.focused_view().focus_handle(cx);
            window.focus(&handle, cx);
        } else {
            window.focus(&self.focus, cx);
        }
    }

    /// Tells each pane's conversation how it sits among the others.
    fn tell_tiling(&self, cx: &mut Context<Self>) {
        let (split, maximized) = (self.panes.is_split(), self.panes.tree.maximized());
        for (id, view) in &self.panes.views {
            let tiling = match (split, maximized) {
                (false, _) => Tiling::Alone,
                (true, Some(big)) if big == *id => Tiling::Maximized,
                (true, _) => Tiling::Tiled,
            };
            view.update(cx, |view, cx| view.set_tiling(tiling, cx));
        }
    }

    /// Gives `id` the keyboard, lighting its chat in the list.
    fn focus_pane(&mut self, id: PaneId, cx: &mut Context<Self>) {
        if self.panes.tree.focused() != id && self.panes.tree.focus(id) {
            self.drop_profile(cx);
            self.light_focused(cx);
            cx.notify();
        }
    }

    /// Lights the focused pane's chat in the list.
    fn light_focused(&self, cx: &mut Context<Self>) {
        let chat = self
            .messages
            .read(cx)
            .open_chat(self.focused_pane())
            .map(|chat| chat.id.clone());
        self.chats.read(cx).open(chat.clone());
        self.chat_list
            .update(cx, |list, cx| list.show(chat.as_ref(), cx));
    }

    /// The panes laid out in the chat area, with the gaps between them.
    pub(super) fn tiled(&self, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        self.tell_tiling(cx);
        let area = Rc::clone(&self.panes.area);
        let measure = canvas(
            move |bounds, window, _| {
                if area.get() != bounds {
                    area.set(bounds);
                    window.refresh();
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .size_full();
        let container = Self::taking_chats(div().size_full().relative().child(measure), cx);
        let rect = self.panes.rect();
        // One pane wears no rim, nor one filling the area: there is no
        // other to tell it from.
        let alone = !self.panes.is_split() || self.panes.tree.maximized().is_some();
        let rimmed = (!alone).then(|| self.panes.tree.focused());
        let mut tiles = Vec::new();
        for tile in self.panes.tree.tiles(rect) {
            if let Some(view) = self.panes.views.get(&tile.pane).cloned() {
                let rim = rimmed == Some(tile.pane);
                tiles.push(self.tile(tile.pane, view, tile.rect, rim, theme, cx));
            }
        }
        let gutters = self
            .panes
            .tree
            .gutters(rect)
            .into_iter()
            .enumerate()
            .map(|(index, gutter)| self.gutter(index, gutter, theme, cx))
            .collect::<Vec<_>>();
        container
            .children(tiles)
            .children(gutters)
            .children(
                self.panes
                    .landing
                    .map(|landing| landing_shade(landing.rect, theme)),
            )
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<GutterDrag>, _, cx| {
                    let GutterDrag(gutter) = event.drag(cx).clone();
                    let at = event.event.position - event.bounds.origin;
                    let axis = this
                        .panes
                        .tree
                        .gutters(this.panes.rect())
                        .into_iter()
                        .find(|known| known.id == gutter)
                        .map(|known| known.axis);
                    let to = match axis {
                        Some(Axis::Across) => f32::from(at.x),
                        Some(Axis::Down) => f32::from(at.y),
                        None => return,
                    };
                    let area = this.panes.rect();
                    this.panes.tree.drag_gutter(&gutter, to, area);
                    this.panes.dragging = Some(gutter);
                    cx.notify();
                }),
            )
            .on_drop(cx.listener(|this, _: &GutterDrag, _, cx| {
                this.panes.dragging = None;
                cx.notify();
            }))
    }

    /// One pane, `view`, at `rect`: a click in it gives it the keyboard,
    /// and the focused one wears a rim.
    fn tile(
        &self,
        id: PaneId,
        view: Entity<ConversationView>,
        rect: Rect,
        focused: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        // No chat open shows the empty state, unless the pane holds
        // a window over it (the all-chats media browser the rail's
        // media and star buttons open): that must show either way.
        let empty =
            self.messages.read(cx).open_chat(pane(id)).is_none() && !view.read(cx).has_overlay();
        let shown = div().flex_1().min_h_0();
        let shown = if empty {
            shown.child(home(self.place, theme, cx))
        } else {
            shown.child(view)
        };
        div()
            .absolute()
            .left(px(rect.x))
            .top(px(rect.y))
            .w(px(rect.width))
            .h(px(rect.height))
            .overflow_hidden()
            .flex()
            .flex_col()
            .capture_any_mouse_down(cx.listener(move |this, _, _, cx| this.focus_pane(id, cx)))
            .children(self.tab_bar(id, theme, cx))
            .child(shown)
            .when(focused, |tile| {
                tile.child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(px(RIM_RADIUS))
                        .border_2()
                        .border_color(rgb(theme.accent)),
                )
            })
    }

    /// The gap between two panes, which resizes them when dragged and
    /// evens out its row or column when double clicked.
    fn gutter(
        &self,
        index: usize,
        gutter: natizap_layout::Gutter,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let state = if self.panes.dragging.as_ref() == Some(&gutter.id) {
            HandleState::Dragged
        } else {
            HandleState::Idle
        };
        let axis = match gutter.axis {
            Axis::Across => ResizeAxis::Across,
            Axis::Down => ResizeAxis::Along,
        };
        let id = gutter.id.clone();
        div()
            .absolute()
            .left(px(gutter.rect.x))
            .top(px(gutter.rect.y))
            .w(px(gutter.rect.width))
            .h(px(gutter.rect.height))
            .child(
                resize_handle(
                    format!("pane-gutter-{index}"),
                    GutterDrag(gutter.id),
                    axis,
                    state,
                    theme,
                )
                .size_full()
                .on_click(cx.listener(move |this, click: &ClickEvent, _, cx| {
                    if click.click_count() == 2 {
                        this.panes.tree.even(&id);
                        cx.notify();
                    }
                })),
            )
    }
}
