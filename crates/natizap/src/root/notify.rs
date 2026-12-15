//! Tells the notifier what the user is looking at, which chats stay silent
//! and what chats and people are called, and opens the chat a notification
//! is about once the shell has shown the window.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::{Context, Entity, SharedString, Window};
use natizap_chats::{ChatList, ChatListView, ChatRow, PreviewHiddenToggled};
use natizap_messages::MessageLog;
use natizap_notifications::Notifier;
use natizap_protocol::ChatId;

use super::Root;

impl Root {
    /// Keeps `notifier` told of the window's focus, the open chat, the
    /// chats muted or archived, and everyone's names.
    pub(super) fn feed_notifier(
        notifier: &Entity<Notifier>,
        chats: &Entity<ChatList>,
        messages: &Entity<MessageLog>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focused = window.is_window_active();
        notifier.update(cx, |notifier, _| notifier.set_focused(focused));
        let focus = notifier.clone();
        cx.observe_window_activation(window, move |_, window, cx| {
            let focused = window.is_window_active();
            focus.update(cx, |notifier, _| notifier.set_focused(focused));
        })
        .detach();

        let open = notifier.clone();
        cx.observe(messages, move |_, messages, cx| {
            let addresses: HashSet<ChatId> = messages
                .read(cx)
                .open_chats()
                .flat_map(|(_, chat)| chat.addresses.iter().chain([&chat.id]))
                .cloned()
                .collect();
            open.update(cx, |notifier, _| notifier.set_open(addresses));
        })
        .detach();

        let directory = notifier.clone();
        cx.observe(chats, move |_, chats, cx| {
            let chats = chats.read(cx);
            let rows = || {
                chats
                    .rows()
                    .iter()
                    .chain(chats.archived().iter())
                    .chain(chats.snoozed().iter())
            };
            // Muted chats stay silent unless a message holds an
            // alert word; archived unless a mention is allowed;
            // snoozed ones stay silent either
            // way, alert words included. Locked chats count for
            // muting and snoozing as any other, so a muted locked
            // chat does not speak up namelessly.
            let muted: HashSet<ChatId> = rows()
                .filter(|row| row.muted)
                .chain(chats.locked().iter().filter(|row| row.muted))
                .flat_map(addresses)
                .collect();
            let snoozed: HashSet<ChatId> = chats
                .snoozed()
                .iter()
                .chain(
                    chats
                        .locked()
                        .iter()
                        .filter(|row| row.snoozed_until.is_some()),
                )
                .flat_map(addresses)
                .collect();
            let archived: HashSet<ChatId> = chats.archived().iter().flat_map(addresses).collect();
            let titles: HashMap<ChatId, SharedString> = rows()
                .flat_map(|row| addresses(row).map(|id| (id, row.title.clone())))
                .collect();
            let names = Arc::clone(chats.names());
            directory.update(cx, |notifier, _| {
                notifier.set_muted(muted);
                notifier.set_snoozed(snoozed);
                notifier.set_archived(archived);
                notifier.set_titles(titles);
                notifier.set_names(names);
            });
        })
        .detach();
    }

    /// Keeps the chat list told which chats hide their notification
    /// preview, and hides or shows it from a chat's menu.
    pub(super) fn follow_preview_hidden(
        notifier: &Entity<Notifier>,
        chats: &Entity<ChatList>,
        chat_list: &Entity<ChatListView>,
        cx: &mut Context<Self>,
    ) {
        let tell = {
            let (notifier, chats, list) = (notifier.clone(), chats.clone(), chat_list.clone());
            move |cx: &mut Context<Self>| {
                let ids: HashSet<ChatId> = notifier
                    .read(cx)
                    .preferences()
                    .preview_hidden
                    .into_iter()
                    .collect();
                let hidden = chats.read(cx).addresses_of(&ids);
                list.update(cx, |list, cx| list.set_preview_hidden(hidden, cx));
            }
        };
        tell(cx);
        let on_notifier = tell.clone();
        cx.observe(notifier, move |_, _, cx| on_notifier(cx))
            .detach();
        cx.observe(chats, move |_, _, cx| tell(cx)).detach();
        let hiding = notifier.clone();
        cx.subscribe(
            chat_list,
            move |_, _, toggled: &PreviewHiddenToggled, cx| {
                hiding.update(cx, |notifier, cx| {
                    notifier.set_preview_hidden(
                        &toggled.chat,
                        &toggled.addresses,
                        toggled.hidden,
                        cx,
                    );
                });
            },
        )
        .detach();
    }

    /// Opens the chat a clicked notification was about.
    pub(crate) fn open_notified(&mut self, chat: &ChatId, cx: &mut Context<Self>) {
        let title = chat
            .phone_number()
            .unwrap_or_else(|| chat.as_str().to_owned());
        self.chat_with(chat, title.into(), cx);
    }
}

/// Every address `row`'s chat is known under.
fn addresses(row: &ChatRow) -> impl Iterator<Item = ChatId> + '_ {
    row.addresses.iter().chain([&row.id]).cloned()
}
