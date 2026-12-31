//! The Topics place on the rail (fix466): saved messages by topic,
//! and a saved message's arrow opening its chat at that bubble.

use gpui::prelude::*;
use gpui::{AppContext as _, Context, Window};
use natizap_chats::{ChatPicker, ChatsPicked, PickerDismissed};
use natizap_ui::Tr as _;
use natizap_messages::{
    TopicItemForward, TopicMessageOpened, TopicPreviewOpened, TopicReminderSet, TopicSummaryShare,
    TopicsPane,
};

use super::{Place, Root};

impl Root {
    /// Shows the Topics place in place of the chat list.
    pub(super) fn show_topics_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.places.topics.is_none() {
            let book = self.topics.clone();
            let pane = cx.new(|cx| TopicsPane::new(book.clone(), window, cx));
            let detail = cx.new(|cx| TopicsPane::detail(book.clone(), window, cx));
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
            // A topic item's reminder rings through the message
            // reminder clock and notification (fix484).
            let messages = self.messages.clone();
            cx.subscribe(&book, move |_, _, set: &TopicReminderSet, cx| {
                messages.update(cx, |log, cx| {
                    log.remind_in_chat(
                        set.chat.clone(),
                        set.message_id.clone(),
                        set.summary.clone(),
                        set.at,
                        cx,
                    );
                });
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
            // A wallet item's Forward button (fix501) forwards
            // the original message through the chat picker.
            let forward_messages = self.messages.clone();
            cx.subscribe(&detail, move |_, _, forward: &TopicItemForward, cx| {
                forward_messages.update(cx, |log, cx| {
                    log.forward_saved(forward.chat.clone(), forward.message_ids.clone(), cx);
                });
            })
            .detach();
            // A wallet Preview (fix508) opens the viewer over
            // the Wallet itself (fix510): this album's photos
            // only, or just this file; the place stays Wallet,
            // so closing it returns here, never to Chats.
            let preview_rows = self.chats.clone();
            cx.subscribe(&detail, move |root, _, preview: &TopicPreviewOpened, cx| {
                let addresses = preview_rows
                    .read(cx)
                    .rows()
                    .iter()
                    .chain(preview_rows.read(cx).archived().iter())
                    .chain(preview_rows.read(cx).snoozed().iter())
                    .chain(preview_rows.read(cx).locked().iter())
                    .find(|row| row.id == preview.chat || row.addresses.contains(&preview.chat))
                    .map_or_else(|| vec![preview.chat.clone()], |row| row.addresses.to_vec());
                root.focused_view().update(cx, |conversation, cx| {
                    conversation.view_saved(
                        preview.message_ids.clone(),
                        preview.at.clone(),
                        addresses,
                        cx,
                    );
                });
                cx.notify();
            })
            .detach();
            // Share a topic summary through the chat picker
            // (fix489), sent as one message to each picked chat.
            cx.subscribe_in(
                &detail,
                window,
                move |root, detail, share: &TopicSummaryShare, window, cx| {
                    let text = share.text.clone();
                    let (chats, pictures) = (root.chats.clone(), root.pictures.clone());
                    let picker = cx.new(|cx| {
                        ChatPicker::new(cx.tr("Share to"), chats, pictures, window, cx)
                    });
                    let (messages, shown) = (root.messages.clone(), detail.clone());
                    cx.subscribe(&picker, move |root, _, picked: &ChatsPicked, cx| {
                        root.picker = None;
                        let (messages, shown, text) =
                            (messages.clone(), shown.clone(), text.clone());
                        let picked_chats = picked.chats.clone();
                        cx.spawn(async move |_, cx| {
                            let (mut sent, mut failed) = (0_usize, 0_usize);
                            for chat in picked_chats {
                                let sending = cx.update(|cx| {
                                    messages.update(cx, |log, cx| {
                                        log.send_to(chat.clone(), text.clone(), cx)
                                    })
                                });
                                match sending.await {
                                    Ok(_) => sent += 1,
                                    Err(_) => failed += 1,
                                }
                            }
                            let _ = shown.update(cx, |pane, cx| {
                                pane.share_done(sent, failed, cx)
                            });
                        })
                        .detach();
                        cx.notify();
                    })
                    .detach();
                    cx.subscribe(&picker, |root, _, _: &PickerDismissed, cx| {
                        root.picker = None;
                        cx.notify();
                    })
                    .detach();
                    root.picker = Some(picker);
                    cx.notify();
                },
            )
            .detach();
            // The wallet Preview viewer lives in the focused
            // conversation view; its opening/closing must
            // redraw the Wallet area that hosts it (fix510).
            let preview_view = self.focused_view();
            cx.observe(&preview_view, |_, _, cx| cx.notify()).detach();
            self.places.topics = Some(pane);
            self.places.topics_detail = Some(detail);
        }
        self.own_shown = false;
        self.place = Place::Topics;
        cx.notify();
    }
}
