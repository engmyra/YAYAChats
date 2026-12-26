//! Spaces: whole arrangements of panes and their tabs, one shown at a
//! time, as an editor keeps workspaces; the others wait, parked, with
//! their chats closed in the messages' log.

use std::collections::BTreeSet;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{Context, Div, Entity, MouseButton, Window, div};
use natizap_layout::{PaneId, Tabs};
use natizap_messages::{ConversationView, OpenChat, Pane};
use natizap_protocol::ChatId;
use natizap_ui::theme::Theme;
use natizap_ui::{TabFace, Tr as _, count_label, fill, tab, tab_row};

use super::{Panes, TabChat};
use crate::root::Root;

/// The spaces not shown, each in its place, with an empty slot where the
/// one shown, `Root::panes`, sits.
#[derive(Default)]
pub(in crate::root) struct Spaces {
    pub(super) parked: Vec<Option<Panes>>,
    pub(super) shown: usize,
}

impl Spaces {
    /// The conversations of the spaces not shown.
    pub(in crate::root) fn views(&self) -> impl Iterator<Item = &Entity<ConversationView>> {
        self.parked
            .iter()
            .flatten()
            .flat_map(|panes| panes.views.values())
    }

    /// Adds the chats held in the tabs of the spaces not shown to
    /// `chats`.
    pub(in crate::root) fn tab_chats(&self, chats: &mut BTreeSet<ChatId>) {
        for panes in self.parked.iter().flatten() {
            panes.tab_chats(chats);
        }
    }

    /// How many chats the spaces not shown hold in their tabs.
    pub(in crate::root) fn held_count(&self) -> usize {
        self.parked
            .iter()
            .flatten()
            .map(|panes| panes.held_count())
            .sum()
    }

    /// How many spaces there are, counting the one shown.
    fn count(&self) -> usize {
        self.parked.len().max(1)
    }

    /// Takes the tabs holding a chat `matching` out of the spaces not
    /// shown, and the panes left with none.
    pub(in crate::root) fn drop_chats(&mut self, matching: &impl Fn(&OpenChat) -> bool) {
        for panes in self.parked.iter_mut().flatten() {
            let emptied: Vec<PaneId> = panes
                .tabs
                .iter_mut()
                .filter_map(|(id, tabs)| {
                    while let Some(at) = tabs
                        .items()
                        .iter()
                        .position(|TabChat(chat, _)| matching(chat))
                    {
                        let _ = tabs.take(at);
                    }
                    tabs.is_empty().then_some(*id)
                })
                .collect();
            for id in emptied {
                if panes.tree.close(id) {
                    panes.views.remove(&id);
                    panes.tabs.remove(&id);
                }
            }
        }
    }
}

impl Root {
    /// Opens a new space holding one empty pane, and shows it.
    pub(in crate::root) fn new_space(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let first = Self::pane_view(
            Pane::numbered(self.panes.base),
            &self.wiring(),
            self.shared.spelling.clone(),
            window,
            cx,
        );
        if self.spaces.parked.is_empty() {
            self.spaces.parked.push(None);
        }
        self.spaces
            .parked
            .push(Some(Panes::new(first, self.panes.base)));
        self.offer_plans(cx);
        self.show_space(self.spaces.parked.len() - 1, cx);
    }

    /// Shows the space at `index`: the chats of the one shown close in the
    /// log, and those of the space at `index` open again.
    pub(in crate::root) fn show_space(&mut self, index: usize, cx: &mut Context<Self>) {
        let shown = self.spaces.shown;
        if index == shown {
            return;
        }
        let Some(mut incoming) = self.spaces.parked.get_mut(index).and_then(Option::take) else {
            return;
        };
        for id in self.panes.tree.panes() {
            self.messages
                .update(cx, |log, cx| log.close(self.pane(id), cx));
        }
        incoming.area = Rc::clone(&self.panes.area);
        let outgoing = std::mem::replace(&mut self.panes, incoming);
        self.spaces.parked[shown] = Some(outgoing);
        self.spaces.shown = index;
        self.drop_profile(cx);
        for id in self.panes.tree.panes() {
            self.show_tab(id, cx);
        }
        self.light_focused(cx);
        // Given on the next frame, once the space's panes are drawn:
        // focused here, amid the shortcut that switched, the keyboard went
        // nowhere and no shortcut reached the window until a click.
        self.panes.keyboard_at = None;
        cx.notify();
    }

    /// Shows the space `delta` places along, wrapping round the ends.
    pub(in crate::root) fn step_space(&mut self, delta: isize, cx: &mut Context<Self>) {
        let mut tabs = Tabs::from_items((0..self.spaces.count()).collect(), self.spaces.shown);
        tabs.step(delta);
        self.show_space(tabs.active_index(), cx);
    }

    /// Closes the space at `index`, and its panes; the last one stays.
    pub(in crate::root) fn close_space(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.spaces.count() < 2 || index >= self.spaces.count() {
            return;
        }
        if index == self.spaces.shown {
            let neighbour = if index + 1 < self.spaces.count() {
                index + 1
            } else {
                index - 1
            };
            self.show_space(neighbour, cx);
        }
        let _ = self.spaces.parked.remove(index);
        if index < self.spaces.shown {
            self.spaces.shown -= 1;
        }
        if self.spaces.parked.len() == 1 {
            self.spaces.parked.clear();
            self.spaces.shown = 0;
        }
        cx.notify();
    }

    /// How many of the chats held in `panes`' tabs have unread messages.
    fn unread_in(&self, panes: &Panes, cx: &Context<Self>) -> u32 {
        let list = self.chats.read(cx);
        let held = panes.tabs.values().flat_map(Tabs::items);
        let unread = held.filter(|TabChat(chat, document)| {
            document.is_none()
                && list
                    .rows()
                    .iter()
                    .any(|row| row.id == chat.id && row.unread > 0)
        });
        u32::try_from(unread.count()).unwrap_or(u32::MAX)
    }

    /// The row of spaces, for the title strip, while there is more than
    /// one: a click shows a space, a middle click or its button closes it.
    pub(in crate::root) fn space_row(&self, theme: Theme, cx: &mut Context<Self>) -> Option<Div> {
        if self.spaces.count() < 2 {
            return None;
        }
        let row = self.spaces.parked.iter().enumerate().fold(
            tab_row("spaces"),
            |row, (index, parked)| {
                let active = index == self.spaces.shown;
                let unread = parked.as_ref().map_or(0, |panes| self.unread_in(panes, cx));
                let face = TabFace {
                    title: fill(cx.tr("Space {n}"), &[("n", &(index + 1).to_string())]).into(),
                    badge: (unread > 0).then(|| count_label(unread).into()),
                    active,
                    passing: false,
                };
                let close = cx.listener(move |this, (), _, cx| this.close_space(index, cx));
                row.child(
                    tab(
                        format!("space-{index}"),
                        face,
                        None,
                        move |window, cx| close(&(), window, cx),
                        theme,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.show_space(index, cx)))
                    .on_mouse_up(
                        MouseButton::Middle,
                        cx.listener(move |this, _, _, cx| this.close_space(index, cx)),
                    ),
                )
            },
        );
        Some(div().flex_none().ml_3().child(row))
    }
}
