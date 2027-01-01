//! The chat area split into panes, as an editor splits its own: each pane
//! a conversation of its own, the focused one taking what the list and
//! the keyboard open, the gaps between them dragged to resize them.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use gpui::Focusable as _;
use gpui::prelude::*;
use gpui::{
    App, Bounds, ClickEvent, Context, Div, DragMoveEvent, Entity, MouseButton, MouseDownEvent,
    Pixels, Window, canvas, div, px, rgb, svg,
};
use natizap_chats::ChatRow;
use natizap_layout::{Axis, Edge, GutterId, Landing, PaneId, PaneTree, Rect, Tabs};
use natizap_messages::{ConversationView, MessageLog, OpenChat, Pane, Tiling};
use natizap_protocol::ChatId;
use natizap_ui::theme::{ActiveTheme as _, Theme};
use natizap_ui::{HandleState, Icon, ResizeAxis, resize_handle};

use super::home::home;
use super::{Place, Root};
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
    /// This window's pane numbers in the shared message log start
    /// here: every window's tree numbers its panes from zero, but
    /// the log is one for all windows, so a chat window opening
    /// its pane 0 must not take over the main window's pane 0.
    base: u32,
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
    pub(super) fn new(first: Entity<ConversationView>, base: u32) -> Self {
        let tree = PaneTree::new();
        Self {
            base,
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

    /// Adds the different chats this window has open, in its panes and in
    /// their tabs, to `chats`.
    pub(super) fn open_chats(
        &self,
        log: &Entity<MessageLog>,
        cx: &App,
        chats: &mut BTreeSet<ChatId>,
    ) {
        for id in self.views.keys() {
            if let Some(open) = log.read(cx).open_chat(Pane::numbered(self.base + id.0)) {
                chats.insert(open.id.clone());
            }
        }
        self.tab_chats(chats);
    }

    /// Adds the chats held in this window's tabs to `chats`: all a parked
    /// space can be counted by, as its panes share the shown space's pane
    /// numbers and its chats are closed in the log.
    pub(super) fn tab_chats(&self, chats: &mut BTreeSet<ChatId>) {
        for tabs in self.tabs.values() {
            for tab in tabs.items() {
                chats.insert(tab.0.id.clone());
            }
        }
    }

    /// How many chats this window holds in tabs, counting a chat
    /// held twice (two panes, or a tab and a split) twice, and the
    /// tabs still waiting to come back from last run. The distinct
    /// count alone missed those: two panes of one chat, or restored
    /// tabs not yet reopened, closed without the warning.
    pub(super) fn held_count(&self) -> usize {
        let tabs: usize = self.tabs.values().map(|tabs| tabs.items().len()).sum();
        let waiting: usize = self
            .waiting
            .iter()
            .map(|(_, tabs)| tabs.items().len())
            .sum();
        tabs + waiting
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

/// Pane numbers handed to each window, in blocks: a window's tree
/// numbers from zero and never reaches the next block.
static NEXT_PANE_BASE: AtomicU32 = AtomicU32::new(0);

/// The block of pane numbers a new window takes in the shared log.
pub(super) fn claim_pane_base() -> u32 {
    NEXT_PANE_BASE.fetch_add(1024, Ordering::Relaxed)
}

/// A gap between panes being dragged.
#[derive(Debug, Clone)]
struct GutterDrag(GutterId);

impl Root {
    /// The pane holding the keyboard, which the list and the keys open in.
    /// The messages' pane a pane of this window's tree is.
    pub(super) fn pane(&self, id: PaneId) -> Pane {
        Pane::numbered(self.panes.base + id.0)
    }

    /// This window's tree pane a messages' pane is, when it is one
    /// of this window's and not another window's.
    pub(super) fn own_pane(&self, pane: Pane) -> Option<PaneId> {
        let id = PaneId(pane.number().checked_sub(self.panes.base)?);
        self.panes.tree.panes().contains(&id).then_some(id)
    }

    /// The pane holding the keyboard, which the list and the keys open in.
    pub(super) fn focused_pane(&self) -> Pane {
        self.pane(self.panes.tree.focused())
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
            .map(|(id, view)| (self.pane(*id), view.clone()))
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
            .filter(|(_, open)| {
                open.id == row.id
                    || row.addresses.contains(&open.id)
                    || open.addresses.contains(&row.id)
            })
            .find_map(|(pane, _)| self.own_pane(pane));
        if let Some(showing) = showing {
            self.focus_pane(showing, cx);
            return;
        }
        let focused = self.panes.tree.focused();
        if self
            .messages
            .read(cx)
            .open_chat(self.pane(focused))
            .is_some()
        {
            let area = self.panes.rect();
            // Split the focused pane first; when it is too small for
            // two, split the largest other pane instead, so four
            // chats reach a two-by-two grid on an ordinary window
            // instead of the fourth replacing the focused chat.
            let mut candidates = vec![focused];
            let mut others: Vec<_> = self
                .panes
                .tree
                .tiles(area)
                .into_iter()
                .filter(|tile| tile.pane != focused)
                .collect();
            others.sort_by(|a, b| {
                (b.rect.width * b.rect.height).total_cmp(&(a.rect.width * a.rect.height))
            });
            candidates.extend(others.into_iter().map(|tile| tile.pane));
            let tree = &mut self.panes.tree;
            let split = candidates.iter().find_map(|candidate| {
                tree.split(*candidate, Edge::Right, area)
                    .or_else(|| tree.split(*candidate, Edge::Bottom, area))
            });
            if let Some(split) = split {
                let view = Self::pane_view(
                    self.pane(split),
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
        self.place = Place::Chats;
        self.open_chat(row, cx);
        // Splitting changed this view's own tree: without its own
        // notify the new pane is not drawn until something else
        // redraws the window, so Open beside looked dead.
        cx.notify();
    }

    /// Closes the tab `pane` shows, and the pane with its last tab.
    pub(super) fn close_in(&mut self, closed: Pane, cx: &mut Context<Self>) {
        let Some(id) = self.own_pane(closed) else {
            return;
        };
        let shown = self.panes.tabs.get(&id).map_or(0, Tabs::active_index);
        self.close_tab(id, shown, cx);
    }

    /// Shows `chat` in the focused pane, in its passing tab, and lights it
    /// in the list.
    pub(super) fn show_chat(&mut self, chat: OpenChat, cx: &mut Context<Self>) {
        let focused = self.panes.tree.focused();
        self.show_chat_in(focused, chat, cx);
    }

    /// Shows `chat` in pane `id`, in its passing tab, and lights
    /// it in the list: returning to a recording's chat (fix419)
    /// lands in the pane the recording was left in, focused or
    /// not.
    pub(super) fn show_chat_in(&mut self, id: PaneId, chat: OpenChat, cx: &mut Context<Self>) {
        self.chats.read(cx).open(Some(chat.id.clone()));
        let (chat_id, pane) = (chat.id.clone(), self.pane(id));
        self.focus_pane(id, cx);
        self.tabs_mut(id).look_at(TabChat(chat.clone(), None));
        // A chat shown over a document's tab leaves the reader:
        // the document tab stays, showing it again reopens it.
        if let Some(view) = self.panes.views.get(&id).cloned() {
            view.update(cx, |view, cx| view.leave_document_tab(cx));
        }
        self.messages
            .update(cx, |messages, cx| messages.open(pane, chat, cx));
        self.chat_list
            .update(cx, |list, cx| list.show(Some(&chat_id), cx));
    }

    /// Maximizes `pane`, or gives the other panes their room back.
    pub(super) fn toggle_maximized(&mut self, pane: Pane, cx: &mut Context<Self>) {
        let Some(id) = self.own_pane(pane) else {
            return;
        };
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
        if self
            .messages
            .read(cx)
            .open_chat(self.pane(focused))
            .is_some()
        {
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
    pub(super) fn light_focused(&self, cx: &mut Context<Self>) {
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
        let empty = self.messages.read(cx).open_chat(self.pane(id)).is_none()
            && !view.read(cx).has_overlay();
        let shown = div().flex_1().min_h_0();
        let shown = if empty {
            shown.child(home(self.place, theme, cx))
        } else {
            shown.child(view.clone())
        };
        // fix586: the backup pill rides in this audio row,
        // right of the audio controls, in the focused pane
        // (the real focused pane, not the rim: a single pane
        // wears no rim, which is why fix582's pill never
        // showed). Narrow pane: it wraps under the audio
        // instead of covering it. With no audio row the pill
        // floats on the main window instead (layout.rs), so
        // it stays visible from every place.
        let voice = self.voice_bar(&view, theme, cx);
        let backup = (voice.is_some() && id == self.panes.tree.focused())
            .then(|| self.backup_pill(cx))
            .flatten();
        let top_row = voice.map(|voice| {
            div()
                .flex_none()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(voice)
                .children(backup)
        });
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
            .children(top_row)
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

    /// The playing voice note's bar, top-left above the tabs: it
    /// stays while the note plays, whichever chat the pane shows
    /// now, with play/pause, a seek track, speed, next and stop.
    fn voice_bar(
        &self,
        view: &Entity<ConversationView>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let bar = view.read(cx).voice_bar()?;
        let clock = |time: std::time::Duration| {
            format!("{}:{:02}", time.as_secs() / 60, time.as_secs() % 60)
        };
        let time = match bar.duration {
            Some(total) => format!("{} / {}", clock(bar.position), clock(total)),
            None => clock(bar.position),
        };
        let title = bar.from.clone().unwrap_or_else(|| "Voice message".into());
        let button = |id: &'static str, icon: Icon| {
            div()
                .id(id)
                .size(px(26.0))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .cursor_pointer()
                .hover(|button| button.bg(rgb(theme.raised)))
                .child(
                    svg()
                        .path(icon.path())
                        .size(px(13.0))
                        .text_color(rgb(theme.text)),
                )
        };
        let bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::default();
        let measure = Rc::clone(&bounds);
        let seek_view = view.clone();
        let track = div()
            .id("voice-bar-track")
            .w(px(180.0))
            .h(px(14.0))
            .flex_none()
            .relative()
            .flex()
            .items_center()
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, move |event: &MouseDownEvent, _, cx| {
                if let Some(area) = bounds.get() {
                    let fraction =
                        f32::from(event.position.x - area.origin.x) / f32::from(area.size.width);
                    seek_view.update(cx, |view, cx| view.voice_bar_seek(fraction, cx));
                }
                cx.stop_propagation();
            })
            .child(
                canvas(move |area, _, _| measure.set(Some(area)), |_, (), _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(
                div()
                    .w_full()
                    .h(px(4.0))
                    .rounded_full()
                    .bg(rgb(theme.muted).opacity(0.35))
                    .child(
                        div()
                            .h_full()
                            .w(px(180.0 * bar.progress.clamp(0.0, 1.0)))
                            .rounded_full()
                            .bg(rgb(theme.accent)),
                    ),
            );
        let toggle_view = view.clone();
        let speed_view = view.clone();
        let next_view = view.clone();
        let stop_view = view.clone();
        Some(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .py(px(2.0))
                .child(
                    button(
                        "voice-bar-toggle",
                        if bar.playing { Icon::Pause } else { Icon::Play },
                    )
                    .bg(rgb(theme.accent))
                    .on_click(move |_, _, cx| {
                        toggle_view.update(cx, |view, cx| view.voice_bar_toggle(cx));
                    }),
                )
                .child(
                    div()
                        .max_w(px(180.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(12.5))
                        .text_color(rgb(theme.text))
                        .child(title),
                )
                .child(track)
                .child(
                    div()
                        .flex_none()
                        .text_size(px(11.5))
                        .text_color(rgb(theme.muted))
                        .child(if bar.loading {
                            "Loading…".to_owned()
                        } else {
                            time
                        }),
                )
                .child(
                    div()
                        .id("voice-bar-speed")
                        .flex_none()
                        .px_1p5()
                        .py_0p5()
                        .rounded_full()
                        .text_size(px(11.5))
                        .text_color(rgb(theme.muted))
                        .cursor_pointer()
                        .hover(|pill| pill.bg(rgb(theme.raised)))
                        .on_click(move |_, _, cx| {
                            speed_view.update(cx, |view, cx| view.voice_bar_speed(cx));
                        })
                        .child(bar.speed),
                )
                .when(bar.has_next, |row| {
                    row.child(button("voice-bar-next", Icon::ChevronRight).on_click(
                        move |_, _, cx| {
                            next_view.update(cx, |view, cx| view.voice_bar_next(cx));
                        },
                    ))
                })
                .child(
                    button("voice-bar-stop", Icon::Close).on_click(move |_, _, cx| {
                        stop_view.update(cx, |view, cx| view.voice_bar_stop(cx));
                    }),
                ),
        )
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
