//! The text of messages on screen: selecting it, copying it with the
//! keyboard, and lighting up the link under the pointer.

use gpui::prelude::*;
use gpui::{
    App, ClipboardItem, Context, Focusable as _, KeyDownEvent, Pixels, Point, SharedString, Window,
};
use natizap_ui::{TextInput, Tr as _};

use super::ConversationView;
use crate::items::{Bubble, Item};
use crate::rich_text::HoveredLink;
use crate::selection::Selection;

impl ConversationView {
    /// The text selected in a message, if any.
    pub(crate) fn text_selection(&self) -> Option<&Selection> {
        self.selection.as_ref()
    }

    /// Escape steps back out of what is open; the copy shortcut copies the
    /// text selected in a message.
    pub(super) fn key_down(
        &mut self,
        event: &KeyDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keystroke = &event.keystroke;
        if keystroke.key == "escape" {
            // What was open closes and keeps the key; with nothing open
            // it goes on to the window, which closes the active tab.
            if self.step_back(cx) {
                cx.stop_propagation();
            }
        } else if keystroke.key == "c" && keystroke.modifiers.secondary(cx) {
            self.copy_shortcut(cx);
        }
    }

    /// Ctrl+C: highlighted text inside a bubble first, then the
    /// marked bubbles, then the bubble under the pointer whole.
    /// Reached as the composer's Copy action too: with the
    /// composer focused the shortcut is a bound action, which
    /// propagates here when the composer has no selection, and
    /// never arrives as a key-down.
    pub(super) fn copy_shortcut(&mut self, cx: &mut Context<Self>) {
        if let Some(selected) = self.selected_text(cx) {
            cx.write_to_clipboard(ClipboardItem::new_string(selected));
            self.show_copied(cx);
            cx.stop_propagation();
        } else if !self.composer.read(cx).selection().is_empty() {
            // The composer's own selection copies as usual.
        } else if self.marking.is_some() {
            self.copy_marked(cx);
            self.show_copied(cx);
            cx.stop_propagation();
        } else if let Some(text) = self.hovered_bubble_text(cx) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.show_copied(cx);
            cx.stop_propagation();
        }
    }

    /// Lights up `link`, or nothing, as the pointer moves over the text
    /// stretch `key`. Leaving a stretch clears only its own link, since the
    /// pointer may already rest on another stretch's.
    pub(crate) fn hover_link(
        &mut self,
        key: &SharedString,
        link: Option<HoveredLink>,
        cx: &mut Context<Self>,
    ) {
        let hovered = match link {
            Some(link) => Some(link),
            None if self
                .hovered_link
                .as_ref()
                .is_some_and(|hovered| hovered.is_in(key)) =>
            {
                None
            }
            None => return,
        };
        // The same link with the pointer moved along it only refreshes
        // where the hover rests; nothing drawn changes.
        if let (Some(current), Some(next)) = (&self.hovered_link, &hovered)
            && current.same_link(next)
        {
            self.hovered_link = hovered;
            return;
        }
        if self.hovered_link != hovered {
            self.hovered_link = hovered;
            cx.notify();
        }
    }

    /// Drops a hovered link the pointer has moved away from without
    /// the text reporting it, so it neither stays lit nor blocks a
    /// double click elsewhere in the list.
    pub(crate) fn clear_stale_link(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if self
            .hovered_link
            .as_ref()
            .is_some_and(|hovered| hovered.moved_from(position))
        {
            self.hovered_link = None;
            cx.notify();
        }
    }

    /// The selected text, ready to paste, if any is selected.
    pub(crate) fn selected_text(&self, cx: &App) -> Option<String> {
        let log = self.log.read(cx);
        let chat = log.open_chat(self.pane)?.title.clone();
        self.selection
            .as_ref()?
            .copied(log.items(self.pane), |bubble| {
                author_name(bubble, &chat, cx)
            })
    }

    /// The text or caption of the bubble under the pointer, if any.
    fn hovered_bubble_text(&self, cx: &App) -> Option<String> {
        let log = self.log.read(cx);
        let items = log.items(self.pane);
        // The message chosen for replying counts as focused.
        if let Some(id) = self.replying.as_ref().map(|replying| &replying.reply.id)
            && let Some(text) = items.iter().find_map(|item| match item {
                Item::Bubble(bubble) if bubble.reply.id == *id => bubble.copyable_text(),
                _ => None,
            })
        {
            return Some(text);
        }
        let id = self.hovered_bubble.as_deref()?;
        items.iter().find_map(|item| match item {
            Item::Bubble(bubble) if bubble.id.as_ref() == id => bubble.copyable_text(),
            _ => None,
        })
    }

    /// Puts the keyboard back in the composer after selecting
    /// bubble text, so Ctrl+C reaches the conversation instead of
    /// wherever the press left the focus.
    pub(crate) fn focus_composer(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.composer.focus_handle(cx), cx);
    }

    /// Selects text in messages, or nothing.
    pub(crate) fn select_text(&mut self, selection: Option<Selection>, cx: &mut Context<Self>) {
        if selection.is_some() {
            self.composer.update(cx, TextInput::deselect);
        }
        if self.selection != selection {
            self.selection = selection;
            cx.notify();
        }
    }
}

/// Who wrote `bubble`, as copied text names them: "You", the group
/// member, or `chat`, the other side of a one-to-one chat.
pub(crate) fn author_name(bubble: &Bubble, chat: &SharedString, cx: &App) -> SharedString {
    if bubble.from_me {
        cx.tr("You").into()
    } else {
        bubble
            .sender
            .as_ref()
            .map_or_else(|| chat.clone(), |sender| sender.name.clone())
    }
}
