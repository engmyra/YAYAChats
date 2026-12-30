//! Going to a message: scrolling the chat to it, showing the chat back
//! far enough first if it is old, and lighting it up when it shows.

use std::time::Instant;

use gpui::{Context, ListOffset, SharedString, Window, px};
use natizap_protocol::ChatId;

use super::{ChatRequested, ConversationView, MediaBrowserChanged};
use crate::items::{Bubble, Item};

/// A message being gone to, from the media, docs and links.
#[derive(Debug)]
pub(super) struct GoingTo {
    id: SharedString,
    sent_at: i64,
    /// Every address of the chat it is in.
    chats: Vec<ChatId>,
    /// Whether the chat was asked to show back to it.
    reached: bool,
    /// Rows shown when last asked, and asks made: a window that
    /// grew without the message in it is asked again (fix464),
    /// a window that stands still is not asked in a loop.
    rows_at_reach: usize,
    reaches: u8,
    /// Reply to it once it shows: Reply in a viewer opened
    /// from the all-chats window, whose message is in a chat
    /// that is not open yet.
    then_reply: Option<Bubble>,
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
        // A document gone to from its own viewer closes it too,
        // as the carousel does.
        self.close_reader(cx);
        if self.carousel.take().is_some() {
            natizap_ui::release_pictures(natizap_ui::PictureSize::Full, cx);
            natizap_ui::release_pictures(natizap_ui::PictureSize::Tile, cx);
            natizap_ui::trim_memory_now();
        }
        if !self.showing_chat(&chats, cx)
            && let Some(chat) = chats.first()
        {
            cx.emit(ChatRequested {
                phone: chat.clone(),
            });
        }
        // A contact filter narrowing this chat would keep the
        // message out of the rows however far back it loads
        // (fix464): going to a message shows everyone again.
        if self.contact_filter.take().is_some() && self.showing_chat(&chats, cx) {
            let items = self.log.read(cx).shared_items(self.pane);
            self.refill(items, true);
        }
        self.going_to = Some(GoingTo {
            id,
            sent_at,
            chats,
            reached: false,
            rows_at_reach: 0,
            reaches: 0,
            then_reply: None,
        });
        self.keep_going(cx);
    }

    /// Whether the open chat is one of `chats`, by any of its
    /// addresses: a message filed under a person's LID address
    /// is in the chat their phone-number address opens.
    fn showing_chat(&self, chats: &[ChatId], cx: &Context<Self>) -> bool {
        self.log
            .read(cx)
            .open_chat(self.pane)
            .is_some_and(|chat| chat.addresses.iter().any(|address| chats.contains(address)))
    }

    /// Reply in a viewer, to `bubble`'s message. In its own
    /// chat that is the plain reply; from the all-chats window
    /// its chat opens first and the reply is made once the
    /// message shows there, never quoting it into whatever
    /// chat happened to be open behind the viewer. The media
    /// window closes either way, so the composer it lands in
    /// is the thing on screen.
    pub(super) fn reply_from_viewer(
        &mut self,
        bubble: &Bubble,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.showing_chat(std::slice::from_ref(&bubble.chat), cx)
            || self.position_of(&bubble.id).is_some()
        {
            if self.browsing.take().is_some() {
                cx.emit(MediaBrowserChanged);
            }
            self.reply_to(bubble, window, cx);
            return;
        }
        self.go_to(
            bubble.id.clone(),
            bubble.sent_at,
            vec![bubble.chat.clone()],
            cx,
        );
        if let Some(going) = self.going_to.as_mut() {
            going.then_reply = Some(bubble.clone());
        }
        // The chat may already have opened and shown it above.
        self.keep_going(cx);
    }

    /// Takes a step toward the message being gone to: scrolls to it once it
    /// shows, or has the chat show back to it first.
    pub(super) fn keep_going(&mut self, cx: &mut Context<Self>) {
        let Some(going) = self.going_to.as_ref() else {
            return;
        };
        if !self.showing_chat(&going.chats.clone(), cx) {
            return;
        }
        let (id, sent_at, reached) = (going.id.clone(), going.sent_at, going.reached);
        // A date filter standing over this chat reads only its
        // span (fix464): a message outside it can never show,
        // however far back the chat is asked to reach, so the
        // filter goes before the ask. One holding the message
        // stays.
        if self
            .log
            .read(cx)
            .date_filter(self.pane)
            .is_some_and(|filter| !filter.holds(sent_at))
        {
            let pane = self.pane;
            self.log
                .update(cx, |log, cx| log.set_date_filter(pane, None, cx));
            if let Some(going) = self.going_to.as_mut() {
                going.reached = false;
                going.reaches = 0;
            }
            natizap_ui::log_note(&format!(
                "go to message: date filter cleared for id={id}"
            ));
            return;
        }
        if let Some(index) = self.position_of(&id) {
            let then_reply = self.going_to.take().and_then(|going| going.then_reply);
            self.reveal(index, &id, cx);
            if let Some(bubble) = then_reply {
                // The message's own bubble, now that it stands
                // in its chat, names its author as the chat
                // does; the one made in the viewer is the
                // fallback.
                let bubble = bubble
                    .media
                    .as_ref()
                    .and_then(|media| self.media_bubble(media, cx))
                    .unwrap_or(bubble);
                self.set_replying(&bubble, cx);
            }
        } else if !reached
            || (self.shown_items.len() != going.rows_at_reach && going.reaches < 4)
        {
            // Ask the chat to show back to it, with the messages
            // around it (the reach window carries context before
            // it and everything after). Asked again only when
            // the window grew without it -- a first ask made
            // before the chat finished opening, or under a
            // filter since cleared, used to strand the press
            // with the chat open at its latest message (fix464).
            if let Some(going) = self.going_to.as_mut() {
                going.reached = true;
                going.rows_at_reach = self.shown_items.len();
                going.reaches += 1;
                natizap_ui::log_note(&format!(
                    "go to message: reach {} id={id} rows={}",
                    going.reaches,
                    self.shown_items.len()
                ));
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
