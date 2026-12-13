//! The lock's keyboard shortcut.

use gpui::actions;
use natizap_ui::{Hotkey, Shortcut};

actions!(
    natizap_lock,
    [
        /// Locks natizap at once.
        LockNow,
        /// Blurs everything at once, or shows it again. In a call the
        /// same keys hang up instead, as they always have: the binary
        /// answers this action with whichever the moment calls for.
        ToggleBlur
    ]
);

/// The lock's shortcuts, for the app to bind and list.
#[must_use]
pub fn hotkeys() -> Vec<Hotkey> {
    vec![
        Hotkey::new(Shortcut::new("secondary-alt-l"), "Lock YAYAChats", LockNow),
        Hotkey::new(
            Shortcut::new("secondary-shift-h"),
            "Blur chats; hang up in a call",
            ToggleBlur,
        ),
    ]
}
