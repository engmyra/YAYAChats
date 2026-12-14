//! Do Not Disturb in the window: its badge in the title bar, the chat
//! menu's letting a chat through, and its shortcut.

use std::collections::HashSet;

use gpui::{AppContext as _, Context, Entity, Window};
use natizap_chats::{ChatList, ChatListView, LetThroughToggled};
use natizap_notifications::{Focus, FocusBadge, ToggleDoNotDisturb};

use super::Root;

impl Root {
    /// Keeps the chat list told which chats get through `focus`, lets a
    /// chat through from its menu, and returns the title bar's badge.
    pub(super) fn follow_focus(
        focus: &Entity<Focus>,
        chats: &Entity<ChatList>,
        chat_list: &Entity<ChatListView>,
        cx: &mut Context<Self>,
    ) -> Entity<FocusBadge> {
        let tell = {
            let (focus, chats, list) = (focus.clone(), chats.clone(), chat_list.clone());
            move |cx: &mut Context<Self>| {
                let ids: HashSet<_> = focus
                    .read(cx)
                    .allowed()
                    .iter()
                    .map(|allowed| allowed.chat.clone())
                    .collect();
                let through = chats.read(cx).addresses_of(&ids);
                list.update(cx, |list, cx| list.set_let_through(through, cx));
                // The rail's moon lights with it.
                cx.notify();
            }
        };
        tell(cx);
        let on_focus = tell.clone();
        cx.observe(focus, move |_, _, cx| on_focus(cx)).detach();
        cx.observe(chats, move |_, _, cx| tell(cx)).detach();
        let letting = focus.clone();
        cx.subscribe(chat_list, move |_, _, toggled: &LetThroughToggled, cx| {
            letting.update(cx, |focus, cx| {
                focus.allow(
                    toggled.chat.clone(),
                    &toggled.title,
                    toggled.let_through,
                    cx,
                );
            });
        })
        .detach();
        let badge = focus.clone();
        cx.new(|cx| FocusBadge::new(badge, cx))
    }

    /// Turns Do Not Disturb on or off, from its shortcut.
    pub(super) fn toggle_focus(
        &mut self,
        _: &ToggleDoNotDisturb,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.shared.focus.update(cx, Focus::toggle);
    }
}
