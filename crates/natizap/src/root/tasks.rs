//! The tasks in the window: their place on the rail, and a task's chat
//! opened from it.

use gpui::{AppContext as _, Context, Entity, Window};
use natizap_chats::ChatList;
use natizap_tasks::{TaskBook, TaskChatRequested, TaskSelected, TasksPane};

use super::{Place, Root};

impl Root {
    /// Keeps the tasks told what chats are called, and the rail told
    /// when one falls overdue.
    pub(super) fn follow_tasks(
        tasks: &Entity<TaskBook>,
        chats: &Entity<ChatList>,
        cx: &mut Context<Self>,
    ) {
        let naming = tasks.clone();
        cx.observe(chats, move |_, chats, cx| {
            let titles = chats.read(cx).titles();
            naming.update(cx, |book, cx| book.set_names(titles, cx));
        })
        .detach();
        cx.observe(tasks, |_, _, cx| cx.notify()).detach();
    }

    /// Shows the Tasks place in place of the chat list.
    pub(super) fn show_tasks_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.places.tasks.is_none() {
            let book = self.tasks.clone();
            let pane = cx.new(|cx| TasksPane::new(book.clone(), window, cx));
            // The details dock in the right panel, replacing the
            // empty "pick a task" area: list left, details right.
            let detail = cx.new(|cx| TasksPane::detail(book, window, cx));
            for view in [&pane, &detail] {
                cx.subscribe(view, |root, _, TaskChatRequested(chat), cx| {
                    let title = root.tasks.read(cx).name(chat);
                    root.place = Place::Chats;
                    root.chat_with(chat, title, cx);
                })
                .detach();
                // A pick in the list opens in the right panel; a
                // close or delete there clears the list's pick.
                cx.subscribe_in(view, window, |root, _, TaskSelected(id), window, cx| {
                    let id = *id;
                    if let Some(list) = root.places.tasks.clone() {
                        list.update(cx, |pane, cx| pane.show_selected(id, window, cx));
                    }
                    if let Some(detail) = root.places.tasks_detail.clone() {
                        detail.update(cx, |pane, cx| pane.show_selected(id, window, cx));
                    }
                })
                .detach();
            }
            self.places.tasks = Some(pane);
            self.places.tasks_detail = Some(detail);
        }
        self.own_shown = false;
        self.place = Place::Tasks;
        cx.notify();
    }
}
