//! The chats' keyboard shortcuts.

use natizap_ui::{Hotkey, Shortcut};

use crate::switcher::{NewChat, SwitchChat};
use crate::view::{NextChat, NextUnreadChat, PreviousChat};

/// Opens the quick switcher.
pub const GO_TO_CHAT: Shortcut = Shortcut::new("secondary-k");

/// Opens the quick switcher to start a chat.
pub const NEW_CHAT: Shortcut = Shortcut::new("secondary-n");

/// The chat list's shortcuts, for the app to bind and list.
#[must_use]
pub fn hotkeys() -> Vec<Hotkey> {
    // Alt and the arrows, as in Slack and Telegram. Ctrl and a
    // digit switches account (the app binds it); past the last
    // account it still picks that chat in the list.
    vec![
        Hotkey::new(GO_TO_CHAT, "Go to a chat", SwitchChat),
        Hotkey::new(NEW_CHAT, "New chat", NewChat),
        Hotkey::new(Shortcut::new("alt-up"), "Previous chat", PreviousChat),
        Hotkey::new(Shortcut::new("alt-down"), "Next chat", NextChat),
        Hotkey::new(
            Shortcut::new("alt-shift-down"),
            "Next unread chat",
            NextUnreadChat,
        ),
    ]
}
