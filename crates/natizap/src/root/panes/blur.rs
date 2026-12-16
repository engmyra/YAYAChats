//! The privacy blur told to the list and each pane: how much the
//! settings hide, everything while the panic shortcut holds, and a
//! chat blurred on its own whatever the setting says.

use gpui::Context;
use natizap_protocol::ChatId;

use crate::root::Root;

impl Root {
    /// Tells the chat list and every pane's conversation what the
    /// privacy blur hides now. Told on every draw, as the tiling is:
    /// each side keeps it only while it changes, and a chat opening, a
    /// per-chat blur toggling or the panic shortcut all land here
    /// without another wire to follow.
    pub(in crate::root) fn tell_blur(&self, cx: &mut Context<Self>) {
        let (mode, panic) = {
            let lock = self.shared.lock.read(cx);
            (lock.blur_mode(), lock.panic_blur())
        };
        self.chat_list
            .update(cx, |list, cx| list.set_blur(mode, panic, cx));
        for (id, view) in &self.panes.views {
            let own = self
                .messages
                .read(cx)
                .open_chat(self.pane(*id))
                .is_some_and(|chat| self.chat_blurred(&chat.id, cx));
            let name = panic || mode.obscures_names() || own;
            let messages = panic || mode.obscures_messages() || own;
            view.update(cx, |view, cx| view.set_blur(name, messages, cx));
        }
    }

    /// Whether the chat `id` is blurred on its own, by any address it
    /// goes by.
    pub(super) fn chat_blurred(&self, id: &ChatId, cx: &Context<Self>) -> bool {
        let list = self.chats.read(cx);
        list.rows()
            .iter()
            .chain(list.archived().iter())
            .chain(list.snoozed().iter())
            .chain(list.locked().iter())
            .any(|row| row.blurred && (row.id == *id || row.addresses.contains(id)))
    }

    /// Whether a chat's name hides now: the panic blur, the setting, or
    /// the chat blurred on its own.
    pub(super) fn name_blurred(&self, id: &ChatId, cx: &Context<Self>) -> bool {
        let lock = self.shared.lock.read(cx);
        lock.panic_blur() || lock.blur_mode().obscures_names() || self.chat_blurred(id, cx)
    }
}
