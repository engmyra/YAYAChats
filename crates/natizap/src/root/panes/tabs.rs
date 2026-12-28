//! Each pane's tabs: the chats it holds, the one shown open in the
//! messages' log for that pane, the others waiting to be chosen. A chat
//! picked in the list takes the pane's passing tab; one written in, or
//! opened in a tab on purpose, keeps its tab.

use gpui::prelude::*;
use gpui::{ClickEvent, Context, Div, MouseButton, SharedString, div, px, rgb, svg};
use natizap_chats::ChatRow;
use natizap_layout::{PaneId, Tabs};
use natizap_messages::{DocumentMedia, DocumentTabRequested, OpenChat};
use natizap_protocol::ChatId;
use natizap_ui::theme::Theme;
use natizap_ui::{
    Button, ButtonSize, ButtonVariant, Icon, TAB_PICTURE, TabFace, Tooltip, Tr as _, avatar,
    blur_disc, count_label, tab, tab_row,
};

use super::open_chat;
use super::tab_drag::DraggedTab;
use crate::root::{Place, Root};

/// A document held in a main tab like a chat's: its name and file,
/// and the attachment it came in for the reader's Reply, Forward
/// and Go to message. The chat beside it is where it came from,
/// opened behind the reader so those actions land in it.
#[derive(Debug, Clone)]
pub(in crate::root) struct TabDocument {
    pub(in crate::root) name: String,
    pub(in crate::root) file: std::path::PathBuf,
    pub(in crate::root) media: Option<DocumentMedia>,
}

/// A chat held in a tab: tabs tell chats apart by their address alone, so
/// the same chat never takes two tabs. A document tab is told by its
/// file, and never equals its source chat's tab.
#[derive(Debug, Clone)]
pub(in crate::root) struct TabChat(
    pub(in crate::root) OpenChat,
    pub(in crate::root) Option<TabDocument>,
);

impl PartialEq for TabChat {
    fn eq(&self, other: &Self) -> bool {
        match (&self.1, &other.1) {
            (Some(document), Some(other)) => document.file == other.file,
            (None, None) => self.0.id == other.0.id,
            _ => false,
        }
    }
}

impl Root {
    /// A chat's name may change while its tab waits: the tab shows the
    /// name the list has now, without the chat being reopened.
    pub(in crate::root) fn refresh_tab_titles(&mut self, cx: &mut Context<Self>) {
        let titles: std::collections::HashMap<ChatId, SharedString> = {
            let list = self.chats.read(cx);
            list.rows()
                .iter()
                .chain(list.archived().iter())
                .chain(list.snoozed().iter())
                .chain(list.locked().iter())
                .map(|row| (row.id.clone(), row.title.clone()))
                .collect()
        };
        let mut renamed = false;
        let shown = std::iter::once(&mut self.panes).chain(self.spaces.parked.iter_mut().flatten());
        for panes in shown {
            for tabs in panes.tabs.values_mut() {
                for TabChat(chat, _) in tabs.items_mut() {
                    if let Some(title) = titles.get(&chat.id)
                        && *title != chat.title
                    {
                        chat.title = title.clone();
                        renamed = true;
                    }
                }
            }
        }
        // The conversation header follows too, without reopening the chat.
        self.messages.update(cx, |log, cx| log.retitle(&titles, cx));
        if renamed {
            cx.notify();
        }
    }

    /// `id`'s tabs, none until a chat opens in it.
    pub(in crate::root) fn tabs_mut(&mut self, id: PaneId) -> &mut Tabs<TabChat> {
        self.panes.tabs.entry(id).or_default()
    }

    /// Opens the tab `id` shows in the log, as the chat list knows the
    /// chat now; closes the log's chat when it shows none.
    pub(in crate::root) fn show_tab(&mut self, id: PaneId, cx: &mut Context<Self>) {
        let shown = self
            .panes
            .tabs
            .get(&id)
            .and_then(Tabs::active)
            .map(|tab| (self.fresh(&tab.0, cx), tab.1.clone()));
        let document = shown.as_ref().and_then(|(_, document)| document.clone());
        self.messages.update(cx, |log, cx| match shown {
            Some((chat, _)) => log.open(self.pane(id), chat, cx),
            None => log.close(self.pane(id), cx),
        });
        if let Some(view) = self.panes.views.get(&id).cloned() {
            view.update(cx, |view, cx| match document {
                Some(document) => {
                    view.show_document_in_tab(document.name, document.file, document.media, cx)
                }
                None => view.leave_document_tab(cx),
            });
        }
    }

    /// Opens a document in a main tab of `pane`'s pane, like a
    /// chat's tab: right of the tab showing, kept, the reader
    /// filling the pane. The same file already tabbed shows its
    /// tab. With no source chat to stand behind it, the reader
    /// dialog opens where it was asked instead.
    pub(in crate::root) fn open_document_tab(
        &mut self,
        pane: PaneId,
        request: DocumentTabRequested,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = request.source.clone().or_else(|| {
            self.panes
                .tabs
                .get(&pane)
                .and_then(Tabs::active)
                .map(|tab| tab.0.clone())
        }) else {
            if let Some(view) = self.panes.views.get(&pane).cloned() {
                view.update(cx, |view, cx| {
                    view.open_document_dialog(request.name, request.file, request.media, cx)
                });
            }
            return;
        };
        self.drop_profile(cx);
        self.arrangement.drawer = false;
        self.place = Place::Chats;
        self.focus_pane(pane, cx);
        self.tabs_mut(pane).open(TabChat(
            source,
            Some(TabDocument {
                name: request.name,
                file: request.file,
                media: request.media,
            }),
        ));
        self.show_tab(pane, cx);
        self.light_focused(cx);
        cx.notify();
    }

    /// Closes `pane`'s document tab, as its reader's close asks.
    pub(in crate::root) fn close_document_tab(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        let at = self.panes.tabs.get(&pane).and_then(|tabs| {
            tabs.active()
                .map(|tab| (tabs.active_index(), tab.1.is_some()))
        });
        if let Some((index, true)) = at {
            self.close_tab(pane, index, cx);
        }
    }

    /// `chat` as the list knows it now: its unread count and silence
    /// change while it waits in a tab.
    fn fresh(&self, chat: &OpenChat, cx: &Context<Self>) -> OpenChat {
        let list = self.chats.read(cx);
        list.rows()
            .iter()
            .chain(list.archived().iter())
            .chain(list.snoozed().iter())
            .find(|row| row.id == chat.id)
            .map_or_else(|| chat.clone(), open_chat)
    }

    /// Opens `row`'s chat in a new tab of the focused pane.
    pub(in crate::root) fn open_in_tab(&mut self, row: &ChatRow, cx: &mut Context<Self>) {
        self.drop_profile(cx);
        self.arrangement.drawer = false;
        // The tab bar lives in the chats place; from another place
        // the new tab would open behind it, unseen.
        self.place = Place::Chats;
        // A tab already holding this chat, under either of its
        // addresses, in any pane: show that tab instead of opening
        // a second copy in the focused pane.
        let holding = self.panes.tabs.iter().find_map(|(id, tabs)| {
            tabs.items()
                .iter()
                .position(|TabChat(chat, document)| {
                    document.is_none()
                        && (chat.id == row.id
                            || row.addresses.contains(&chat.id)
                            || chat.addresses.contains(&row.id))
                })
                .map(|index| (*id, index))
        });
        if let Some((id, index)) = holding {
            self.pick_tab(id, index, cx);
            cx.notify();
            return;
        }
        self.history.visit(row.id.clone());
        let focused = self.panes.tree.focused();
        self.tabs_mut(focused).open(TabChat(open_chat(row), None));
        self.show_tab(focused, cx);
        self.light_focused(cx);
        cx.notify();
    }

    /// Shows the tab at `index` of pane `id`, giving the pane the keyboard.
    pub(in crate::root) fn pick_tab(&mut self, id: PaneId, index: usize, cx: &mut Context<Self>) {
        self.focus_pane(id, cx);
        if self.tabs_mut(id).activate(index) {
            self.drop_profile(cx);
            self.show_tab(id, cx);
            self.light_focused(cx);
            cx.notify();
        }
    }

    /// Shows the tab `delta` places along in the focused pane.
    pub(in crate::root) fn step_tab(&mut self, delta: isize, cx: &mut Context<Self>) {
        let focused = self.panes.tree.focused();
        self.tabs_mut(focused).step(delta);
        self.show_tab(focused, cx);
        self.light_focused(cx);
        cx.notify();
    }

    /// Closes the tab at `index` of pane `id`. Its last tab gone, a pane
    /// goes too, its room going to its neighbours; alone, it is left
    /// showing none.
    pub(in crate::root) fn close_tab(&mut self, id: PaneId, index: usize, cx: &mut Context<Self>) {
        self.drop_profile(cx);
        let _ = self.tabs_mut(id).take(index);
        let emptied = self.panes.tabs.get(&id).is_none_or(Tabs::is_empty);
        self.show_tab(id, cx);
        if emptied && self.panes.tree.close(id) {
            self.panes.views.remove(&id);
            self.panes.tabs.remove(&id);
        }
        self.light_focused(cx);
        cx.notify();
    }

    /// Closes every tab holding a chat `matching`, in every pane, and the
    /// panes left with none.
    pub(in crate::root) fn close_chats(
        &mut self,
        matching: impl Fn(&OpenChat) -> bool,
        cx: &mut Context<Self>,
    ) {
        self.spaces.drop_chats(&matching);
        let holding: Vec<(PaneId, usize)> = self
            .panes
            .tabs
            .iter()
            .flat_map(|(id, tabs)| {
                tabs.items()
                    .iter()
                    .enumerate()
                    .filter(|(_, TabChat(chat, _))| matching(chat))
                    .map(|(index, _)| (*id, index))
            })
            .collect();
        // From the right, so the places of those left to close hold.
        for (id, index) in holding.into_iter().rev() {
            self.close_tab(id, index, cx);
        }
    }

    /// The row of `id`'s tabs, while it holds any, ending in a button
    /// opening another: a click shows a tab, a double click keeps a
    /// passing one, a middle click or its button closes it.
    pub(in crate::root) fn tab_bar(
        &self,
        id: PaneId,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let tabs = self.panes.tabs.get(&id).filter(|tabs| !tabs.is_empty())?;
        let unread: Vec<u32> = {
            let list = self.chats.read(cx);
            tabs.items()
                .iter()
                .map(|TabChat(chat, document)| {
                    if document.is_some() {
                        return 0;
                    }
                    list.rows()
                        .iter()
                        .find(|row| row.id == chat.id)
                        .map_or(0, |row| row.unread)
                })
                .collect()
        };
        let pictures: Vec<_> = tabs
            .items()
            .iter()
            .map(|TabChat(chat, _)| {
                self.pictures
                    .update(cx, |pictures, cx| pictures.picture(&chat.id, cx))
            })
            .collect();
        let passing_note = cx.tr("Passing tab: send a message or double click to keep it");
        let mut row = tab_row(format!("tabs-{}", id.0));
        for (index, (TabChat(chat, document), picture)) in
            tabs.items().iter().zip(pictures).enumerate()
        {
            let active = index == tabs.active_index();
            let passing = tabs.passing_index() == Some(index);
            let count = unread[index];
            // A blurred name hides in its tab too, picture and all;
            // opening the chat and hovering it there reveals it.
            let blurred = document.is_none() && self.name_blurred(&chat.id, cx);
            let face = TabFace {
                title: if let Some(document) = document {
                    document.name.clone().into()
                } else if blurred {
                    "••••••".into()
                } else {
                    chat.title.clone()
                },
                badge: (!active && count > 0).then(|| count_label(count).into()),
                active,
                passing,
            };
            let picture = if document.is_some() {
                svg()
                    .path(Icon::File.path())
                    .size(px(TAB_PICTURE))
                    .flex_none()
                    .text_color(rgb(theme.muted))
                    .into_any_element()
            } else if blurred {
                blur_disc(TAB_PICTURE, theme).into_any_element()
            } else {
                avatar(chat.id.as_str(), &chat.title, picture, px(TAB_PICTURE)).into_any_element()
            };
            let close = cx.listener(move |this, (), _, cx| this.close_tab(id, index, cx));
            let dragged = DraggedTab {
                from: id,
                index,
                title: face.title.clone(),
            };
            let shown = tab(
                format!("tab-{}-{index}", id.0),
                face,
                Some(picture),
                move |window, cx| close(&(), window, cx),
                theme,
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    this.tabs_mut(id).keep(index);
                    cx.notify();
                }
                this.pick_tab(id, index, cx);
            }))
            .on_drag(dragged, DraggedTab::chip)
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(move |this, _, _, cx| this.close_tab(id, index, cx)),
            )
            .when(passing, |tab| tab.tooltip(Tooltip::text(passing_note)));
            row = row.child(shown);
        }
        let more = Button::new(SharedString::from(format!("tab-new-{}", id.0)))
            .icon(Icon::Plus)
            .variant(ButtonVariant::Ghost)
            .size(ButtonSize::Small)
            .round()
            .tooltip(cx.tr("New tab (Ctrl+T)"))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.focus_pane(id, cx);
                this.open_switcher(true, window, cx);
            }));
        Some(
            div()
                .flex_none()
                .px_3()
                .pt(px(2.0))
                .flex()
                .items_center()
                .gap_1()
                .child(row.min_w_0())
                .child(more),
        )
    }

    /// Keeps every tab holding `chat`, as a message sent there uses it.
    pub(in crate::root) fn keep_tabs_of(&mut self, chat: &ChatId, cx: &mut Context<Self>) {
        for tabs in self.panes.tabs.values_mut() {
            let held = tabs
                .items()
                .iter()
                .position(|TabChat(open, _)| open.id == *chat || open.addresses.contains(chat));
            if let Some(index) = held {
                tabs.keep(index);
            }
        }
        cx.notify();
    }
}
