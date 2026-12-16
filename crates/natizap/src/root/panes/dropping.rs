//! Chats dragged from the list onto the panes, and panes dragged by their
//! header: let go in a pane, the chat opens there, or the panes swap; on
//! its edge, the chat opens in a pane split off it, or the pane moves
//! there. A chat already on screen moves its pane instead.

use gpui::prelude::*;
use gpui::{Bounds, Context, Div, DragMoveEvent, Pixels, Point, Window, div, px, rgb};
use natizap_chats::{ChatRow, DraggedChat};
use natizap_layout::{Landing, PaneId, Rect};
use natizap_messages::DraggedPane;
use natizap_ui::theme::Theme;

use super::RIM_RADIUS;
use crate::root::Root;

impl Root {
    /// `container`, the chat area, taking chats dragged from the list.
    pub(super) fn taking_chats(container: Div, cx: &mut Context<Self>) -> Div {
        container
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<DraggedChat>, _, cx| {
                    let showing = this.pane_showing(&event.drag(cx).0, cx);
                    this.note_landing(event.bounds, event.event.position, showing, cx);
                }),
            )
            .on_drop(cx.listener(|this, DraggedChat(row), window, cx| {
                if let Some(landing) = this.panes.landing.take() {
                    this.land_chat(row, landing, window, cx);
                }
                cx.notify();
            }))
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<DraggedPane>, _, cx| {
                    let Some(moving) = this.own_pane(event.drag(cx).pane) else {
                        return;
                    };
                    this.note_landing(event.bounds, event.event.position, Some(moving), cx);
                }),
            )
            .on_drop(cx.listener(|this, dragged: &DraggedPane, _, cx| {
                if let Some(landing) = this.panes.landing.take()
                    && let Some(moving) = this.own_pane(dragged.pane)
                {
                    this.move_onto(moving, landing, cx);
                }
                cx.notify();
            }))
            .map(|container| Self::taking_tabs(container, cx))
    }

    /// Notes where a drag at `position`, over the chat area drawn at
    /// `bounds`, would land; nowhere once it leaves the area. `moving` is
    /// the pane dragged, if a pane is.
    pub(super) fn note_landing(
        &mut self,
        bounds: Bounds<Pixels>,
        position: Point<Pixels>,
        moving: Option<PaneId>,
        cx: &mut Context<Self>,
    ) {
        let landing = bounds
            .contains(&position)
            .then(|| {
                let at = position - bounds.origin;
                let area = self.panes.rect();
                let (x, y) = (f32::from(at.x), f32::from(at.y));
                self.panes.tree.landing(x, y, area, moving)
            })
            .flatten();
        if self.panes.landing != landing {
            self.panes.landing = landing;
            cx.notify();
        }
    }

    /// Moves `moving` where it was let go: beside a pane, or in its place.
    fn move_onto(&mut self, moving: PaneId, landing: Landing, cx: &mut Context<Self>) {
        let area = self.panes.rect();
        if let Some(edge) = landing.edge {
            self.panes.tree.move_pane(moving, landing.pane, edge, area);
        } else {
            self.panes.tree.swap(moving, landing.pane);
            self.panes.tree.focus(moving);
        }
        self.after_rearranging(cx);
    }

    /// The pane showing `row`'s chat, if one is.
    fn pane_showing(&self, row: &ChatRow, cx: &Context<Self>) -> Option<PaneId> {
        self.messages
            .read(cx)
            .open_chats()
            .filter(|(_, open)| open.id == row.id)
            .find_map(|(pane, _)| self.own_pane(pane))
    }

    /// Opens `row`'s chat where it was let go.
    fn land_chat(
        &mut self,
        row: &ChatRow,
        landing: Landing,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let area = self.panes.rect();
        match (self.pane_showing(row, cx), landing.edge) {
            (Some(showing), _) => self.move_onto(showing, landing, cx),
            (None, Some(edge)) => {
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
                self.history.visit(row.id.clone());
                self.open_chat(row, cx);
            }
            (None, None) => {
                self.panes.tree.focus(landing.pane);
                self.history.visit(row.id.clone());
                self.open_chat(row, cx);
            }
        }
    }

    /// Tells the list which chat holds the keyboard after the panes moved.
    pub(super) fn after_rearranging(&mut self, cx: &mut Context<Self>) {
        self.drop_profile(cx);
        self.light_focused(cx);
        cx.notify();
    }
}

/// The part of the chat area a drop would fill, shown before it is let go.
pub(super) fn landing_shade(rect: Rect, theme: Theme) -> Div {
    let placed = || {
        div()
            .absolute()
            .left(px(rect.x))
            .top(px(rect.y))
            .w(px(rect.width))
            .h(px(rect.height))
            .rounded(px(RIM_RADIUS))
    };
    div()
        .absolute()
        .inset_0()
        .child(placed().bg(rgb(theme.accent)).opacity(0.14))
        .child(placed().border_2().border_color(rgb(theme.accent)))
}
