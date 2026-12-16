//! The panes' shortcuts: splitting, closing and maximizing the focused
//! pane, and moving the keyboard between panes.

use gpui::prelude::*;
use gpui::{Context, Div, Window};
use natizap_layout::Edge;

use crate::keys::{
    CloseTab, FocusPaneDown, FocusPaneLeft, FocusPaneRight, FocusPaneUp, MaximizePane, NewSpace,
    NewTab, NextSpace, NextTab, PreviousSpace, PreviousTab, SplitDown, SplitRight,
};
use crate::root::Root;

impl Root {
    /// Makes `root` answer the panes' shortcuts.
    pub(in crate::root) fn answer_pane_keys(root: Div, cx: &mut Context<Self>) -> Div {
        root.on_action(cx.listener(|root, _: &SplitRight, window, cx| {
            root.split_focused(Edge::Right, window, cx);
        }))
        .on_action(cx.listener(|root, _: &SplitDown, window, cx| {
            root.split_focused(Edge::Bottom, window, cx);
        }))
        .on_action(cx.listener(|root, _: &CloseTab, _, cx| {
            root.close_in(root.focused_pane(), cx);
        }))
        .on_action(cx.listener(|root, _: &NewTab, window, cx| {
            root.open_switcher(true, window, cx);
        }))
        .on_action(cx.listener(|root, _: &NextTab, _, cx| root.step_tab(1, cx)))
        .on_action(cx.listener(|root, _: &NewSpace, window, cx| root.new_space(window, cx)))
        .on_action(cx.listener(|root, _: &NextSpace, _, cx| root.step_space(1, cx)))
        .on_action(cx.listener(|root, _: &PreviousSpace, _, cx| root.step_space(-1, cx)))
        .on_action(cx.listener(|root, _: &PreviousTab, _, cx| root.step_tab(-1, cx)))
        .on_action(cx.listener(|root, _: &MaximizePane, _, cx| {
            root.toggle_maximized(root.focused_pane(), cx);
        }))
        .on_action(cx.listener(|root, _: &FocusPaneLeft, window, cx| {
            root.focus_toward(Edge::Left, window, cx);
        }))
        .on_action(cx.listener(|root, _: &FocusPaneRight, window, cx| {
            root.focus_toward(Edge::Right, window, cx);
        }))
        .on_action(cx.listener(|root, _: &FocusPaneUp, window, cx| {
            root.focus_toward(Edge::Top, window, cx);
        }))
        .on_action(cx.listener(|root, _: &FocusPaneDown, window, cx| {
            root.focus_toward(Edge::Bottom, window, cx);
        }))
    }

    /// Splits an empty pane off the focused one, on its `edge`: the next
    /// chat opened goes there.
    fn split_focused(&mut self, edge: Edge, window: &mut Window, cx: &mut Context<Self>) {
        let (focused, area) = (self.panes.tree.focused(), self.panes.rect());
        let Some(split) = self.panes.tree.split(focused, edge, area) else {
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
        self.after_rearranging(cx);
    }

    /// Gives the keyboard to the pane toward `edge`, if there is one.
    fn focus_toward(&mut self, edge: Edge, window: &mut Window, cx: &mut Context<Self>) {
        let (focused, area) = (self.panes.tree.focused(), self.panes.rect());
        let Some(next) = self.panes.tree.neighbour(focused, edge, area) else {
            return;
        };
        self.focus_pane(next, cx);
        self.keep_keyboard_on_pane(window, cx);
    }
}
