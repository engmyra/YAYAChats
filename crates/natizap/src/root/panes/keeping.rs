//! The spaces kept between runs: laid out again as the last run left
//! them, their panes taking their tabs again once the chat list has
//! loaded.

use std::collections::BTreeMap;
use std::rc::Rc;

use gpui::{Context, Entity, Window};
use natizap_chats::ChatList;
use natizap_layout::{KeptSpace, KeptSpaces, Layout, PaneId, PaneTree, Tabs};
use natizap_messages::{MessageSent, Pane};
use natizap_spelling::Spelling;

use super::{Panes, Spaces, TabChat, Wiring, claim_pane_base, open_chat};
use crate::root::Root;

impl Root {
    /// The spaces the last run left in `layout`, the one shown and the
    /// rest, each pane with a conversation of its own and its tabs coming
    /// back once the list loads; one space of one pane when it left none.
    /// Tabs are kept from then on as messages are sent in them.
    pub(in crate::root) fn kept_spaces(
        layout: &Entity<Layout>,
        wiring: &Wiring,
        spelling: &Entity<Spelling>,
        fresh: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Panes, Spaces) {
        cx.observe(&wiring.chats, |root, _, cx| root.open_kept_chats(cx))
            .detach();
        // A chat written in keeps its tab.
        cx.subscribe(&wiring.messages, |root, _, sent: &MessageSent, cx| {
            root.keep_tabs_of(&sent.chat, cx);
        })
        .detach();
        // A window opened again finds the list loaded, with nothing new
        // to tell.
        cx.defer_in(window, |root, _, cx| root.open_kept_chats(cx));
        // Off (the default), the app starts with no chat open: the
        // kept tabs stay in the file, untouched, for if it is turned on.
        // A fresh window (a chat's own) likewise leaves them alone.
        let base = claim_pane_base();
        let kept = (!fresh && layout.read(cx).open_last_chat())
            .then(|| layout.read(cx).spaces().cloned())
            .flatten();
        let Some(kept) = kept else {
            let first = Self::pane_view(Pane::numbered(base), wiring, spelling.clone(), window, cx);
            return (Panes::new(first, base), Spaces::default());
        };
        let mut parked: Vec<Option<Panes>> = kept
            .spaces
            .into_iter()
            .map(|space| Some(Self::kept_space(space, base, wiring, spelling, window, cx)))
            .collect();
        let shown = parked
            .get_mut(kept.shown)
            .and_then(Option::take)
            .unwrap_or_else(|| {
                let first =
                    Self::pane_view(Pane::numbered(base), wiring, spelling.clone(), window, cx);
                Panes::new(first, base)
            });
        if parked.len() < 2 {
            parked.clear();
        }
        let spaces = Spaces {
            shown: if parked.is_empty() { 0 } else { kept.shown },
            parked,
        };
        (shown, spaces)
    }

    /// `space`'s panes, their tabs waiting for the chat list.
    fn kept_space(
        space: KeptSpace,
        base: u32,
        wiring: &Wiring,
        spelling: &Entity<Spelling>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Panes {
        let views: BTreeMap<_, _> = space
            .tree
            .panes()
            .into_iter()
            .map(|id| {
                let view = Self::pane_view(
                    Pane::numbered(base + id.0),
                    wiring,
                    spelling.clone(),
                    window,
                    cx,
                );
                (id, view)
            })
            .collect();
        Panes {
            base,
            keyboard_at: Some(space.tree.focused()),
            tree: space.tree,
            views,
            tabs: BTreeMap::new(),
            area: Rc::default(),
            dragging: None,
            landing: None,
            waiting: space.tabs,
        }
    }

    /// Gives every space's panes the tabs they held last run, once the
    /// list holds their chats, opening those of the space shown; chats
    /// gone or locked since are left out.
    pub(in crate::root) fn open_kept_chats(&mut self, cx: &mut Context<Self>) {
        let list = self.chats.read(cx);
        if list.rows().is_empty() {
            return;
        }
        let waited = !self.panes.waiting.is_empty();
        let all = std::iter::once(&mut self.panes).chain(self.spaces.parked.iter_mut().flatten());
        for panes in all {
            for (id, tabs) in std::mem::take(&mut panes.waiting) {
                let tabs = found_tabs(list, &tabs);
                if !tabs.is_empty() {
                    panes.tabs.insert(id, tabs);
                }
            }
        }
        if waited {
            for id in self.panes.tree.panes() {
                self.show_tab(id, cx);
            }
            self.light_focused(cx);
            cx.notify();
        }
    }

    /// Keeps the spaces, their panes and tabs as they are now, for the
    /// next run: not while a gap between panes is dragged, nor before the
    /// tabs of the last run are back.
    pub(in crate::root) fn remember_panes(&self, cx: &mut Context<Self>) {
        // A chat's own window never overwrites the main window's
        // kept spaces with its one pane.
        if self.chat_only.is_some() {
            return;
        }
        let waiting = std::iter::once(&self.panes)
            .chain(self.spaces.parked.iter().flatten())
            .any(|panes| !panes.waiting.is_empty());
        if self.panes.dragging.is_some() || waiting {
            return;
        }
        // Starting with no chat open must not erase the kept tabs:
        // only a run that opened a chat replaces them.
        let any_tabs = std::iter::once(&self.panes)
            .chain(self.spaces.parked.iter().flatten())
            .any(|panes| panes.tabs.values().any(|tabs| !tabs.is_empty()));
        if !any_tabs && !self.shared.layout.read(cx).open_last_chat() {
            return;
        }
        let spaces = if self.spaces.parked.is_empty() {
            vec![kept(&self.panes)]
        } else {
            self.spaces
                .parked
                .iter()
                .map(|parked| kept(parked.as_ref().unwrap_or(&self.panes)))
                .collect()
        };
        let spaces = KeptSpaces {
            spaces,
            shown: self.spaces.shown,
        };
        self.shared
            .layout
            .update(cx, |layout, cx| layout.keep_spaces(spaces, cx));
    }
}

/// `panes` as kept: their tree, and each pane's tabs by address.
fn kept(panes: &Panes) -> KeptSpace {
    let tree: PaneTree = panes.tree.clone();
    let tabs = panes
        .tabs
        .iter()
        .filter(|(_, tabs)| !tabs.is_empty())
        .map(|(id, tabs)| {
            let chats = tabs
                .items()
                .iter()
                .filter(|TabChat(_, document)| document.is_none())
                .map(|TabChat(chat, _)| chat.id.as_str().to_owned())
                .collect();
            let kept = Tabs::from_items(chats, tabs.active_index());
            (*id, kept.passing_at(tabs.passing_index()))
        })
        .collect::<Vec<(PaneId, Tabs<String>)>>();
    KeptSpace { tree, tabs }
}

/// The chats of `kept` the list still holds and that are not locked,
/// the one shown still shown, or the nearest left of it, and the passing
/// one still passing.
fn found_tabs(list: &ChatList, kept: &Tabs<String>) -> Tabs<TabChat> {
    let locked = list.locked_addresses();
    let (mut active, mut passing) = (0, None);
    let mut found = Vec::new();
    for (index, address) in kept.items().iter().enumerate() {
        let row = list
            .rows()
            .iter()
            .chain(list.archived().iter())
            .find(|row| row.id.as_str() == address && !locked.contains(&row.id));
        if let Some(row) = row {
            if index <= kept.active_index() {
                active = found.len();
            }
            if kept.passing_index() == Some(index) {
                passing = Some(found.len());
            }
            found.push(TabChat(open_chat(row), None));
        }
    }
    Tabs::from_items(found, active).passing_at(passing)
}
