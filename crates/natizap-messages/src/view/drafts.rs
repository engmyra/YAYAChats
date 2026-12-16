//! What was being written in each chat, kept while other chats are open,
//! as on the phone.

use std::collections::HashMap;

use gpui::{Context, Entity, SharedString, Window};
use natizap_protocol::ChatId;

use super::ConversationView;
use crate::log::MessageLog;

/// What was written and not sent changed, by chat: the chat list shows
/// it in place of their last message and orders the chat by when the
/// draft last changed, as if that were its latest message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftsChanged(pub HashMap<ChatId, (SharedString, i64)>);

/// The unsent text of each chat with some in its composer, and when it
/// last changed, in Unix seconds.
#[derive(Debug, Default)]
pub(super) struct Drafts(HashMap<SharedString, (String, i64)>);

impl Drafts {
    /// Keeps `text` as `chat`'s draft, stamped `at`, or forgets it when
    /// blank. Re-keeping the same text keeps its first stamp, so merely
    /// visiting a chat does not move it. Returns the draft kept, if any,
    /// and whether anything changed.
    fn keep(&mut self, chat: SharedString, text: &str, at: i64) -> (Option<(String, i64)>, bool) {
        if text.trim().is_empty() {
            let changed = self.0.remove(&chat).is_some();
            (None, changed)
        } else if let Some(kept) = self.0.get(&chat).filter(|(kept, _)| kept == text) {
            (Some(kept.clone()), false)
        } else {
            self.0.insert(chat, (text.to_owned(), at));
            (Some((text.to_owned(), at)), true)
        }
    }

    /// Every draft, by chat.
    fn by_chat(&self) -> HashMap<ChatId, (SharedString, i64)> {
        self.0
            .iter()
            .map(|(chat, (text, at))| (ChatId::new(chat), (text.clone().into(), *at)))
            .collect()
    }

    /// `chat`'s draft text, for putting back in the composer. It stays
    /// kept while the chat is open, so the list keeps its place.
    fn text(&self, chat: &str) -> Option<String> {
        self.0.get(chat).map(|(text, _)| text.clone())
    }
}

/// Now, in Unix seconds.
fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64)
}

impl ConversationView {
    /// Brings back the drafts kept from before natizap last closed.
    pub(super) fn restore_drafts(log: &Entity<MessageLog>, cx: &mut Context<Self>) {
        let kept = log.read(cx).kept_drafts(cx);
        cx.spawn(async move |this, cx| {
            let kept = kept.await;
            let _ = this.update(cx, |this, cx| {
                for (chat, text, at) in kept {
                    // Something written since it opened wins.
                    this.drafts.0.entry(chat.into()).or_insert((text, at));
                }
                cx.emit(DraftsChanged(this.drafts.by_chat()));
            });
        })
        .detach();
    }

    /// Moves the composer from chat `left` to chat `opened`: what was
    /// written in `left` stays as its draft, and `opened`'s draft comes
    /// back. An edit under way is not a draft: it ends with the chat.
    pub(super) fn swap_drafts(
        &mut self,
        left: Option<SharedString>,
        opened: Option<&SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_editing = self.editing.end();
        if let Some(left) = left
            && !was_editing
        {
            let text = self.composer.read(cx).text().to_owned();
            let (kept, _) = self.drafts.keep(left.clone(), &text, now());
            self.log.read(cx).keep_draft(&left, kept);
        }
        let draft = opened.and_then(|opened| self.drafts.text(opened));
        cx.emit(DraftsChanged(self.drafts.by_chat()));
        self.swapping_drafts = true;
        self.composer.update(cx, |composer, cx| {
            composer.clear(window, cx);
            if let Some(draft) = draft {
                composer.insert(&draft, window, cx);
            }
        });
        self.swapping_drafts = false;
    }
    /// The composer changed in the open chat: its draft follows at
    /// once, so the chat list moves the chat as if a message had just
    /// been sent, and lets it fall back to its last message's place
    /// when the text is cleared or sent. An edit under way is not a
    /// draft. Keeping it across launches still happens on leaving.
    pub(super) fn draft_typed(&mut self, cx: &mut Context<Self>) {
        if self.swapping_drafts || self.editing.is_editing() {
            return;
        }
        let Some(chat) = self.shown_chat.clone() else {
            return;
        };
        let text = self.composer.read(cx).text().to_owned();
        let (_, changed) = self.drafts.keep(chat, &text, now());
        if changed {
            cx.emit(DraftsChanged(self.drafts.by_chat()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Drafts;

    #[test]
    fn a_draft_keeps_its_stamp_until_it_changes_or_is_cleared() {
        let mut drafts = Drafts::default();
        assert_eq!(
            drafts.keep("a".into(), "see you at", 100).0,
            Some(("see you at".to_owned(), 100))
        );
        // The same text kept again does not move the chat.
        assert_eq!(drafts.keep("a".into(), "see you at", 200).0.unwrap().1, 100);
        assert_eq!(
            drafts.keep("a".into(), "see you at 8", 300).0.unwrap().1,
            300
        );
        assert_eq!(drafts.text("a").as_deref(), Some("see you at 8"));
        assert_eq!(drafts.keep("a".into(), "   ", 400).0, None);
        assert_eq!(drafts.text("a"), None);
    }
}
