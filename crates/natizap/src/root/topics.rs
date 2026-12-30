//! The Topics place on the rail (fix466): saved messages by topic,
//! and a saved message's arrow opening its chat at that bubble.

use gpui::{AppContext as _, Context, Window};
use natizap_messages::{TopicMessageOpened, TopicsPane};

use super::{Place, Root};

impl Root {
    /// Shows the Topics place in place of the chat list.
    pub(super) fn show_topics_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.places.topics.is_none() {
            let book = self.topics.clone();
            let pane = cx.new(|cx| TopicsPane::new(book.clone(), window, cx));
            let detail = cx.new(|cx| TopicsPane::detail(book, window, cx));
            let titles = self.chats.read(cx).titles();
            pane.update(cx, |pane, cx| pane.set_titles(titles.clone(), cx));
            detail.update(cx, |pane, cx| pane.set_titles(titles, cx));
            let naming = pane.clone();
            let naming_detail = detail.clone();
            cx.observe(&self.chats, move |_, chats, cx| {
                let titles = chats.read(cx).titles();
                naming.update(cx, |pane, cx| pane.set_titles(titles.clone(), cx));
                naming_detail.update(cx, |pane, cx| pane.set_titles(titles, cx));
            })
            .detach();
            let rows = self.chats.clone();
            cx.subscribe(&detail, move |root, _, opened: &TopicMessageOpened, cx| {
                let addresses = rows
                    .read(cx)
                    .rows()
                    .iter()
                    .chain(rows.read(cx).archived().iter())
                    .chain(rows.read(cx).snoozed().iter())
                    .chain(rows.read(cx).locked().iter())
                    .find(|row| row.id == opened.chat || row.addresses.contains(&opened.chat))
                    .map_or_else(|| vec![opened.chat.clone()], |row| row.addresses.to_vec());
                root.place = Place::Chats;
                root.focused_view().update(cx, |conversation, cx| {
                    conversation.go_to(opened.message_id.clone().into(), opened.sent_at, addresses, cx);
                });
                cx.notify();
            })
            .detach();
            self.places.topics = Some(pane);
            self.places.topics_detail = Some(detail);
        }
        self.own_shown = false;
        self.place = Place::Topics;
        cx.notify();
    }
}
