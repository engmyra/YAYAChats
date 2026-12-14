//! The conversation's keyboard shortcuts.

use gpui::actions;
use natizap_ui::{Hotkey, RedoEdit, Shortcut, UndoEdit};

actions!(
    messages,
    [
        /// Opens the search bar of the open conversation.
        FindInChat,
        /// Replies to the message before the one replied to, or to the
        /// latest.
        ReplyEarlier,
        /// Replies to the message after the one replied to.
        ReplyLater,
        /// Copies the text of the message replied to.
        CopyChosen,
        /// Opens the quick reactions of the message replied to.
        ReactChosen,
        /// Stars the message replied to, or unstars it.
        StarChosen,
        /// Forwards the message replied to.
        ForwardChosen,
        /// Asks how to delete the message replied to.
        DeleteChosen,
        /// Sums up what the user missed in the open chat.
        SumUpChat
    ]
);

/// The conversation's shortcuts, for the app to bind and list.
#[must_use]
pub fn hotkeys() -> Vec<Hotkey> {
    vec![
        Hotkey::new(Shortcut::new("secondary-f"), "Find in the chat", FindInChat),
        Hotkey::new(
            Shortcut::new("secondary-up"),
            "Reply to an earlier message",
            ReplyEarlier,
        ),
        Hotkey::new(
            Shortcut::new("secondary-down"),
            "Reply to a later message",
            ReplyLater,
        ),
        Hotkey::new(
            Shortcut::new("secondary-shift-c"),
            "Copy the chosen message",
            CopyChosen,
        ),
        Hotkey::new(
            Shortcut::new("secondary-shift-e"),
            "React to the chosen message",
            ReactChosen,
        ),
        Hotkey::new(
            Shortcut::new("secondary-shift-s"),
            "Star the chosen message",
            StarChosen,
        ),
        Hotkey::new(
            Shortcut::new("secondary-shift-f"),
            "Forward the chosen message",
            ForwardChosen,
        ),
        Hotkey::new(
            Shortcut::new("secondary-shift-backspace"),
            "Delete the chosen message",
            DeleteChosen,
        ),
        Hotkey::new(
            Shortcut::new("secondary-shift-u"),
            "Sum up what I missed",
            SumUpChat,
        ),
        Hotkey::new(
            Shortcut::new("secondary-z"),
            "Undo a change to a photo",
            UndoEdit,
        ),
        Hotkey::new(
            Shortcut::new("secondary-shift-z"),
            "Redo a change to a photo",
            RedoEdit,
        ),
        Hotkey::new(
            Shortcut::new("secondary-y"),
            "Redo a change to a photo",
            RedoEdit,
        ),
    ]
}
