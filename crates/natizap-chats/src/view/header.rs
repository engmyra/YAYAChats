//! The row over the chats: the search field, and beside it the buttons
//! hiding the list and starting a new chat.

use gpui::prelude::*;
use gpui::{Context, Div, EventEmitter, div};
use natizap_ui::theme::Theme;
use natizap_ui::{Button, ButtonVariant, Icon, Tr as _};

use super::ChatListView;
use crate::filters::search_field;

/// The user asked to hide the chat list, from the button beside its
/// search field; the app keeps a way back on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HideChatsRequested;

impl EventEmitter<HideChatsRequested> for ChatListView {}

/// The user asked to start a new chat, from the button beside the
/// search field; the app answers with its new-chat picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewChatRequested;

impl EventEmitter<NewChatRequested> for ChatListView {}

impl ChatListView {
    /// The search field, narrowed to leave room for the hide and
    /// new-chat buttons on its right, in the same row.
    pub(super) fn search_row(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        div()
            .px_3()
            .flex()
            .items_center()
            .gap_1p5()
            .child(search_field(&self.search, theme, cx))
            .child(
                Button::new("hide-chat-list")
                    .icon(Icon::Sidebar)
                    .variant(ButtonVariant::Ghost)
                    .round()
                    .tooltip(cx.tr("Hide chat list"))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(HideChatsRequested))),
            )
            .child(
                Button::new("new-chat")
                    .icon(Icon::Compose)
                    .variant(ButtonVariant::Ghost)
                    .round()
                    .tooltip(cx.tr("New chat"))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(NewChatRequested))),
            )
    }
}
