//! The app lock in the window: the lock screen over everything while
//! natizap is locked, the password asked before a locked chat opens,
//! and the window's comings and goings, after which natizap locks.

use gpui::prelude::*;
use gpui::{AnyElement, Context, Entity, Window, div};
use natizap_chats::{ChatListView, LockPasswordRequested, LockedChatRequested};
use natizap_lock::{AppLock, Guarding, LockNow, LockScreen, ToggleBlur, UnlockDismissed, Unlocked};

use super::Root;

/// The lock's screens, while they show.
#[derive(Default)]
pub(super) struct LockViews {
    /// Over the whole window, while natizap is locked.
    screen: Option<Entity<LockScreen>>,
    /// Asking for the password before a locked chat opens.
    chats: Option<Entity<LockScreen>>,
}

impl Root {
    /// Follows `lock`: the chat list offers locking chats while it has a
    /// password, and the window locks with it. Returns the lock's screens
    /// as the window opens: locked from the start, if natizap is.
    pub(super) fn follow_lock(
        lock: &Entity<AppLock>,
        chat_list: &Entity<ChatListView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> LockViews {
        let list = chat_list.clone();
        cx.observe_in(lock, window, move |root, lock, window, cx| {
            let (set, locked) = (lock.read(cx).is_set(), lock.read(cx).is_locked());
            list.update(cx, |list, cx| list.set_lock_available(set, cx));
            root.lock_window(locked, window, cx);
        })
        .detach();
        let active = window.is_window_active();
        lock.update(cx, |lock, cx| lock.set_window_active(active, cx));
        let watching = lock.clone();
        cx.observe_window_activation(window, move |_, window, cx| {
            let active = window.is_window_active();
            watching.update(cx, |lock, cx| lock.set_window_active(active, cx));
        })
        .detach();
        cx.subscribe_in(
            chat_list,
            window,
            |root, _, request: &LockedChatRequested, window, cx| {
                root.ask_for_locked_chat(request.0.clone(), window, cx)
            },
        )
        .detach();
        // Locking a chat with no password yet goes to where one is set.
        cx.subscribe_in(
            chat_list,
            window,
            |root, _, _: &LockPasswordRequested, _, cx| {
                root.open_settings_showing(Some("Privacy"), cx)
            },
        )
        .detach();
        let set = lock.read(cx).is_set();
        chat_list.update(cx, |list, cx| list.set_lock_available(set, cx));
        let screen = lock.read(cx).is_locked().then(|| {
            let lock = lock.clone();
            cx.new(|cx| LockScreen::new(lock, Guarding::App, window, cx))
        });
        LockViews {
            screen,
            chats: None,
        }
    }

    fn lock_window(&mut self, locked: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !locked {
            self.locking.screen = None;
            cx.notify();
            return;
        }
        if self.locking.screen.is_some() {
            return;
        }
        // Nothing of what was open stays to be seen behind the lock, nor
        // after it: a locked chat asks for the password again.
        self.chat_list.update(cx, ChatListView::leave_locked);
        let hidden = self.chats.read(cx).locked_addresses();
        self.close_chats(|chat| hidden.contains(&chat.id), cx);
        self.locking.chats = None;
        self.settings = None;
        self.palette = None;
        self.switcher = None;
        self.picker = None;
        self.shortcuts_shown = false;
        self.status_viewer = None;
        self.status_composer = None;
        let lock = self.shared.lock.clone();
        let screen = cx.new(|cx| LockScreen::new(lock, Guarding::App, window, cx));
        self.locking.screen = Some(screen);
        cx.notify();
    }

    /// Asks for the password before locked `row` opens. The right
    /// one opens it for the session; a wrong one stays on the
    /// dialog saying so, and giving up leaves it locked in the list.
    fn ask_for_locked_chat(
        &mut self,
        row: natizap_chats::ChatRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lock = self.shared.lock.clone();
        let screen = cx.new(|cx| LockScreen::new(lock, Guarding::LockedChats, window, cx));
        cx.subscribe(&screen, move |root, _, _: &Unlocked, cx| {
            root.locking.chats = None;
            let row = row.clone();
            root.chat_list
                .update(cx, |list, cx| list.unlock_chat(row, cx));
            cx.notify();
        })
        .detach();
        cx.subscribe(&screen, |root, _, _: &UnlockDismissed, cx| {
            root.locking.chats = None;
            cx.notify();
        })
        .detach();
        self.locking.chats = Some(screen);
        cx.notify();
    }

    /// Whether a lock screen is over the window, the app's or the
    /// locked chats': Escape then belongs to it, not to a chat tab.
    pub(super) fn locking_shown(&self) -> bool {
        self.locking.screen.is_some() || self.locking.chats.is_some()
    }

    /// The lock screen, while natizap is locked, with a call that rings
    /// meanwhile still showing over its corner.
    pub(super) fn locked_content(&self) -> Option<AnyElement> {
        let screen = self.locking.screen.clone()?;
        Some(
            div()
                .size_full()
                .relative()
                .child(screen)
                .child(self.call_views.card.clone())
                .into_any_element(),
        )
    }

    /// The password asked for the locked chats, over the window.
    pub(super) fn locked_chats_layer(&self) -> Option<Entity<LockScreen>> {
        self.locking.chats.clone()
    }

    /// Locks natizap now, from its shortcut.
    pub(super) fn lock_now(&mut self, _: &LockNow, _: &mut Window, cx: &mut Context<Self>) {
        self.shared.lock.update(cx, AppLock::lock);
    }

    /// Ctrl+Shift+H: blurs everything at once, or shows it again. In a
    /// call the same keys hang up, as they always have, so the call
    /// wins while one is under way.
    pub(super) fn toggle_blur(&mut self, _: &ToggleBlur, _: &mut Window, cx: &mut Context<Self>) {
        if self.desk.read(cx).call(cx).is_some() {
            self.desk.update(cx, |desk, cx| desk.hang_up(cx));
        } else {
            self.shared.lock.update(cx, AppLock::toggle_panic_blur);
        }
    }
}
