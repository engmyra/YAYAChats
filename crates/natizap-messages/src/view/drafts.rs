//! What was being written in each chat, kept while other chats are open,
//! as on the phone.

use std::collections::HashMap;

use gpui::{Context, Entity, SharedString, Window};
use natizap_protocol::ChatId;

use super::ConversationView;
use crate::log::MessageLog;
use crate::photo_drafts::PhotoDraft;

/// What was written and not sent changed, by chat: the chat list shows
/// it in place of their last message and orders the chat by when the
/// draft last changed, as if that were its latest message. A media
/// draft counts the same: its preview and when it last changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftsChanged(pub HashMap<ChatId, (SharedString, i64)>);

/// What each chat holds unsent, and when it last changed, in Unix
/// seconds: the composer's text by chat, and the media drafts by
/// their own id (a chat may hold several), each with its chat and
/// preview.
#[derive(Debug, Default)]
pub(super) struct Drafts {
    pub(super) text: HashMap<SharedString, (String, i64)>,
    pub(super) media: HashMap<String, (SharedString, String, i64)>,
}

impl Drafts {
    /// Keeps `text` as `chat`'s draft, stamped `at`, or forgets it when
    /// blank. Re-keeping the same text keeps its first stamp, so merely
    /// visiting a chat does not move it. Returns the draft kept, if any,
    /// and whether anything changed.
    fn keep(&mut self, chat: SharedString, text: &str, at: i64) -> (Option<(String, i64)>, bool) {
        if text.trim().is_empty() {
            let changed = self.text.remove(&chat).is_some();
            (None, changed)
        } else if let Some(kept) = self.text.get(&chat).filter(|(kept, _)| kept == text) {
            (Some(kept.clone()), false)
        } else {
            self.text.insert(chat, (text.to_owned(), at));
            (Some((text.to_owned(), at)), true)
        }
    }

    /// Keeps media draft `draft` for the list, stamped when it last
    /// changed, replacing any keeping of it. Returns whether anything
    /// changed: re-keeping it untouched does not move its chat.
    pub(super) fn keep_media(&mut self, draft: &PhotoDraft) -> bool {
        let kept = (
            SharedString::from(draft.chat.clone()),
            draft.preview(),
            draft.updated_at,
        );
        self.media.insert(draft.id.clone(), kept.clone()) != Some(kept)
    }

    /// Forgets the media draft `id`: sent, discarded or deleted, its
    /// chat falls back to its last message (or a draft still kept).
    /// Returns whether it was kept.
    pub(super) fn forget_media(&mut self, id: &str) -> bool {
        self.media.remove(id).is_some()
    }

    /// Every draft, by chat: where a chat holds both text and media
    /// (or several media drafts), the one changed last is what the
    /// list shows and orders by.
    fn by_chat(&self) -> HashMap<ChatId, (SharedString, i64)> {
        let mut by_chat: HashMap<ChatId, (SharedString, i64)> = self
            .text
            .iter()
            .map(|(chat, (text, at))| (ChatId::new(chat), (text.clone().into(), *at)))
            .collect();
        // Oldest first, so the newest media draft of a chat wins.
        let mut media: Vec<(&String, &(SharedString, String, i64))> = self.media.iter().collect();
        media.sort_by(|a, b| (a.1.2, a.0).cmp(&(b.1.2, b.0)));
        for (_, (chat, preview, at)) in media {
            let entry = by_chat
                .entry(ChatId::new(chat))
                .or_insert_with(|| (preview.clone().into(), *at));
            if *at >= entry.1 {
                *entry = (preview.clone().into(), *at);
            }
        }
        by_chat
    }

    /// `chat`'s draft text, for putting back in the composer. It stays
    /// kept while the chat is open, so the list keeps its place.
    fn text(&self, chat: &str) -> Option<String> {
        self.text.get(chat).map(|(text, _)| text.clone())
    }
}

/// Now, in Unix seconds.
fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64)
}

impl ConversationView {
    /// Tells the chat list what every chat holds unsent, text and
    /// media alike, so each stands where its draft's time puts it.
    pub(super) fn emit_drafts(&self, cx: &mut Context<Self>) {
        cx.emit(DraftsChanged(self.drafts.by_chat()));
    }

    /// Brings back the drafts kept from before natizap last closed,
    /// text and media alike, so their chats stand lifted and show
    /// their draft before any of them is opened.
    pub(super) fn restore_drafts(log: &Entity<MessageLog>, cx: &mut Context<Self>) {
        let kept = log.read(cx).kept_drafts(cx);
        cx.spawn(async move |this, cx| {
            let kept = kept.await;
            let _ = this.update(cx, |this, cx| {
                for (chat, text, at) in kept {
                    // Something written since it opened wins.
                    this.drafts.text.entry(chat.into()).or_insert((text, at));
                }
                this.emit_drafts(cx);
            });
        })
        .detach();
        let kept = log.read(cx).all_photo_drafts(cx);
        cx.spawn(async move |this, cx| {
            let kept = kept.await;
            let _ = this.update(cx, |this, cx| {
                for draft in &kept {
                    // A keeping since it opened is newer and wins.
                    let newer = this
                        .drafts
                        .media
                        .get(&draft.id)
                        .is_some_and(|(_, _, at)| *at > draft.updated_at);
                    if !newer {
                        this.drafts.keep_media(draft);
                    }
                }
                this.emit_drafts(cx);
            });
        })
        .detach();
    }

    /// Moves the composer from chat `left` to chat `opened`: what was
    /// written in `left` stays as its draft, and `opened`'s draft comes
    /// back. An edit under way is not a draft: it ends with the chat.
    /// The list is told again on leaving, so a draft made in `left` —
    /// text or media — lifts it and shows under its name from then,
    /// not only while it was being written.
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
        self.emit_drafts(cx);
        self.swapping_drafts = true;
        self.composer.update(cx, |composer, cx| {
            composer.clear(window, cx);
            if let Some(draft) = draft {
                composer.insert(&draft, window, cx);
            }
        });
        self.swapping_drafts = false;
    }
    /// Puts `text` in `chat`'s composer, ready to send but never
    /// sent by itself: a pasted WhatsApp link's `text=` (fix441).
    /// When that chat is not the shown one yet, the text waits and
    /// goes in once it is, after its own draft came back. A draft
    /// already written is kept: the link's text stands under it,
    /// and a message being edited is never touched.
    pub fn prefill(
        &mut self,
        chat: &ChatId,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending_prefill = Some((SharedString::from(chat.as_str().to_owned()), text));
        self.apply_prefill(window, cx);
    }

    /// The waiting prefill, once its chat is the shown one.
    pub(super) fn apply_prefill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((chat, text)) = self.pending_prefill.clone() else {
            return;
        };
        if self.shown_chat.as_ref() != Some(&chat) || self.editing.is_editing() {
            return;
        }
        self.pending_prefill = None;
        let written = self.composer.read(cx).text().to_owned();
        if written.contains(&text) {
            return;
        }
        let whole = if written.trim().is_empty() {
            text
        } else {
            format!("{written}\n{text}")
        };
        self.composer
            .update(cx, |composer, cx| composer.set_text(&whole, window, cx));
        self.refocus = true;
        cx.notify();
    }

    /// The composer changed in the open chat: its draft follows in
    /// memory, stamped when it last changed, but the chat list is
    /// NOT told yet — merely writing in a chat must not move it up
    /// the list. The list hears of the draft when the chat is left
    /// (`swap_drafts` emits), and only then does the chat stand
    /// where the draft's time puts it, as a kept draft; a sent
    /// message moves it by its own time as before. An edit under
    /// way is not a draft. Keeping it across launches still happens
    /// on leaving.
    pub(super) fn draft_typed(&mut self, cx: &mut Context<Self>) {
        if self.swapping_drafts || self.editing.is_editing() {
            return;
        }
        let Some(chat) = self.shown_chat.clone() else {
            return;
        };
        let text = self.composer.read(cx).text().to_owned();
        self.drafts.keep(chat, &text, now());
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

    #[test]
    fn a_media_draft_lifts_its_chat_and_the_newest_draft_wins() {
        use crate::photo_drafts::{DraftFile, PhotoDraft};

        fn media(id: &str, caption: &str, updated_at: i64) -> PhotoDraft {
            PhotoDraft {
                id: id.to_owned(),
                chat: "a".to_owned(),
                created_at: updated_at,
                updated_at,
                as_document: false,
                view_once: false,
                separately: false,
                files: vec![DraftFile {
                    name: "photo.jpg".to_owned(),
                    stored: "0-photo.jpg".to_owned(),
                    caption: caption.to_owned(),
                }],
            }
        }

        let mut drafts = Drafts::default();
        drafts.keep("a".into(), "see you", 100);
        // The caption is the preview, stamped when it last changed.
        assert!(drafts.keep_media(&media("m1", "look at this", 200)));
        let by_chat = drafts.by_chat();
        let (preview, at) = &by_chat[&super::ChatId::new("a")];
        assert_eq!((preview.as_str(), *at), ("look at this", 200));
        // Kept again untouched, nothing changes; a newer text wins.
        assert!(!drafts.keep_media(&media("m1", "look at this", 200)));
        drafts.keep("a".into(), "see you at 8", 300);
        assert_eq!(drafts.by_chat()[&super::ChatId::new("a")].1, 300);
        // Sent or discarded, the media draft goes and the text stays.
        assert!(drafts.forget_media("m1"));
        let by_chat = drafts.by_chat();
        assert_eq!(by_chat[&super::ChatId::new("a")].0.as_str(), "see you at 8");
        // No caption: the file's name previews it.
        drafts.keep("a".into(), " ", 400);
        drafts.keep_media(&media("m2", "", 500));
        assert_eq!(
            drafts.by_chat()[&super::ChatId::new("a")].0.as_str(),
            "photo.jpg"
        );
    }
}
