//! Choosing a message from the keyboard, as in Telegram: Ctrl+Up steps
//! back from the latest message, Ctrl+Down forward again, the list
//! following and lighting each one up. The message chosen is replied to,
//! and the other shortcuts here act on it: copy, react, star, forward and
//! delete.

use gpui::{ClipboardItem, Context, Pixels, Point, SharedString, Window};

use super::ConversationView;
use crate::items::{Body, Bubble, Item};
use crate::keys::{
    CopyChosen, DeleteChosen, ForwardChosen, ReactChosen, ReplyEarlier, ReplyLater, StarChosen,
};
use crate::log::MessageLog;

impl ConversationView {
    /// A double click anywhere in `bubble`'s row, the empty space
    /// beside it included: reply to it, as its Reply action does.
    /// A link under the pointer keeps its own behavior, controls
    /// stop the second press reaching the row, and while choosing
    /// messages the click marks instead: selecting wins.
    pub(crate) fn double_clicked(
        &mut self,
        bubble: &Bubble,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Only a link or mention in this bubble, with the pointer
        // still resting on it, keeps its own double click. A hover
        // left over from another message, or one the pointer has
        // moved away from, is stale and blocks nothing.
        let on_link = self.hovered_link.as_ref().is_some_and(|hovered| {
            hovered.is_in_bubble(&bubble.id) && !hovered.moved_from(position)
        });
        if on_link || self.marking.is_some() || !repliable(bubble) {
            return;
        }
        self.hovered_link = None;
        self.cancel_thumbnail();
        self.reply_to(bubble, window, cx);
    }

    pub(super) fn reply_earlier(
        &mut self,
        _: &ReplyEarlier,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_reply(true, window, cx);
    }

    pub(super) fn reply_later(
        &mut self,
        _: &ReplyLater,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_reply(false, window, cx);
    }

    /// Makes the reply go to the message before (`earlier`) or after the
    /// one replied to now; past the latest, no reply is left.
    fn step_reply(&mut self, earlier: bool, window: &mut Window, cx: &mut Context<Self>) {
        let current = self
            .replying
            .as_ref()
            .map(|replying| replying.reply.id.clone());
        let next = {
            let log = self.log.read(cx);
            let repliable: Vec<&Bubble> = log
                .items(self.pane)
                .iter()
                .filter_map(|item| match item {
                    Item::Bubble(bubble) if repliable(bubble) => Some(bubble.as_ref()),
                    _ => None,
                })
                .collect();
            step(&repliable, current.as_deref(), earlier).cloned()
        };
        match next {
            Some(bubble) => {
                let id: SharedString = bubble.id.clone();
                self.reply_to(&bubble, window, cx);
                self.go_to_message(&id, cx);
            }
            None if !earlier => {
                self.replying = None;
                cx.notify();
            }
            None => {}
        }
    }
}

impl ConversationView {
    /// The message chosen from the keyboard, the one replied to.
    fn chosen(&self, cx: &Context<Self>) -> Option<Bubble> {
        let id = &self.replying.as_ref()?.reply.id;
        self.log
            .read(cx)
            .items(self.pane)
            .iter()
            .find_map(|item| match item {
                Item::Bubble(bubble) if bubble.reply.id == *id => Some(bubble.as_ref().clone()),
                _ => None,
            })
    }

    pub(super) fn copy_chosen(&mut self, _: &CopyChosen, cx: &mut Context<Self>) {
        if let Some(text) = self.chosen(cx).and_then(|bubble| bubble.source_text) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    pub(super) fn react_chosen(&mut self, _: &ReactChosen, cx: &mut Context<Self>) {
        if let Some(bubble) = self.chosen(cx) {
            self.toggle_reactions(&bubble.id, cx);
        }
    }

    pub(super) fn star_chosen(&mut self, _: &StarChosen, cx: &mut Context<Self>) {
        let Some(bubble) = self.chosen(cx) else {
            return;
        };
        let sender = bubble.participant.clone();
        self.log.update(cx, |log, cx| {
            log.set_starred(
                self.pane,
                bubble.id.to_string(),
                bubble.from_me,
                sender.as_ref(),
                !bubble.starred,
                cx,
            );
        });
    }

    pub(super) fn forward_chosen(&mut self, _: &ForwardChosen, cx: &mut Context<Self>) {
        if let Some(bubble) = self.chosen(cx) {
            self.forward(&bubble, cx);
        }
    }

    /// Asks which chats to forward `bubble` to, if it can be
    /// forwarded. An album bubble forwards whole (fix539):
    /// every picture in the grid goes in the one picker. A
    /// viewer's bubble stands for the one picture showing
    /// (its album is cleared in `media_bubble`), so forwarding
    /// from the viewer still sends that picture alone.
    pub(crate) fn forward(&mut self, bubble: &Bubble, cx: &mut Context<Self>) {
        if bubble.forwardable() {
            self.close_message_popup(cx);
            MessageLog::request_forward(&self.log, bubble.forwarded_all(), cx);
        }
    }

    pub(super) fn delete_chosen(&mut self, _: &DeleteChosen, cx: &mut Context<Self>) {
        if let Some(bubble) = self.chosen(cx) {
            self.ask_to_delete(bubble.id, cx);
        }
    }
}

/// Whether a reply can quote `bubble`: deleted messages and calls cannot.
fn repliable(bubble: &Bubble) -> bool {
    matches!(bubble.body, Body::Content { .. } | Body::ViewOnce { .. })
}

/// The message before (`earlier`) or after `current` among `bubbles`,
/// oldest first; with no reply yet, stepping back takes the latest.
fn step<'a>(bubbles: &[&'a Bubble], current: Option<&str>, earlier: bool) -> Option<&'a Bubble> {
    let at = current.and_then(|id| bubbles.iter().position(|bubble| bubble.reply.id == id));
    let index = match (at, earlier) {
        (None, true) => bubbles.len().checked_sub(1),
        (None, false) => None,
        (Some(at), true) => at.checked_sub(1).or(Some(at)),
        (Some(at), false) => Some(at + 1),
    }?;
    bubbles.get(index).copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{chat_items, text_message};

    fn bubbles() -> Vec<Bubble> {
        chat_items(&[
            text_message("1", 1_000, false, "a"),
            text_message("2", 1_060, true, "b"),
            text_message("3", 1_120, false, "c"),
        ])
        .into_iter()
        .filter_map(|item| match item {
            Item::Bubble(bubble) => Some(*bubble),
            Item::Day(_) | Item::PinnedNotice(_) | Item::Note(_) => None,
        })
        .collect()
    }

    fn id(bubble: Option<&Bubble>) -> Option<&str> {
        bubble.map(|bubble| bubble.reply.id.as_str())
    }

    #[test]
    fn steps_back_from_the_latest_and_stops_at_the_first() {
        let owned = bubbles();
        let all: Vec<&Bubble> = owned.iter().collect();
        assert_eq!(id(step(&all, None, true)), Some("3"));
        assert_eq!(id(step(&all, Some("3"), true)), Some("2"));
        assert_eq!(id(step(&all, Some("1"), true)), Some("1"));
    }

    #[test]
    fn steps_forward_until_past_the_latest() {
        let owned = bubbles();
        let all: Vec<&Bubble> = owned.iter().collect();
        assert_eq!(id(step(&all, Some("2"), false)), Some("3"));
        assert_eq!(id(step(&all, Some("3"), false)), None);
        assert_eq!(id(step(&all, None, false)), None);
    }
}
