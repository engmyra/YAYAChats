//! Going to a message: scrolling the chat to it, showing the chat back
//! far enough first if it is old, and lighting it up when it shows.

use std::time::Instant;

use gpui::{Context, ListOffset, SharedString, px};
use natizap_protocol::ChatId;

use super::{ChatRequested, ConversationView, MediaBrowserChanged};
use crate::items::Item;

/// A message being gone to, from the media, docs and links.
#[derive(Debug)]
pub(super) struct GoingTo {
    id: SharedString,
    sent_at: i64,
    /// Every address of the chat it is in.
    chats: Vec<ChatId>,
    /// Whether the chat was asked to show back to it.
    reached: bool,
}

impl ConversationView {
    /// Scrolls to the message `id`, when it is among those loaded.
    pub(crate) fn go_to_message(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(index) = self.position_of(id) {
            self.reveal(index, id, cx);
        }
    }

    /// Goes to a pinned message, or the one a pin entry names:
    /// scrolls to it when it shows, and when it is older than the
    /// messages shown, shows the chat back to it first.
    pub(crate) fn go_to_pinned(&mut self, id: &str, sent_at: Option<i64>, cx: &mut Context<Self>) {
        if let Some(index) = self.position_of(id) {
            self.reveal(index, id, cx);
        } else if let Some(sent_at) = sent_at
            && let Some(chats) = self
                .log
                .read(cx)
                .open_chat(self.pane)
                .map(|chat| chat.addresses.clone())
        {
            self.go_to(SharedString::from(id.to_owned()), sent_at, chats, cx);
        }
    }

    /// Goes to the message `id`, sent at `sent_at` in the chat known by
    /// `chats`: opens that chat if another is open, shows it back far
    /// enough, scrolls to the message and lights it up.
    pub fn go_to(
        &mut self,
        id: SharedString,
        sent_at: i64,
        chats: Vec<ChatId>,
        cx: &mut Context<Self>,
    ) {
        if self.browsing.take().is_some() {
            cx.emit(MediaBrowserChanged);
        }
        self.viewing = None;
        if self.carousel.take().is_some() {
            natizap_ui::release_pictures(natizap_ui::PictureSize::Full, cx);
            natizap_ui::release_pictures(natizap_ui::PictureSize::Tile, cx);
            natizap_ui::trim_memory_now();
        }
        let open = self
            .log
            .read(cx)
            .open_chat(self.pane)
            .map(|chat| chat.id.clone());
        if !open.is_some_and(|open| chats.contains(&open))
            && let Some(chat) = chats.first()
        {
            cx.emit(ChatRequested {
                phone: chat.clone(),
            });
        }
        self.going_to = Some(GoingTo {
            id,
            sent_at,
            chats,
            reached: false,
        });
        self.keep_going(cx);
    }

    /// Takes a step toward the message being gone to: scrolls to it once it
    /// shows, or has the chat show back to it first.
    pub(super) fn keep_going(&mut self, cx: &mut Context<Self>) {
        let Some(going) = self.going_to.as_ref() else {
            return;
        };
        let open = self
            .log
            .read(cx)
            .open_chat(self.pane)
            .map(|chat| chat.id.clone());
        if !open.is_some_and(|open| going.chats.contains(&open)) {
            return;
        }
        let (id, sent_at, reached) = (going.id.clone(), going.sent_at, going.reached);
        if let Some(index) = self.position_of(&id) {
            self.going_to = None;
            self.reveal(index, &id, cx);
        } else if !reached {
            if let Some(going) = self.going_to.as_mut() {
                going.reached = true;
            }
            self.log.read(cx).reach(self.pane, sent_at);
        }
    }

    /// Where message `id` stands among the rows as drawn, so the
    /// index names the same row the list scrolls to: the log's
    /// rows unfiltered put it elsewhere while a contact filter
    /// narrows a group.
    fn position_of(&self, id: &str) -> Option<usize> {
        self.shown_items
            .iter()
            .position(|item| matches!(item, Item::Bubble(bubble) if bubble.holds(id)))
    }

    /// Scrolls to the message at `index` and lights it up for a moment.
    fn reveal(&mut self, index: usize, id: &str, cx: &mut Context<Self>) {
        // Anchor the message itself at the top, never a minimal
        // reveal: revealing downward works out where the message's
        // bottom falls from the heights of the rows above it, and
        // rows never drawn yet count as no height at all, so going
        // to a message newer than the one on screen landed above
        // it, short of it, or did not move at all. Anchoring by
        // row needs no heights and lands on it every time. One
        // already wholly on screen stays where it is and only
        // lights up, as a quoted message tapped in sight should.
        let viewport = self.messages.viewport_bounds();
        let in_sight = self.messages.bounds_for_item(index).is_some_and(|bounds| {
            bounds.top() >= viewport.top() && bounds.bottom() <= viewport.bottom()
        });
        if !in_sight {
            self.messages.scroll_to(ListOffset {
                item_ix: index,
                offset_in_item: px(0.0),
            });
        }
        // The landing is a place scrolled up to, not the end: the
        // next reread (a download landing, a receipt, the full
        // window behind a first paint) then keeps this message at
        // the top by its id instead of splicing the anchor to
        // wherever its changed span starts, and the way back to
        // the latest messages shows.
        self.away_from_end = index + 1 < self.shown_items.len();
        // A picture folded into an album lights its album up.
        let lit = match self.shown_items.get(index) {
            Some(Item::Bubble(bubble)) => bubble.id.clone(),
            _ => SharedString::from(id.to_owned()),
        };
        natizap_ui::log_note(&format!(
            "go to message: id={id} row={index} of {} in_sight={in_sight}",
            self.shown_items.len()
        ));
        self.flash = Some((lit, Instant::now()));
        cx.notify();
    }
}
