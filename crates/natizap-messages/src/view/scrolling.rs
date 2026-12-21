//! Where the conversation is scrolled to: kept on the same message when
//! the chat's messages are read again, followed to the end only when it
//! sat there, and a button back to the latest messages once scrolled up.

use std::collections::HashMap;
use std::sync::Arc;

use chrono::NaiveDate;
use gpui::prelude::*;
use gpui::{Context, Div, ListOffset, ListState, Pixels, SharedString, div};
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{Button, ButtonSize, ButtonVariant, Icon, Tr as _};

use super::ConversationView;
use crate::day::day_pill;
use crate::items::Item;

/// Where each chat left on screen was scrolled to, so it opens there
/// again, as in Telegram.
#[derive(Debug, Default)]
pub(super) struct Places {
    /// The message at the top of each chat left scrolled up, and how far
    /// into it the view started.
    left: HashMap<SharedString, (SharedString, Pixels)>,
    /// The place the chat just opened goes back to, once its messages are
    /// read.
    pending: Option<(SharedString, Pixels)>,
}

impl ConversationView {
    /// Remembers where chat `left` was scrolled to, and makes chat
    /// `opened` go back to where it was left, if it was left scrolled up.
    pub(super) fn swap_places(
        &mut self,
        left: Option<SharedString>,
        opened: Option<&SharedString>,
    ) {
        if let Some(left) = left {
            let place = self.away_from_end.then(|| self.top_message()).flatten();
            match place {
                Some(place) => self.places.left.insert(left, place),
                None => self.places.left.remove(&left),
            };
        }
        self.places.pending = opened.and_then(|opened| self.places.left.remove(opened));
    }

    /// Hears the list scroll, to show the way back to the latest messages
    /// only while it is away from them.
    pub(super) fn watch_scroll(messages: &ListState, cx: &mut Context<Self>) {
        let view = cx.weak_entity();
        // The list is still busy scrolling when it calls this: what it says
        // in the event is all that may be read, not the list itself.
        messages.set_scroll_handler(move |event, _, cx| {
            let away = event.visible_range.end < event.count;
            let at_top = event.visible_range.start == 0 && event.count > 0;
            let _ = view.update(cx, |view, cx| {
                if view.away_from_end != away {
                    view.away_from_end = away;
                }
                if at_top {
                    view.reached_top(cx);
                }
                // The day pinned on top follows every scroll.
                cx.notify();
            });
        });
    }

    /// Shows `items`, the open chat's messages read again. In the same chat
    /// scrolled up, the message at the top stays where it was; at the end,
    /// or in another chat, the list starts at the latest message.
    ///
    /// Whether it is scrolled up is what the scroll handler last saw, not
    /// `ListState::is_scrolled_to_end`: that knows nothing while any
    /// message above has not been drawn yet, as in any long chat, and a
    /// voice note downloaded far up then threw the view to the end.
    pub(super) fn refill(&mut self, items: Arc<[Item]>, same_chat: bool) {
        // A chat that was blank here and has just been filled from the
        // phone (asked back from just after its latest message) opens
        // scrolled to that latest message, in place at the end, not
        // wherever a place left in another chat or an unread marker
        // would put it.
        let filled_blank = same_chat && self.shown_items.is_empty() && !items.is_empty();
        let kept = (same_chat && self.away_from_end && !filled_blank)
            .then(|| self.top_message())
            .flatten();
        // A day's heading on top stays there, not only the message under it.
        let top = self.messages.logical_scroll_top();
        let day_on_top =
            kept.is_some() && matches!(self.shown_items.get(top.item_ix), Some(Item::Day(_)));
        // The chat's messages are read after it opens; a place left in
        // older messages than those read is given up.
        let returning = if items.is_empty() {
            None
        } else {
            self.places.pending.take()
        };
        // A chat with unread messages opens where they start, as on the
        // phone, rather than where it was left.
        let first_unread = (!filled_blank)
            .then(|| self.unread.place(&items))
            .flatten()
            .map(|first| (first, Pixels::ZERO));
        let kept = kept
            .or(first_unread.clone())
            .or_else(|| (!filled_blank).then_some(returning).flatten());
        // Same chat read again (restore/history chunks, receipts,
        // media landing): splice only the changed middle. A full
        // reset threw away every measured height and the scroll
        // anchor on each reread, so the page flapped up/down and
        // the scrollbar jumped while sync was busy.
        if same_chat && !self.shown_items.is_empty() {
            let (start, old_end, new_end) = changed_span(&self.shown_items, &items);
            if start < old_end || start < new_end {
                self.messages.splice(start..old_end, new_end - start);
            }
        } else {
            self.messages.reset(items.len());
        }
        if let Some((id, offset_in_item)) = kept
            && let Some(item_ix) = position(&items, &id)
        {
            // Unread messages that start a day open under its heading, so
            // the day shows above the band rather than pinned over it.
            let (item_ix, offset_in_item) = match first_unread {
                Some((ref first, _)) if *first == id => {
                    (day_heading_above(&items, item_ix), offset_in_item)
                }
                _ if day_on_top && day_heading_above(&items, item_ix) < item_ix => {
                    (item_ix - 1, top.offset_in_item)
                }
                _ => (item_ix, offset_in_item),
            };
            self.messages.scroll_to(ListOffset {
                item_ix,
                offset_in_item,
            });
            self.away_from_end = true;
        } else {
            self.away_from_end = false;
            if filled_blank {
                self.messages.scroll_to_end();
            }
        }
        self.shown_items = items;
    }

    /// The message at the top of the view, and how far into it the view
    /// starts; the first message below a day's heading when one is there.
    fn top_message(&self) -> Option<(SharedString, Pixels)> {
        let top = self.messages.logical_scroll_top();
        self.shown_items
            .iter()
            .enumerate()
            .skip(top.item_ix)
            .find_map(|(index, item)| match item {
                Item::Bubble(bubble) => Some((
                    bubble.id.clone(),
                    if index == top.item_ix {
                        top.offset_in_item
                    } else {
                        Pixels::ZERO
                    },
                )),
                Item::Day(_) | Item::PinnedNotice(_) | Item::Note(_) => None,
            })
    }

    /// The day the messages at the top are from, pinned over them `below`
    /// the glass there while scrolled up, when their own heading has
    /// scrolled away.
    pub(super) fn day_heading(&self, below: Pixels, cx: &Context<Self>) -> Option<Div> {
        if !self.away_from_end {
            return None;
        }
        // Read as drawn: the range a scroll event reports lags behind.
        let top = self.messages.logical_scroll_top();
        if self
            .shown_items
            .get(top.item_ix)
            .is_some_and(|item| self.unread.in_sight_at_top(item, top.offset_in_item))
        {
            return None;
        }
        let day = day_above(&self.shown_items, top.item_ix)?;
        Some(
            div()
                .absolute()
                .top(below)
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(day_pill(day, cx).map(|pill| cx.theme().glass_low(pill))),
        )
    }

    /// The round button back to the latest messages, while scrolled up.
    pub(super) fn latest_button(&self, cx: &mut Context<Self>) -> Option<Div> {
        self.away_from_end.then(|| {
            div().absolute().bottom_4().right_6().child(
                Button::new("to-latest")
                    .icon(Icon::ArrowDown)
                    .variant(ButtonVariant::Secondary)
                    .size(ButtonSize::Large)
                    .round()
                    .tooltip(cx.tr("Latest messages"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.messages.scroll_to_end();
                        this.away_from_end = false;
                        cx.notify();
                    })),
            )
        })
    }
}

/// Identity of an item for diffing rereads: same identity, same
/// rendered height, so its measured size can stand.
fn item_key(item: &Item) -> String {
    match item {
        Item::Day(day) => format!("day:{day}"),
        Item::Bubble(bubble) => format!("bubble:{bubble:?}"),
        Item::PinnedNotice(notice) => format!("pin:{notice:?}"),
        Item::Note(note) => format!("note:{note:?}"),
    }
}

/// The changed middle between two readings: common prefix and
/// suffix by identity stand, `(start, old_end, new_end)` splices.
fn changed_span(old: &[Item], new: &[Item]) -> (usize, usize, usize) {
    let mut start = 0;
    while start < old.len()
        && start < new.len()
        && item_key(&old[start]) == item_key(&new[start])
    {
        start += 1;
    }
    let (mut old_end, mut new_end) = (old.len(), new.len());
    while old_end > start
        && new_end > start
        && item_key(&old[old_end - 1]) == item_key(&new[new_end - 1])
    {
        old_end -= 1;
        new_end -= 1;
    }
    (start, old_end, new_end)
}

/// The day of the item at `top`, unless it is that day's heading, on
/// screen already.
fn day_above(items: &[Item], top: usize) -> Option<NaiveDate> {
    match items.get(top)? {
        Item::Day(_) | Item::PinnedNotice(_) | Item::Note(_) => None,
        Item::Bubble(_) | Item::PinnedNotice(_) | Item::Note(_) => {
            items[..top].iter().rev().find_map(|item| match item {
                Item::Day(day) => Some(*day),
                Item::Bubble(_) | Item::PinnedNotice(_) | Item::Note(_) => None,
            })
        }
    }
}

/// The heading of the day item `index` starts, or else `index` itself.
fn day_heading_above(items: &[Item], index: usize) -> usize {
    match index.checked_sub(1).and_then(|above| items.get(above)) {
        Some(Item::Day(_)) => index - 1,
        _ => index,
    }
}

fn position(items: &[Item], id: &str) -> Option<usize> {
    items
        .iter()
        .position(|item| matches!(item, Item::Bubble(bubble) if bubble.holds(id)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{chat_items, text_message};

    #[test]
    fn pins_the_day_of_the_top_message_once_its_heading_is_gone() {
        // Two days apart: [day] bubble [day] bubble bubble.
        let items = chat_items(&[
            text_message("1", 1_000_000, false, "hi"),
            text_message("2", 1_200_000, true, "hello"),
            text_message("3", 1_200_060, false, "how are you?"),
        ]);
        let Some(Item::Day(second_day)) = items.get(2) else {
            panic!("the second day has a heading");
        };
        assert_eq!(day_above(&items, 0), None);
        assert_eq!(day_above(&items, 2), None);
        assert_eq!(day_above(&items, 4).as_ref(), Some(second_day));
    }

    #[test]
    fn reread_splices_only_the_changed_middle() {
        let old = chat_items(&[
            text_message("1", 1_000_000, false, "hi"),
            text_message("2", 1_000_060, true, "hello"),
        ]);
        let new = chat_items(&[
            text_message("1", 1_000_000, false, "hi"),
            text_message("2", 1_000_060, true, "hello"),
            text_message("3", 1_000_120, false, "again"),
        ]);
        // [day, 1, 2] -> [day, 1, 2, 3]: only the append splices.
        assert_eq!(changed_span(&old, &new), (3, 3, 4));
        assert_eq!(changed_span(&old, &old), (3, 3, 3));
    }

    #[test]
    fn unread_messages_that_start_a_day_open_under_its_heading() {
        // [day] bubble [day] bubble bubble.
        let items = chat_items(&[
            text_message("1", 1_000_000, false, "hi"),
            text_message("2", 1_200_000, false, "hello"),
            text_message("3", 1_200_060, false, "how are you?"),
        ]);
        assert_eq!(day_heading_above(&items, 3), 2);
        assert_eq!(day_heading_above(&items, 4), 4);
        assert_eq!(day_heading_above(&items, 1), 0);
    }
}
