//! Moving through the chat list from the keyboard: the next or previous
//! chat, the next one with unread messages, or the one at a place.

use std::collections::{HashMap, HashSet};

use gpui::{Action, App, Context, ScrollStrategy, actions};
use natizap_protocol::ChatId;

use super::ChatListView;
use crate::filters::narrowed;
use crate::list::ChatRow;

actions!(
    chats,
    [
        /// Opens the chat above the open one in the list.
        PreviousChat,
        /// Opens the chat below the open one in the list.
        NextChat,
        /// Opens the next chat with unread messages, going round.
        NextUnreadChat
    ]
);

/// Opens the chat at this place in the list, counting from 1.
#[derive(Debug, Clone, PartialEq, Eq, Action)]
#[action(namespace = chats, no_json)]
pub struct ChatAt(pub usize);

/// Where to move in the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatStep {
    Previous,
    Next,
    NextUnread,
    /// The place, counting from 1.
    At(usize),
}

impl From<&PreviousChat> for ChatStep {
    fn from(_: &PreviousChat) -> Self {
        Self::Previous
    }
}

impl From<&NextChat> for ChatStep {
    fn from(_: &NextChat) -> Self {
        Self::Next
    }
}

impl From<&NextUnreadChat> for ChatStep {
    fn from(_: &NextUnreadChat) -> Self {
        Self::NextUnread
    }
}

impl From<&ChatAt> for ChatStep {
    fn from(place: &ChatAt) -> Self {
        Self::At(place.0)
    }
}

impl ChatListView {
    /// Opens the chat `step` leads to among those the list shows, as if
    /// it were clicked, and scrolls to it; nothing happens past either
    /// end.
    pub fn step(&mut self, step: ChatStep, cx: &mut Context<Self>) {
        let rows = self.shown_rows(cx);
        let Some(index) = target(&rows, self.selected.as_ref(), step) else {
            return;
        };
        self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
        if let Some(row) = rows.get(index).cloned() {
            self.select(row, cx);
        }
    }

    /// The chats the list shows, top to bottom: the archive's or the
    /// rest, narrowed by the chip and the search.
    pub(super) fn shown_rows(&self, cx: &App) -> Vec<ChatRow> {
        let list = self.list.read(cx);
        let query = self.search.read(cx).text();
        // Locked chats stay in the list they belong in, among the
        // rest in their place by pin and latest message; only their
        // preview hides and opening them asks for the password.
        let mut source: Vec<ChatRow> = self.folder.rows(list).iter().cloned().collect();
        for locked in list.locked().iter().filter(|row| match self.folder {
            super::folders::Folder::Archive => row.archived,
            super::folders::Folder::Snoozed => !row.archived && row.snoozed_until.is_some(),
            super::folders::Folder::Chats => !row.archived && row.snoozed_until.is_none(),
        }) {
            let at = source
                .iter()
                .position(|row| {
                    (locked.pinned && !row.pinned)
                        || (locked.pinned == row.pinned && locked.sent_at > row.sent_at)
                })
                .unwrap_or(source.len());
            source.insert(at, locked.clone());
        }
        // A chat with a draft stands where its draft's time puts it,
        // as if a message had been sent then; without the draft it
        // falls back to its last message's place.
        let source = draft_order(source, &self.drafts, &self.unlocked);
        let mut rows = narrowed(&source, self.filter, query);
        // A search also answers to the notes kept about a contact:
        // their notes, tags and company find the chat.
        if !query.trim().is_empty() {
            // Set lookup, not a scan per row (fix409 O(n^2)).
            let shown: HashSet<ChatId> = rows.iter().map(|row| row.id.clone()).collect();
            for row in &source {
                if !shown.contains(&row.id)
                    && self.filter.keeps(row)
                    && list.crm_matches(&row.addresses, query)
                {
                    rows.push(row.clone());
                }
            }
        }
        match &self.active_label {
            // A label renamed or deleted on the phone leaves no pill
            // to unclick, so a name no label holds narrows nothing.
            Some(name) if list.labels().get(name).is_some() => rows
                .into_iter()
                .filter(|row| {
                    list.labels().carries(&row.addresses, name)
                        || list.labels().carries(std::slice::from_ref(&row.id), name)
                })
                .collect(),
            _ => rows,
        }
    }
}

/// `rows` with each chat holding a draft moved to where the draft's
/// time puts it among the rest, newest draft first. Pinned chats stay
/// in the pinned group and locked-shut chats keep their places, so a
/// draft never lifts a chat past either. A draft no newer than the
/// chat's last message moves nothing.
fn draft_order(
    rows: Vec<ChatRow>,
    drafts: &HashMap<ChatId, (gpui::SharedString, i64)>,
    unlocked: &HashSet<ChatId>,
) -> Vec<ChatRow> {
    let draft_at = |row: &ChatRow| {
        row.addresses
            .iter()
            .chain([&row.id])
            .filter_map(|address| drafts.get(address))
            .map(|(_, at)| *at)
            .max()
    };
    let shut = |row: &ChatRow| {
        row.locked
            && !row
                .addresses
                .iter()
                .chain([&row.id])
                .any(|address| unlocked.contains(address))
    };
    let (mut moved, mut rest): (Vec<ChatRow>, Vec<ChatRow>) = rows.into_iter().partition(|row| {
        !shut(row) && draft_at(row).is_some_and(|at| at > row.sent_at.unwrap_or(0))
    });
    if moved.is_empty() {
        return rest;
    }
    moved.sort_by_key(|row| std::cmp::Reverse(draft_at(row).unwrap_or(0)));
    for row in moved {
        let at = draft_at(&row).unwrap_or(0);
        let place = rest
            .iter()
            .position(|other| {
                !shut(other)
                    && if row.pinned {
                        // Top of the pinned group, below any pinned
                        // chat whose draft is newer.
                        !other.pinned || draft_at(other).is_none_or(|other_at| other_at < at)
                    } else {
                        !other.pinned
                            && other.sent_at.unwrap_or(0).max(draft_at(other).unwrap_or(0)) < at
                    }
            })
            .unwrap_or(rest.len());
        rest.insert(place, row);
    }
    rest
}

/// Where in `rows` `step` leads from the chat `open`: nowhere past either
/// end, nor to the chat already open.
fn target(rows: &[ChatRow], open: Option<&ChatId>, step: ChatStep) -> Option<usize> {
    let at = open.and_then(|open| rows.iter().position(|row| row.id == *open));
    let index = match (step, at) {
        (ChatStep::Next | ChatStep::Previous, None) => Some(0),
        (ChatStep::Next, Some(at)) => Some(at + 1),
        (ChatStep::Previous, Some(at)) => at.checked_sub(1),
        (ChatStep::At(place), _) => place.checked_sub(1),
        (ChatStep::NextUnread, at) => {
            let start = at.map_or(0, |at| at + 1);
            (0..rows.len())
                .map(|offset| (start + offset) % rows.len())
                .find(|index| {
                    let row = &rows[*index];
                    Some(*index) != at && (row.unread > 0 || row.marked_unread)
                })
        }
    }?;
    (index < rows.len() && Some(index) != at).then_some(index)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn row(id: &str, unread: u32) -> ChatRow {
        ChatRow {
            id: ChatId::new(id),
            addresses: Arc::from([ChatId::new(id)]),
            title: id.to_owned().into(),
            preview: None,
            said: None,
            preview_kind: None,
            looked_up: false,
            sent_at: None,
            preview_id: None,
            preview_from_me: false,
            preview_text: None,
            preview_author: None,
            preview_author_id: None,
            preview_deleted: false,
            preview_delivery: None,
            unread,
            marked_unread: false,
            pinned: false,
            favorite: false,
            muted: false,
            mute: None,
            verified: false,
            business: false,
            disappearing: None,
            auto_download: None,
            snoozed_until: None,
            blurred: false,
            locked: false,
            archived: false,
        }
    }

    fn sent(id: &str, sent_at: i64, pinned: bool) -> ChatRow {
        ChatRow {
            sent_at: Some(sent_at),
            pinned,
            ..row(id, 0)
        }
    }

    fn drafts_of(entries: &[(&str, i64)]) -> HashMap<ChatId, (gpui::SharedString, i64)> {
        entries
            .iter()
            .map(|(id, at)| (ChatId::new(id), ("draft".into(), *at)))
            .collect()
    }

    fn ids(rows: &[ChatRow]) -> Vec<&str> {
        rows.iter().map(|row| row.id.as_str()).collect()
    }

    #[test]
    fn a_draft_lifts_its_chat_and_clearing_it_lets_it_fall_back() {
        let rows = vec![
            sent("a", 300, false),
            sent("b", 200, false),
            sent("c", 100, false),
        ];
        let lifted = draft_order(rows.clone(), &drafts_of(&[("c", 400)]), &HashSet::new());
        assert_eq!(ids(&lifted), ["c", "a", "b"]);
        // No draft: the last messages order them again.
        let back = draft_order(rows, &HashMap::new(), &HashSet::new());
        assert_eq!(ids(&back), ["a", "b", "c"]);
    }

    #[test]
    fn drafts_order_by_their_time_and_old_drafts_move_nothing() {
        let rows = vec![
            sent("a", 300, false),
            sent("b", 200, false),
            sent("c", 100, false),
        ];
        let both = draft_order(
            rows.clone(),
            &drafts_of(&[("b", 500), ("c", 600)]),
            &HashSet::new(),
        );
        assert_eq!(ids(&both), ["c", "b", "a"]);
        let old = draft_order(rows, &drafts_of(&[("c", 50)]), &HashSet::new());
        assert_eq!(ids(&old), ["a", "b", "c"]);
    }

    #[test]
    fn a_draft_never_lifts_a_chat_past_the_pinned_or_locked() {
        let mut locked = sent("l", 250, false);
        locked.locked = true;
        let rows = vec![
            sent("p", 10, true),
            sent("a", 300, false),
            locked,
            sent("c", 100, false),
        ];
        let lifted = draft_order(rows, &drafts_of(&[("c", 400), ("l", 500)]), &HashSet::new());
        assert_eq!(ids(&lifted), ["p", "c", "a", "l"]);
    }

    fn rows() -> Vec<ChatRow> {
        vec![row("a", 0), row("b", 3), row("c", 0), row("d", 1)]
    }

    fn from(open: &str, step: ChatStep) -> Option<usize> {
        target(&rows(), Some(&ChatId::new(open)), step)
    }

    #[test]
    fn steps_to_the_neighbours_but_not_past_the_ends() {
        assert_eq!(from("b", ChatStep::Next), Some(2));
        assert_eq!(from("b", ChatStep::Previous), Some(0));
        assert_eq!(from("a", ChatStep::Previous), None);
        assert_eq!(from("d", ChatStep::Next), None);
    }

    #[test]
    fn with_no_chat_open_starts_at_the_top() {
        assert_eq!(target(&rows(), None, ChatStep::Next), Some(0));
        assert_eq!(target(&rows(), None, ChatStep::NextUnread), Some(1));
    }

    #[test]
    fn next_unread_goes_round_the_list() {
        assert_eq!(from("b", ChatStep::NextUnread), Some(3));
        assert_eq!(from("d", ChatStep::NextUnread), Some(1));
        let one_unread = [row("a", 0), row("b", 2)];
        assert_eq!(
            target(&one_unread, Some(&ChatId::new("b")), ChatStep::NextUnread),
            None
        );
    }

    #[test]
    fn a_place_counts_from_one() {
        assert_eq!(from("a", ChatStep::At(3)), Some(2));
        assert_eq!(from("a", ChatStep::At(9)), None);
        assert_eq!(from("a", ChatStep::At(0)), None);
    }
}
