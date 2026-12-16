//! The tasks in the window: their place on the rail, and a task's chat
//! opened from it.

use gpui::{AppContext as _, Context, Entity, Window};
use natizap_chats::ChatList;
use natizap_tasks::{TaskBook, TaskChatRequested, TasksPane};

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
            let pane = cx.new(|cx| TasksPane::new(book, window, cx));
            cx.subscribe(&pane, |root, _, TaskChatRequested(chat), cx| {
                let title = root.tasks.read(cx).name(chat);
                root.place = Place::Chats;
                root.chat_with(chat, title, cx);
            })
            .detach();
            self.places.tasks = Some(pane);
        }
        self.own_shown = false;
        self.place = Place::Tasks;
        cx.notify();
    }
}
