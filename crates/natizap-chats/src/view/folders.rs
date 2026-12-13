//! Which chats the list shows: the rest, the archive or the locked chats,
//! the last only once the app lock's password has been typed.

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{Context, Div, EventEmitter, FontWeight, Stateful, div, px, rgb, svg};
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
    /// The locked chats, opened with the app lock's password.
    Locked,
}

impl Folder {
    pub(super) fn rows(self, list: &ChatList) -> &Arc<[ChatRow]> {
        match self {
            Self::Chats => list.rows(),
            Self::Archive => list.archived(),
            Self::Snoozed => list.snoozed(),
            Self::Locked => list.locked(),
        }
    }
}

/// The user asked to see the locked chats: the app asks for the password,
/// then calls [`ChatListView::show_locked`].
#[derive(Debug, Clone, Copy)]
pub struct LockedChatsRequested;

impl EventEmitter<LockedChatsRequested> for ChatListView {}

impl ChatListView {
    /// Whether natizap has an app lock, which chats can be locked behind.
    pub fn set_lock_available(&mut self, available: bool, cx: &mut Context<Self>) {
        if self.lock_available != available {
            self.lock_available = available;
            if !available {
                self.leave_locked(cx);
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

    /// Shows the locked chats, the password having been typed.
    pub fn show_locked(&mut self, cx: &mut Context<Self>) {
        self.folder = Folder::Locked;
        cx.notify();
    }

    /// Hides the locked chats again, as when natizap locks.
    pub fn leave_locked(&mut self, cx: &mut Context<Self>) {
        if self.folder == Folder::Locked {
            self.folder = Folder::Chats;
            cx.notify();
        }
    }

    /// The way into the locked chats, over the rest, when there are any.
    pub(super) fn locked_entry(&self, theme: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let count = self.list.read(cx).locked().len();
        (self.lock_available && count > 0).then(|| {
            div().child(
                folder_row(
                    "locked-chats",
                    Icon::Lock,
                    cx.tr("Locked chats"),
                    count,
                    theme,
                )
                .on_click(cx.listener(|_, _, _, cx| cx.emit(LockedChatsRequested))),
            )
        })
    }

    /// The snoozed chats' way in, under the locked chats'.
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

/// What the locked chats' heading says of them.
pub(super) const LOCKED_ABOUT: &str = "Locked on this computer: they stay out of the list, and their notifications \
     say only that a message arrived.";

/// What the snoozed chats' heading says of them.
pub(super) const SNOOZED_ABOUT: &str = "Snoozed on this computer: out of the list and silent      until they wake, then back on their own.";

/// What the archive's heading says of it.
pub(super) const ARCHIVE_ABOUT: &str = "These chats stay archived when new messages arrive. To change this, \
     open WhatsApp on your phone: Settings > Chats.";
