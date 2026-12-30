//! The window's answers to the app's own shortcuts, and the sheet listing
//! every shortcut.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{Action, AnyElement, App, Context, Div, Focusable as _, KeyDownEvent, Window};
use natizap_chats::{
    ChatAt, ChatSelected, ChatStep, ChatSwitcher, NewChat, NewGroupRequested, NextChat,
    NextUnreadChat, PersonChosen, PickerDismissed, PreviousChat, SwitchChat, WhatsAppLinkChosen,
};
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{CommandChosen, CommandPalette, PaletteDismissed, dialog, shortcuts_sheet};

use super::{Place, Root};
use crate::keys::{
    AccountAt, GoBack, GoForward, OpenSettings, ShowCalendar, ShowCalls, ShowChannels, ShowChats,
    ZoomIn, ZoomOut, ZoomReset,
    ShowCommunities, ShowPalette, ShowShortcuts, ShowStatus, ShowTasks,
};

impl Root {
    /// Makes `root`, the window's outermost element, answer the app's
    /// own shortcuts.
    /// The handler showing `place` when action `A` fires.
    fn go_to<A: Action>(
        place: Place,
        cx: &mut Context<Self>,
    ) -> impl Fn(&A, &mut Window, &mut App) + 'static {
        cx.listener(move |root, _: &A, window, cx| root.show_place(place, window, cx))
    }

    /// Ctrl+plus/minus: the chats and the list grow or shrink a step,
    /// kept between runs in `layout.conf`.
    pub(super) fn zoom_by(&mut self, step: i32, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.shared.layout.read(cx).view_zoom() as i32;
        self.zoom_to((now + step).max(0) as u32, window, cx);
    }

    /// Puts the view at `percent`, at once and between runs.
    pub(super) fn zoom_to(&mut self, percent: u32, window: &mut Window, cx: &mut Context<Self>) {
        self.shared
            .layout
            .update(cx, |layout, cx| layout.set_view_zoom(percent, cx));
        let percent = self.shared.layout.read(cx).view_zoom();
        natizap_ui::set_view_zoom(percent);
        window.set_rem_size(gpui::px(16.0 * percent as f32 / 100.0));
        cx.notify();
    }

    pub(super) fn answer_keys(root: Div, cx: &mut Context<Self>) -> Div {
        Self::answer_pane_keys(root, cx)
            .on_action(cx.listener(|root, _: &OpenSettings, _, cx| root.open_settings(cx)))
            .on_action(cx.listener(|root, _: &ShowShortcuts, _, cx| {
                root.shortcuts_shown = !root.shortcuts_shown;
                cx.notify();
            }))
            .on_action(
                cx.listener(|root, _: &ShowPalette, window, cx| root.open_palette(window, cx)),
            )
            .on_action(cx.listener(|root, _: &GoBack, _, cx| root.go_back(cx)))
            .on_action(cx.listener(|root, _: &GoForward, _, cx| root.go_forward(cx)))
            .on_action(cx.listener(|root, _: &ZoomIn, window, cx| {
                root.zoom_by(natizap_ui::ZOOM_STEP as i32, window, cx);
            }))
            .on_action(cx.listener(|root, _: &ZoomOut, window, cx| {
                root.zoom_by(-(natizap_ui::ZOOM_STEP as i32), window, cx);
            }))
            .on_action(cx.listener(|root, _: &ZoomReset, window, cx| {
                root.zoom_to(100, window, cx);
            }))
            .on_action(cx.listener(Self::lock_now))
            .on_action(cx.listener(Self::toggle_blur))
            .on_action(cx.listener(Self::toggle_focus))
            .on_action(Self::go_to::<ShowChats>(Place::Chats, cx))
            .on_action(Self::go_to::<ShowStatus>(Place::Status, cx))
            .on_action(Self::go_to::<ShowCalls>(Place::Calls, cx))
            .on_action(Self::go_to::<ShowCommunities>(Place::Communities, cx))
            .on_action(Self::go_to::<ShowChannels>(Place::Channels, cx))
            .on_action(Self::go_to::<ShowCalendar>(Place::Calendar, cx))
            .on_action(Self::go_to::<ShowTasks>(Place::Tasks, cx))
            .on_action(cx.listener(|root, _: &SwitchChat, window, cx| {
                root.open_switcher(false, window, cx);
            }))
            .on_action(
                cx.listener(|root, _: &NewChat, window, cx| root.open_switcher(false, window, cx)),
            )
            .on_action(
                cx.listener(|root, _: &natizap_groups::NewGroup, window, cx| {
                    root.start_group(window, cx);
                }),
            )
            .on_action(Self::step_chats::<PreviousChat>(cx))
            .on_action(Self::step_chats::<NextChat>(cx))
            .on_action(Self::step_chats::<NextUnreadChat>(cx))
            .on_action(cx.listener(|root, action: &AccountAt, _, cx| {
                // Ctrl+1..9: that account at once; with one account,
                // or past the last, the chat at that place, as
                // Ctrl and a digit always picked.
                let cards = root.shared.accounts.read(cx).cards().to_vec();
                if cards.len() > 1 {
                    if let Some(card) = cards.get(action.0 - 1) {
                        let id = card.id;
                        root.shared
                            .accounts
                            .update(cx, |book, cx| book.choose(id, cx));
                        return;
                    }
                }
                root.close_own_profile(cx);
                root.place = Place::Chats;
                root.chat_list.update(cx, |list, cx| {
                    list.step(ChatStep::from(&ChatAt(action.0)), cx);
                });
            }))
            // The shortcuts sheet lies over everything, so Escape
            // closes it ahead of whatever is open beneath it. Every
            // other Escape is answered on the way back up, innermost
            // first: a dialog, the viewer, the editor, then the
            // conversation's own popups, marking and reply, and only
            // then the window's layers below.
            .capture_key_down(cx.listener(|root, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && std::mem::take(&mut root.shortcuts_shown) {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            // Escape that nothing inside took cancels the window's
            // own layers, one per press: the settings, a chat's menu
            // and its flyout, the chat choosing, a search being typed
            // in the list, a profile beside the conversation, and
            // last the focused pane's active tab; its last tab gone,
            // no chat is open. Layers with their own Escape (the
            // switcher, palette, pickers, status, the lock screen,
            // a full-screen call, your own profile) keep the key.
            .on_key_down(cx.listener(|root, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key != "escape"
                    || root.own_shown
                    || root.locking_shown()
                    || root.desk.read(cx).full_screen()
                    || root.switcher.is_some()
                    || root.palette.is_some()
                    || root.picker.is_some()
                    || root.new_group.is_some()
                    || root.status_viewer.is_some()
                    || root.status_composer.is_some()
                {
                    return;
                }
                let closed = root.cancel_close(cx)
                    || root.settings.take().is_some()
                    || root.chat_list.update(cx, |list, cx| list.close_dialog(cx))
                    || root.chat_list.update(cx, |list, cx| list.close_menu(cx))
                    || root
                        .chat_list
                        .update(cx, |list, cx| list.cancel_choosing(cx))
                    || root
                        .chat_list
                        .update(cx, |list, cx| list.clear_search(window, cx))
                    || root.close_profile(cx);
                if closed {
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if root.place == Place::Chats
                    && root
                        .messages
                        .read(cx)
                        .open_chat(root.focused_pane())
                        .is_some()
                {
                    cx.stop_propagation();
                    root.close_in(root.focused_pane(), cx);
                }
            }))
    }

    /// Moves through the chat list as the action `A` says, showing the
    /// chats first if the side column showed something else (your
    /// profile, the status or the calls).
    fn step_chats<A: Action>(cx: &mut Context<Self>) -> impl Fn(&A, &mut Window, &mut App) + 'static
    where
        for<'a> ChatStep: From<&'a A>,
    {
        cx.listener(|root, action: &A, _, cx| {
            root.close_own_profile(cx);
            root.place = Place::Chats;
            root.chat_list
                .update(cx, |list, cx| list.step(ChatStep::from(action), cx));
        })
    }

    /// Opens the quick switcher, or closes it when it is open, as the
    /// shortcut is pressed again; the chat chosen opens in a new tab when
    /// `in_tab`.
    pub(super) fn open_switcher(
        &mut self,
        in_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.switcher.take().is_some() {
            cx.notify();
            return;
        }
        let (chats, pictures) = (self.chats.clone(), self.pictures.clone());
        let switcher = cx.new(|cx| ChatSwitcher::new(chats, pictures, window, cx));
        // The keyboard goes back to the conversation, as the switcher
        // took it from there.
        cx.subscribe_in(
            &switcher,
            window,
            move |root, _, ChatSelected(row), window, cx| {
                root.switcher = None;
                root.close_own_profile(cx);
                root.place = Place::Chats;
                if in_tab {
                    root.open_in_tab(row, cx);
                } else {
                    root.history.visit(row.id.clone());
                    root.open_chat(row, cx);
                }
                root.restore_focus(window, cx);
                cx.notify();
            },
        )
        .detach();
        cx.subscribe_in(
            &switcher,
            window,
            |root, _, person: &PersonChosen, window, cx| {
                root.switcher = None;
                root.close_own_profile(cx);
                root.place = Place::Chats;
                root.chat_with(&person.address, person.title.clone(), cx);
                root.restore_focus(window, cx);
                cx.notify();
            },
        )
        .detach();
        cx.subscribe_in(
            &switcher,
            window,
            |root, _, chosen: &WhatsAppLinkChosen, window, cx| {
                root.switcher = None;
                root.open_whatsapp_link(chosen.0.clone(), window, cx);
                cx.notify();
            },
        )
        .detach();
        cx.subscribe_in(
            &switcher,
            window,
            |root, _, _: &NewGroupRequested, window, cx| {
                root.switcher = None;
                root.close_own_profile(cx);
                root.place = Place::Chats;
                root.start_group(window, cx);
                cx.notify();
            },
        )
        .detach();
        cx.subscribe_in(
            &switcher,
            window,
            |root, _, _: &PickerDismissed, window, cx| {
                root.switcher = None;
                root.restore_focus(window, cx);
                cx.notify();
            },
        )
        .detach();
        self.switcher = Some(switcher);
        cx.notify();
    }

    /// Gives the keyboard back after a dialog took it: to the conversation
    /// when a chat is open, else to the window itself, so that shortcuts
    /// and actions still have somewhere to land.
    pub(super) fn restore_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .messages
            .read(cx)
            .open_chat(self.focused_pane())
            .is_some()
        {
            window.focus(&self.focused_view().focus_handle(cx), cx);
        } else {
            window.focus(&self.focus, cx);
        }
    }

    /// Opens the command palette, or closes it when it is open.
    fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.take().is_some() {
            self.restore_focus(window, cx);
            cx.notify();
            return;
        }
        let groups = Rc::clone(&self.shared.hotkeys);
        let palette = cx.new(|cx| CommandPalette::new(groups, window, cx));
        // The action runs where the keyboard was before the palette took
        // it, so actions of the conversation reach it.
        cx.subscribe_in(
            &palette,
            window,
            |root, _, CommandChosen(action), window, cx| {
                root.palette = None;
                root.restore_focus(window, cx);
                window.dispatch_action(action.boxed_clone(), cx);
                cx.notify();
            },
        )
        .detach();
        cx.subscribe_in(
            &palette,
            window,
            |root, _, _: &PaletteDismissed, window, cx| {
                root.palette = None;
                root.restore_focus(window, cx);
                cx.notify();
            },
        )
        .detach();
        self.palette = Some(palette);
        cx.notify();
    }

    /// The command palette over the window, while open.
    pub(super) fn palette_layer(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let palette = self.palette.clone()?;
        let theme = *cx.theme();
        let root = cx.weak_entity();
        let close = move |window: &mut Window, cx: &mut App| {
            let _ = root.update(cx, |root, cx| {
                root.palette = None;
                root.restore_focus(window, cx);
                cx.notify();
            });
        };
        Some(dialog(window, palette, close, theme).into_any_element())
    }

    /// The shortcuts sheet over the window, while it is asked for.
    pub(super) fn shortcuts_layer(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.shortcuts_shown {
            return None;
        }
        let theme = *cx.theme();
        let root = cx.weak_entity();
        let close = move |_: &mut Window, cx: &mut App| {
            let _ = root.update(cx, |root, cx| {
                root.shortcuts_shown = false;
                cx.notify();
            });
        };
        let sheet = shortcuts_sheet(&self.shared.hotkeys, theme, window, cx);
        Some(dialog(window, sheet, close, theme).into_any_element())
    }
}
