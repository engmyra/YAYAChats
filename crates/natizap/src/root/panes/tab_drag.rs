//! Tabs dragged out of their row: let go in another pane, the tab moves
//! there; on a pane's edge, it opens in a pane split off it.

use gpui::prelude::*;
use gpui::{App, Context, Div, DragMoveEvent, Entity, Pixels, Point, SharedString, Window};
use natizap_layout::{Landing, PaneId, Tabs};
use natizap_ui::DragChip;

use crate::root::Root;

/// A tab being dragged out of pane `from`'s row.
#[derive(Debug, Clone)]
pub(in crate::root) struct DraggedTab {
    pub(in crate::root) from: PaneId,
    pub(in crate::root) index: usize,
    pub(in crate::root) title: SharedString,
}

impl DraggedTab {
    /// The chip following the drag, as `on_drag` builds it.
    pub(in crate::root) fn chip(
        &self,
        grip: Point<Pixels>,
        _: &mut Window,
        cx: &mut App,
    ) -> Entity<DragChip> {
        DragChip::new(self.title.clone(), grip, cx)
    }
}

impl Root {
    /// `container`, the chat area, taking tabs dragged out of their row.
    pub(super) fn taking_tabs(container: Div, cx: &mut Context<Self>) -> Div {
        container
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<DraggedTab>, _, cx| {
                    this.note_landing(event.bounds, event.event.position, None, cx);
                }),
            )
            .on_drop(cx.listener(|this, dragged: &DraggedTab, window, cx| {
                if let Some(landing) = this.panes.landing.take() {
                    this.move_tab(dragged, landing, window, cx);
                }
                cx.notify();
            }))
    }

    /// Moves `dragged` where it was let go. A pane's only tab dropped on
    /// that pane, or any tab dropped in the middle of its own pane, stays.
    fn move_tab(
        &mut self,
        dragged: &DraggedTab,
        landing: Landing,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let from = dragged.from;
        let held = self
            .panes
            .tabs
            .get(&from)
            .map_or(0, |tabs| tabs.items().len());
        if landing.pane == from && (landing.edge.is_none() || held < 2) {
            return;
        }
        let target = match landing.edge {
            Some(edge) => {
                let area = self.panes.rect();
                let Some(split) = self.panes.tree.split(landing.pane, edge, area) else {
                    return;
                };
                let view = Self::pane_view(
                    self.pane(split),
                    &self.wiring(),
                    self.shared.spelling.clone(),
                    window,
                    cx,
                );
                self.panes.views.insert(split, view);
                self.offer_plans(cx);
                split
            }
            None => landing.pane,
        };
        let Some(chat) = self.tabs_mut(from).take(dragged.index) else {
            return;
        };
        self.tabs_mut(target).open(chat);
        self.panes.tree.focus(target);
        self.show_tab(target, cx);
        self.show_tab(from, cx);
        if self.panes.tabs.get(&from).is_none_or(Tabs::is_empty) && self.panes.tree.close(from) {
            self.panes.views.remove(&from);
            self.panes.tabs.remove(&from);
            self.panes.tree.focus(target);
        }
        self.after_rearranging(cx);
    }
}
