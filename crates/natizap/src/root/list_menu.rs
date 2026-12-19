//! What the chat list shows from the conversation, and what its
//! right-click menu changes beyond the list: the messages of a chat
//! cleared or deleted, and the open chat's header.

use gpui::{Context, Entity};
use natizap_chats::{ChatForgotten, ChatList, ChatListView};
use natizap_messages::{ConversationView, DraftsChanged, MessageLog};

use super::Root;

impl Root {
    /// Shows in the list what was written in each chat and not sent, as
    /// on the phone.
    pub(super) fn share_drafts(
        conversation: &Entity<ConversationView>,
        chat_list: &Entity<ChatListView>,
        cx: &mut Context<Self>,
    ) {
        let chat_list = chat_list.clone();
        cx.subscribe(conversation, move |_, _, DraftsChanged(drafts), cx| {
            chat_list.update(cx, |list, cx| list.set_drafts(drafts.clone(), cx));
        })
        .detach();
    }

    /// Forgets the messages of chats cleared or deleted from the list,
    /// closing a deleted one that is open, and keeps the open chat's
    /// header told whether it is muted, wherever that changed.
    pub(super) fn follow_list_menu(
        chat_list: &Entity<ChatListView>,
        chats: &Entity<ChatList>,
        messages: &Entity<MessageLog>,
        cx: &mut Context<Self>,
    ) {
        cx.subscribe(chat_list, |root, _, forgotten: &ChatForgotten, cx| {
            root.messages.update(cx, |messages, _| {
                messages.forget(&forgotten.addresses, forgotten.deleted);
            });
            if forgotten.deleted {
                root.close_chats(
                    |open| {
                        forgotten
                            .addresses
                            .iter()
                            .any(|address| open.addresses.contains(address))
                    },
                    cx,
                );
            }
        })
        .detach();

        let messages = messages.clone();
        cx.observe(chats, move |_, chats, cx| {
            let open_chats: Vec<_> = messages
                .read(cx)
                .open_chats()
                .map(|(pane, open)| (pane, open.id.clone(), open.muted))
                .collect();
            for (pane, id, was_muted) in open_chats {
                let list = chats.read(cx);
                let muted = list
                    .rows()
                    .iter()
                    .chain(list.archived().iter())
                    .find(|row| row.id == id)
                    .map(|row| row.muted);
                if let Some(muted) = muted.filter(|muted| *muted != was_muted) {
                    messages.update(cx, |log, cx| log.set_muted(pane, muted, cx));
                }
            }
        })
        .detach();
    }
}
