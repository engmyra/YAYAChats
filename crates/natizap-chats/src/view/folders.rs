//! Which chats the list shows: the rest or the archive. A locked
//! chat stays in whichever of them it belongs in, its preview
//! hidden, until the app lock's password opens it for the session.

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{Context, Div, EventEmitter, FontWeight, Stateful, div, px, rgb, svg};
use natizap_protocol::ChatId;
use natizap_ui::theme::{ActiveTheme as _, Theme};
use natizap_ui::{Button, ButtonVariant, Icon, Tr as _};

use super::{AVATAR_SIZE, ChatListView};
use crate::list::{ChatList, ChatRow};

/// The chats the list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Folder {
    Chats,
    Archive,
    /// The chats snoozed on this computer, until they wake.
    Snoozed,
}

impl Folder {
    pub(super) fn rows(self, list: &ChatList) -> &Arc<[ChatRow]> {
        match self {
            Self::Chats => list.rows(),
            Self::Archive => list.archived(),
            Self::Snoozed => list.snoozed(),
        }
    }
}

/// The user asked to open a locked chat: the app asks for the
/// password, then calls [`ChatListView::unlock_chat`] with this row.
/// A wrong password or giving up leaves the chat locked in the list.
#[derive(Debug, Clone)]
pub struct LockedChatRequested(pub ChatRow);

impl EventEmitter<LockedChatRequested> for ChatListView {}

impl ChatListView {
    /// Whether natizap has an app lock, which chats can be locked behind.
    pub fn set_lock_available(&mut self, available: bool, cx: &mut Context<Self>) {
        if self.lock_available != available {
            self.lock_available = available;
            if !available {
                self.unlocked.clear();
            }
            cx.notify();
        }
    }

    /// Shows the archived chats, as the rail's archive button asks.
    pub fn show_archive(&mut self, cx: &mut Context<Self>) {
        self.folder = Folder::Archive;
        cx.notify();
    }

    /// Whether the archived chats show.
    pub fn archive_shown(&self) -> bool {
        self.folder == Folder::Archive
    }

    /// Shows the rest of the chats, leaving any folder.
    pub fn show_chats(&mut self, cx: &mut Context<Self>) {
        if self.folder != Folder::Chats {
            self.folder = Folder::Chats;
            cx.notify();
        }
    }

    /// Whether `row` is locked and not yet opened with the password
    /// this session: its preview hides and opening it asks first.
    pub(super) fn locked_shut(&self, row: &ChatRow) -> bool {
        row.locked
            && !row
                .addresses
                .iter()
                .chain([&row.id])
                .any(|address| self.unlocked.contains(address))
    }

    /// Whether the chat going by `chat` is locked and shut.
    pub(super) fn locked_shut_id(&self, chat: &ChatId, cx: &gpui::App) -> bool {
        let list = self.list.read(cx);
        list.locked()
            .iter()
            .find(|row| row.id == *chat || row.addresses.contains(chat))
            .is_some_and(|row| self.locked_shut(row))
    }

    /// Opens locked `row` for this session, the password having
    /// been typed: its preview shows and it opens as any chat does,
    /// until natizap locks or the session ends.
    pub fn unlock_chat(&mut self, row: ChatRow, cx: &mut Context<Self>) {
        self.unlocked.extend(row.addresses.iter().cloned());
        self.unlocked.insert(row.id.clone());
        self.select(row, cx);
    }

    /// Locks the session's opened chats again, as when natizap locks.
    pub fn leave_locked(&mut self, cx: &mut Context<Self>) {
        if !self.unlocked.is_empty() {
            self.unlocked.clear();
            cx.notify();
        }
    }

    /// The snoozed chats' way in, over the rest. The count is the
    /// folder's own rows, locked snoozed chats included, so the number
    /// beside it is always the number it opens.
    pub(super) fn snoozed_entry(&self, theme: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let count = self.list.read(cx).snoozed().len();
        (count > 0).then(|| {
            div().child(
                folder_row("snoozed", Icon::Clock, cx.tr("Snoozed"), count, theme).on_click(
                    cx.listener(|view, _, _, cx| {
                        view.folder = Folder::Snoozed;
                        cx.notify();
                    }),
                ),
            )
        })
    }
}

/// A folder's heading, with the way back to the rest and what it holds.
pub(super) fn folder_header(
    heading: &'static str,
    about: &'static str,
    cx: &mut Context<ChatListView>,
) -> Div {
    let theme = *cx.theme();
    div()
        .flex()
        .flex_col()
        .gap_2()
        .px_3()
        .pt_4()
        .pb_3()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    Button::new("leave-folder")
                        .icon(Icon::Back)
                        .variant(ButtonVariant::Ghost)
                        .round()
                        .tooltip(cx.tr("Back"))
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.folder = Folder::Chats;
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .text_size(px(17.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(cx.tr(heading)),
                ),
        )
        .child(
            div()
                .px_2()
                .text_size(px(13.0))
                .text_color(rgb(theme.muted))
                .child(cx.tr(about)),
        )
}

fn folder_row(
    id: &'static str,
    icon: Icon,
    label: &'static str,
    count: usize,
    theme: Theme,
) -> Stateful<Div> {
    div()
        .id(id)
        .mx_2()
        .px_3()
        .h(px(44.0))
        .flex()
        .items_center()
        .gap_3()
        .rounded_xl()
        .cursor_pointer()
        .hover(|row| row.bg(rgb(theme.raised)))
        .text_color(rgb(theme.muted))
        .child(
            div().w(px(AVATAR_SIZE)).flex().justify_center().child(
                svg()
                    .path(icon.path())
                    .size(px(18.0))
                    .text_color(rgb(theme.muted)),
            ),
        )
        .child(div().flex_1().text_color(rgb(theme.text)).child(label))
        .child(div().text_size(px(12.5)).child(count.to_string()))
}

/// What the snoozed chats' heading says of them.
pub(super) const SNOOZED_ABOUT: &str = "Snoozed on this computer: out of the list and silent      until they wake, then back on their own.";

/// What the archive's heading says of it.
pub(super) const ARCHIVE_ABOUT: &str = "These chats stay archived when new messages arrive. To change this, \
     open WhatsApp on your phone: Settings > Chats.";
