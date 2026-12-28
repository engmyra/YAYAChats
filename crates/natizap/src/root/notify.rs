//! Tells the notifier what the user is looking at, which chats stay silent
//! and what chats and people are called, and opens the chat a notification
//! is about once the shell has shown the window.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::{Context, Entity, SharedString, Window};
use natizap_chats::{
    BubbleChatToggled, ChatList, ChatListView, ChatRow, ChatSoundToggled, ChatTone, ChatToneChosen,
    ChatToneFileChosen, PreviewHiddenToggled,
};
use natizap_messages::MessageLog;
use natizap_notifications::{Notifier, Tone};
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
        // In use means active AND presented: minimizing can leave
        // the window "active" on Windows while it shows nothing,
        // and a bubble chat then never bubbled. Visibility is
        // what minimizing and the tray change, as the azan card's
        // away test already knows.
        let focused = window.is_window_active() && window.visibility().is_visible();
        notifier.update(cx, |notifier, _| notifier.set_focused(focused));
        let focus = notifier.clone();
        cx.observe_window_activation(window, move |_, window, cx| {
            let focused = window.is_window_active() && window.visibility().is_visible();
            focus.update(cx, |notifier, _| notifier.set_focused(focused));
        })
        .detach();
        let focus = notifier.clone();
        cx.observe_window_visibility(window, move |_, visibility, window, cx| {
            let focused = window.is_window_active() && visibility.is_visible();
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
            let unread: HashMap<ChatId, u32> = rows()
                .chain(chats.locked().iter())
                .flat_map(|row| addresses(row).map(|id| (id, row.unread)))
                .collect();
            let names = Arc::clone(chats.names());
            directory.update(cx, |notifier, cx| {
                notifier.set_muted(muted);
                notifier.set_snoozed(snoozed);
                notifier.set_archived(archived);
                notifier.set_titles(titles, cx);
                notifier.set_unread(unread, cx);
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

    /// Keeps the chat list told which chats bubble their new
    /// messages, and turns it on or off from a chat's menu: the
    /// same kept choice the profile switch writes.
    pub(super) fn follow_bubble_chats(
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
                    .bubble_chats
                    .into_iter()
                    .collect();
                let bubbling = chats.read(cx).addresses_of(&ids);
                list.update(cx, |list, cx| list.set_bubble_chats(bubbling, cx));
            }
        };
        tell(cx);
        let on_notifier = tell.clone();
        cx.observe(notifier, move |_, _, cx| on_notifier(cx))
            .detach();
        cx.observe(chats, move |_, _, cx| tell(cx)).detach();
        let choosing = notifier.clone();
        cx.subscribe(chat_list, move |_, _, toggled: &BubbleChatToggled, cx| {
            choosing.update(cx, |notifier, cx| {
                notifier.set_bubble(&toggled.chat, &toggled.addresses, toggled.on, cx);
            });
        })
        .detach();
    }

    /// Keeps the chat list told which chats have their sound off
    /// and which tone each chat alone chimes with, and writes
    /// both from a chat's menu. Local to this computer, like a
    /// hidden preview; the phone knows nothing of it.
    pub(super) fn follow_chat_sound(
        notifier: &Entity<Notifier>,
        chats: &Entity<ChatList>,
        chat_list: &Entity<ChatListView>,
        cx: &mut Context<Self>,
    ) {
        let tell = {
            let (notifier, chats, list) = (notifier.clone(), chats.clone(), chat_list.clone());
            move |cx: &mut Context<Self>| {
                let preferences = notifier.read(cx).preferences();
                let off: HashSet<ChatId> = preferences.sound_off.into_iter().collect();
                let off = chats.read(cx).addresses_of(&off);
                let mut tones: HashMap<ChatId, ChatTone> = HashMap::new();
                for (chat, tone) in preferences.chat_tones {
                    let tone = match tone {
                        Tone::Bubble => ChatTone::Bubble,
                        Tone::Marimba => ChatTone::Marimba,
                        Tone::Soft => ChatTone::Soft,
                    };
                    let ids: HashSet<ChatId> = [chat].into_iter().collect();
                    for address in chats.read(cx).addresses_of(&ids) {
                        tones.insert(address, tone);
                    }
                }
                let mut files: HashMap<ChatId, std::path::PathBuf> = HashMap::new();
                for (chat, file) in preferences.chat_tone_files {
                    let ids: HashSet<ChatId> = [chat].into_iter().collect();
                    for address in chats.read(cx).addresses_of(&ids) {
                        files.insert(address, file.clone());
                    }
                }
                // The notifier decides by the same expanded set
                // the menu ticks by: kept under one address, a
                // chat arriving under its other alone still
                // stays silent, its card still showing.
                notifier.update(cx, |notifier, _| {
                    notifier.set_sound_off_addresses(off.clone());
                });
                list.update(cx, |list, cx| {
                    list.set_sound_off(off, cx);
                    list.set_chat_tones(tones, cx);
                    list.set_chat_tone_files(files, cx);
                });
            }
        };
        tell(cx);
        let on_notifier = tell.clone();
        cx.observe(notifier, move |_, _, cx| on_notifier(cx))
            .detach();
        cx.observe(chats, move |_, _, cx| tell(cx)).detach();
        let choosing = notifier.clone();
        cx.subscribe(chat_list, move |_, _, chosen: &ChatToneChosen, cx| {
            // Said in the log so a choice that never lands can
            // be told from one kept under an address the arrival
            // does not name: no line at all means the flyout
            // press never reached the action (fix393).
            natizap_ui::log_note(&format!(
                "chat tone chosen: chat={} tone={:?} addresses={}",
                chosen.chat.as_str(),
                chosen.tone,
                chosen.addresses.len()
            ));
            let tone = chosen.tone.map(|tone| match tone {
                ChatTone::Bubble => Tone::Bubble,
                ChatTone::Marimba => Tone::Marimba,
                ChatTone::Soft => Tone::Soft,
            });
            choosing.update(cx, |notifier, cx| {
                notifier.set_chat_tone(&chosen.chat, &chosen.addresses, tone, cx);
            });
        })
        .detach();
        let browsing = notifier.clone();
        cx.subscribe(chat_list, move |_, _, chosen: &ChatToneFileChosen, cx| {
            natizap_ui::log_note(&format!(
                "chat tone file chosen: chat={} file={} addresses={}",
                chosen.chat.as_str(),
                chosen.file.file_name().map_or_else(
                    || chosen.file.display().to_string(),
                    |name| { name.to_string_lossy().into_owned() }
                ),
                chosen.addresses.len()
            ));
            browsing.update(cx, |notifier, cx| {
                notifier.set_chat_tone_file(
                    &chosen.chat,
                    &chosen.addresses,
                    chosen.file.clone(),
                    cx,
                );
            });
        })
        .detach();
        let silencing = notifier.clone();
        cx.subscribe(chat_list, move |_, _, toggled: &ChatSoundToggled, cx| {
            natizap_ui::log_note(&format!(
                "chat sound chosen: chat={} sound={} addresses={}",
                toggled.chat.as_str(),
                if toggled.sound { "on" } else { "off" },
                toggled.addresses.len()
            ));
            silencing.update(cx, |notifier, cx| {
                notifier.set_sound_off(&toggled.chat, &toggled.addresses, !toggled.sound, cx);
            });
        })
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
