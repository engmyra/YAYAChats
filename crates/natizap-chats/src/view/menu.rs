//! What a right click on a chat offers without opening it, and the
//! questions its lasting actions ask first.

use std::collections::HashSet;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Pixels, Point, SharedString, WeakEntity, Window, point, px};
use natizap_protocol::{ChatAction, ChatId};
use natizap_ui::{Icon, Menu, Tr as _};

use super::{
    ChatListView, ChatOpenedBeside, ChatOpenedInTab, ChatOpenedInWindow, LockedChatRequested,
};
use crate::list::ChatRow;
use questions::{ask, lock_password, pin_limit};

mod questions;

/// A submenu of a chat's menu, showing as a flyout beside it while the
/// menu itself stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Submenu {
    /// "Download files automatically": default, always or never.
    Download,
    /// The chat's labels, ticked while it carries them.
    Labels,
    /// The labels to pick one to edit, in the Labels flyout's place.
    EditLabels,
    /// When a snoozed chat wakes.
    Snooze,
    /// The chat's sound and how long it stays muted.
    Mute,
    /// The tone this chat alone chimes with.
    Tone,
    /// Recovering this chat's missing messages: recent, today
    /// only, or the entire chat (fix565).
    Recover,
}

/// The chat a menu or question is about, by id, so it shows the chat as it
/// is now.
#[derive(Debug, Clone)]
pub(super) enum ChatPopup {
    /// The right-click menu, where the click happened, with the submenu
    /// flying out beside it, when one is open.
    Menu(ChatId, Point<Pixels>, Option<Submenu>),
    /// Asking before something that cannot be taken back.
    Asking(ChatId, Question),
    /// What a right click on a label's pill offers, where it happened.
    LabelMenu(String, Point<Pixels>),
    /// The chat list's own menu, from the `⋮` beside the label `+`,
    /// where it was pressed (fix436).
    ListMenu(Point<Pixels>),
    /// Asking before every shown chat is marked read (fix436).
    MarkAllRead,
    /// Asking before the label called this is deleted.
    DeleteLabel(String),
    /// Saying why one more chat cannot be pinned.
    PinLimit,
    /// Saying a password must be set before a chat can be locked.
    LockPassword,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Question {
    Block,
    Clear,
    Delete,
}

/// The user cleared or deleted a chat from the list: the messages filed
/// under its addresses are to go too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatForgotten {
    /// Every address the chat's messages may be filed under.
    pub addresses: Arc<[ChatId]>,
    /// The chat itself went, starred messages and all; else only its
    /// messages did, starred ones aside.
    pub deleted: bool,
}

/// The user asked to load a chat's earlier messages from its menu: the
/// app opens the chat and goes back in it.
#[derive(Debug, Clone)]
pub struct EarlierRequested(pub ChatRow);

/// The user asked to recover a chat's missing messages from its
/// menu: the app opens the chat, rebuilds lost media bubbles
/// from disk and pages the phone's history back deeper.
#[derive(Debug, Clone)]
pub struct RecoverRequested(pub ChatRow);

/// The user asked to sync only today's messages of a chat from
/// its menu (fix563): the app opens the chat and pages the
/// phone's history back until before today, then stops.
#[derive(Debug, Clone)]
pub struct SyncTodayRequested(pub ChatRow);

/// The user asked to recover a chat's entire history from its
/// menu (fix565): this chat only, paging the phone back to its
/// first message, compared against what already stands here —
/// only new messages are added, nothing current is removed
/// or overwritten.
#[derive(Debug, Clone)]
pub struct RecoverEntireRequested(pub ChatRow);

/// The user asked to add this chat's person to contacts from its
/// menu: the app opens their profile on the Add to contacts form.
#[derive(Debug, Clone)]
pub struct ContactAddRequested(pub ChatRow);

/// The user asked to lock a chat while natizap has no password yet:
/// the app opens the settings where one is set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LockPasswordRequested;

/// The user let a chat through Do Not Disturb from its menu, or stopped
/// letting it through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LetThroughToggled {
    /// The chat.
    pub chat: ChatId,
    /// What it is called.
    pub title: SharedString,
    /// Whether it gets through now.
    pub let_through: bool,
}

/// The user chose this chat's new messages to bubble up over the
/// desktop while the app is in the background, or stopped choosing
/// it: the same choice as the profile's Open as bubble switch,
/// from the chat's right-click menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BubbleChatToggled {
    /// The chat.
    pub chat: ChatId,
    /// Every address it is known under.
    pub addresses: Arc<[ChatId]>,
    /// Whether its new messages bubble now.
    pub on: bool,
}

/// The user hid a chat's notification preview from its menu, or
/// stopped hiding it: its notifications then show neither the
/// message's text nor a photo's preview, whatever the notification
/// settings say for contacts or groups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewHiddenToggled {
    /// The chat.
    pub chat: ChatId,
    /// Every address it is known under.
    pub addresses: Arc<[ChatId]>,
    /// Whether its preview is hidden now.
    pub hidden: bool,
}

/// A notification tone a chat alone can chime with, whatever its
/// kind's tone is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatTone {
    Bubble,
    Marimba,
    Soft,
}

impl ChatTone {
    /// Every tone, in the order they are offered.
    pub const ALL: [Self; 3] = [Self::Bubble, Self::Marimba, Self::Soft];

    /// The tone's name, as the menu shows it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Bubble => "Bubble",
            Self::Marimba => "Marimba",
            Self::Soft => "Soft",
        }
    }
}

/// The user chose the tone this chat alone chimes with from its
/// menu, or put it back to its kind's tone with `None`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatToneChosen {
    /// The chat.
    pub chat: ChatId,
    /// Every address it is known under.
    pub addresses: Arc<[ChatId]>,
    /// Its own tone, or `None` for its kind's.
    pub tone: Option<ChatTone>,
}

/// The user browsed to a sound file this chat alone chimes
/// with, from its menu's Select tone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatToneFileChosen {
    /// The chat.
    pub chat: ChatId,
    /// Every address it is known under.
    pub addresses: Arc<[ChatId]>,
    /// The sound file chosen for it.
    pub file: std::path::PathBuf,
}

/// The user turned this chat's notification sound off from its
/// menu, or back on: its notifications still show either way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatSoundToggled {
    /// The chat.
    pub chat: ChatId,
    /// Every address it is known under.
    pub addresses: Arc<[ChatId]>,
    /// Whether it chimes now.
    pub sound: bool,
}

impl ChatListView {
    /// Every address of the chats let through Do Not Disturb, so their
    /// menus offer to stop.
    pub fn set_let_through(&mut self, chats: HashSet<ChatId>, cx: &mut Context<Self>) {
        if self.let_through != chats {
            self.let_through = chats;
            cx.notify();
        }
    }

    /// Every address of the chats whose notification preview is
    /// hidden, so their menus offer to show it again.
    pub fn set_preview_hidden(&mut self, chats: HashSet<ChatId>, cx: &mut Context<Self>) {
        if self.preview_hidden != chats {
            self.preview_hidden = chats;
            cx.notify();
        }
    }

    /// Every address of the chats whose new messages bubble up, so
    /// their menus tick Open as bubble.
    pub fn set_bubble_chats(&mut self, chats: HashSet<ChatId>, cx: &mut Context<Self>) {
        if self.bubble_chats != chats {
            self.bubble_chats = chats;
            cx.notify();
        }
    }

    /// Every address of the chats whose notification sound is
    /// off, so their menus tick Disable sound.
    pub fn set_sound_off(&mut self, chats: HashSet<ChatId>, cx: &mut Context<Self>) {
        if self.sound_off != chats {
            self.sound_off = chats;
            cx.notify();
        }
    }

    /// The tone chosen for a chat alone, by every address it goes
    /// by, so its menu ticks the one in force.
    pub fn set_chat_tones(
        &mut self,
        tones: std::collections::HashMap<ChatId, ChatTone>,
        cx: &mut Context<Self>,
    ) {
        if self.chat_tones != tones {
            self.chat_tones = tones;
            cx.notify();
        }
    }

    /// The sound file chosen for a chat alone, by every address
    /// it goes by, so its menu ticks Browse with the file's name.
    pub fn set_chat_tone_files(
        &mut self,
        files: std::collections::HashMap<ChatId, std::path::PathBuf>,
        cx: &mut Context<Self>,
    ) {
        if self.chat_tone_files != files {
            self.chat_tone_files = files;
            cx.notify();
        }
    }

    pub(super) fn open_menu(&mut self, chat: ChatId, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.popup = Some(ChatPopup::Menu(chat, at, None));
        cx.notify();
    }

    /// Closes the open menu, flyout and all, saying whether one was open:
    /// Escape, which the window answers wherever the keyboard is.
    pub fn close_menu(&mut self, cx: &mut Context<Self>) -> bool {
        if matches!(
            self.popup,
            Some(ChatPopup::Menu(..) | ChatPopup::LabelMenu(..) | ChatPopup::ListMenu(..))
        ) {
            self.popup = None;
            cx.notify();
            true
        } else {
            false
        }
    }

    /// Dismisses a question open over the list — block, clear,
    /// delete, delete label, the pin and lock notices, the label
    /// form, the snooze picker — as pressing outside it does,
    /// saying whether one was open: Escape, wherever the keyboard
    /// is, before the menu or choosing under it.
    pub fn close_dialog(&mut self, cx: &mut Context<Self>) -> bool {
        let closed = if matches!(
            self.popup,
            Some(
                ChatPopup::Asking(..)
                    | ChatPopup::DeleteLabel(_)
                    | ChatPopup::MarkAllRead
                    | ChatPopup::PinLimit
                    | ChatPopup::LockPassword
            )
        ) {
            self.popup = None;
            true
        } else if self.label_form.take().is_some() {
            self.label_for = None;
            true
        } else if self.snooze_picker.take().is_some() {
            true
        } else {
            self.mute_picker.take().is_some()
        };
        if closed {
            cx.notify();
        }
        closed
    }

    /// Opens `submenu` beside the menu, or swaps the flyout to it while
    /// another shows; the menu itself stays where it was clicked.
    pub(super) fn open_submenu(&mut self, submenu: Submenu, cx: &mut Context<Self>) {
        if let Some(ChatPopup::Menu(_, _, open)) = &mut self.popup
            && *open != Some(submenu)
        {
            *open = Some(submenu);
            cx.notify();
        }
    }

    /// Hides `submenu`'s flyout, the menu itself staying, when the
    /// pointer has moved away from it: only while that flyout is still
    /// the one showing on that chat's menu at that place, so a hide
    /// counting down cannot close a flyout opened since.
    pub(super) fn close_submenu(
        &mut self,
        chat: &ChatId,
        at: Point<Pixels>,
        submenu: Submenu,
        cx: &mut Context<Self>,
    ) {
        if let Some(ChatPopup::Menu(open_chat, open_at, open)) = &mut self.popup
            && open_chat == chat
            && *open_at == at
            && *open == Some(submenu)
        {
            *open = None;
            cx.notify();
        }
    }

    pub(super) fn close_popup(&mut self, cx: &mut Context<Self>) {
        if self.popup.take().is_some() {
            cx.notify();
        }
    }

    /// The open menu or question, if any. A submenu flies out to the
    /// menu's right, flipping to its left when the window has no room
    /// there; the pair is kept inside the window, so a flyout running
    /// off the bottom is clamped up with the menu.
    pub(super) fn popup(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let row = |chat: &ChatId, cx: &App| {
            let list = self.list.read(cx);
            list.rows()
                .iter()
                .chain(list.archived().iter())
                .chain(list.snoozed().iter())
                .chain(list.locked().iter())
                .find(|row| row.id == *chat)
                .cloned()
        };
        Some(match self.popup.as_ref()? {
            ChatPopup::Menu(chat, at, submenu) => {
                let row = row(chat, cx)?;
                let menu = self.menu(&row, *submenu, cx);
                match submenu {
                    None => menu.at(*at).into_any_element(),
                    Some(submenu) => {
                        let flyout = match submenu {
                            Submenu::Download => self.download_menu(&row, cx),
                            Submenu::Labels => self.labels_menu(&row, cx),
                            Submenu::EditLabels => self.labels_edit_menu(cx),
                            Submenu::Snooze => self.snooze_menu(&row, cx),
                            Submenu::Mute => self.mute_menu(&row, cx),
                            Submenu::Tone => self.tone_menu(&row, cx),
                            Submenu::Recover => self.recover_menu(&row, cx),
                        };
                        // Flip left when menu and flyout together would
                        // run off the window's right edge, anchoring the
                        // pair so the menu stays where it was clicked.
                        let room = window.viewport_size().width - px(8.0);
                        let flipped =
                            at.x + menu.estimated_width() + px(4.0) + flyout.estimated_width()
                                > room;
                        // The flyout hangs absolute beside the
                        // menu (left when flipped), so the menu
                        // itself always anchors at the click and
                        // never jumps when a submenu opens.
                        let anchor = *at;
                        let (view, chat, at, submenu) =
                            (cx.weak_entity(), chat.clone(), *at, *submenu);
                        menu.flyout(flyout, flipped, move |_, cx| {
                            let _ = view.update(cx, |this, cx| {
                                this.close_submenu(&chat, at, submenu, cx);
                            });
                        })
                        .at(anchor)
                        .into_any_element()
                    }
                }
            }
            ChatPopup::Asking(chat, question) => {
                ask(*question, row(chat, cx)?, cx).into_any_element()
            }
            ChatPopup::LabelMenu(name, at) => self
                .label_pill_menu(name.clone(), cx)
                .at(*at)
                .into_any_element(),
            ChatPopup::ListMenu(at) => self.list_menu(cx).at(*at).into_any_element(),
            ChatPopup::MarkAllRead => self.mark_all_read_dialog(cx).into_any_element(),
            ChatPopup::DeleteLabel(name) => self
                .delete_label_dialog(name.clone(), cx)
                .into_any_element(),
            ChatPopup::PinLimit => pin_limit(cx).into_any_element(),
            ChatPopup::LockPassword => lock_password(cx).into_any_element(),
        })
    }

    /// Archive, mute and pin as on the phone, then blocking,
    /// clearing and deleting, which ask first.
    fn menu(&self, row: &ChatRow, submenu: Option<Submenu>, cx: &mut Context<Self>) -> Menu {
        let can_pin = self.list.read(cx).can_pin();
        let (archived, locked) = (row.archived, row.locked);
        // A locked chat not opened this session offers only its
        // unlocking, which asks for the password: nothing here may
        // open it, move it or take its lock off without one.
        if self.locked_shut(row) {
            let view = cx.weak_entity();
            let row = row.clone();
            return Menu::new()
                .on_dismiss({
                    let view = view.clone();
                    move |_, cx| {
                        let _ = view.update(cx, ChatListView::close_popup);
                    }
                })
                .action(Icon::Lock, cx.tr("Unlock chat"), move |_, cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.close_popup(cx);
                        cx.emit(LockedChatRequested(row.clone()));
                    });
                });
        }
        let view = cx.weak_entity();
        let act = |action: ChatAction| {
            let (view, row) = (view.clone(), row.clone());
            move |_: &mut Window, cx: &mut App| {
                let _ = view.update(cx, |this, cx| {
                    this.close_popup(cx);
                    this.list.read(cx).act(&row, action, cx);
                });
            }
        };

        let mut menu = Menu::new()
            .on_dismiss({
                let view = view.clone();
                move |_, cx| {
                    let _ = view.update(cx, ChatListView::close_popup);
                }
            })
            .action(Icon::Layout, cx.tr("Open beside"), {
                let (view, row) = (view.clone(), row.clone());
                move |_, cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.close_popup(cx);
                        cx.emit(ChatOpenedBeside(row.clone()));
                    });
                }
            })
            .action(Icon::ChevronUp, cx.tr("Load earlier messages"), {
                let (view, row) = (view.clone(), row.clone());
                move |_, cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.close_popup(cx);
                        this.selected = Some(row.id.clone());
                        cx.emit(EarlierRequested(row.clone()));
                    });
                }
            })
            .submenu(
                Icon::ChevronUp,
                cx.tr("Recover missing messages"),
                submenu == Some(Submenu::Recover),
                open_submenu(&view, Submenu::Recover),
            )
            .action(Icon::Plus, cx.tr("Open in new tab"), {
                let (view, row) = (view.clone(), row.clone());
                move |_, cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.close_popup(cx);
                        cx.emit(ChatOpenedInTab(row.clone()));
                    });
                }
            })
            .action(Icon::Layout, cx.tr("Open in new window"), {
                let (view, row) = (view.clone(), row.clone());
                move |_, cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.close_popup(cx);
                        cx.emit(ChatOpenedInWindow(row.clone()));
                    });
                }
            });
        // Open as bubble, where Zeus keeps it: beside Pop out /
        // Open in new window, above Block. Ticked while the chat
        // stands as a circle over the desktop; pressing it again
        // takes the circle down.
        {
            let bubbling = row
                .addresses
                .iter()
                .chain([&row.id])
                .any(|address| self.bubble_chats.contains(address));
            let label = if bubbling {
                format!("\u{2713} {}", cx.tr("Open as bubble"))
            } else {
                cx.tr("Open as bubble").to_owned()
            };
            let (chat, addresses) = (row.id.clone(), Arc::clone(&row.addresses));
            let view = view.clone();
            menu = menu.action(Icon::Chats, label, move |_, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.close_popup(cx);
                    cx.emit(BubbleChatToggled {
                        chat: chat.clone(),
                        addresses: Arc::clone(&addresses),
                        on: !bubbling,
                    });
                });
            });
        }
        // Add to contacts, for a person not saved yet: opens their
        // profile on the form. A saved person edits the name there.
        if !row.id.is_group() {
            let saved = row.addresses.iter().chain([&row.id]).any(|address| {
                self.list
                    .read(cx)
                    .names()
                    .get(address)
                    .is_some_and(|name| name.saved.is_some())
            });
            if !saved {
                let (view, row) = (view.clone(), row.clone());
                menu = menu.action(Icon::Plus, cx.tr("Add to contacts"), move |_, cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.close_popup(cx);
                        cx.emit(ContactAddRequested(row.clone()));
                    });
                });
            }
        }
        let lock = |locking: bool| {
            let (view, row) = (view.clone(), row.clone());
            move |_: &mut Window, cx: &mut App| {
                let _ = view.update(cx, |this, cx| {
                    this.close_popup(cx);
                    // Locking shuts it again at once, and unlocking
                    // leaves nothing for the session to remember.
                    this.unlocked.remove(&row.id);
                    for address in row.addresses.iter() {
                        this.unlocked.remove(address);
                    }
                    this.list.read(cx).set_locked(&row, locking);
                });
            }
        };
        // A locked chat, opened for the session, is unlocked here;
        // archiving it would move it behind the password again.
        if locked {
            menu = menu.action(Icon::Lock, cx.tr("Unlock chat"), lock(false));
        } else {
            menu = menu.action(
                Icon::Archive,
                cx.tr(if archived {
                    "Unarchive chat"
                } else {
                    "Archive chat"
                }),
                act(ChatAction::Archive(!archived)),
            );
            // Locking is always offered; without a password it first
            // says one must be set, and where.
            menu = if self.lock_available {
                menu.action(Icon::Lock, cx.tr("Lock chat"), lock(true))
            } else {
                menu.action(
                    Icon::Lock,
                    cx.tr("Lock chat"),
                    show(&view, ChatPopup::LockPassword),
                )
            };
        }
        menu = self.quiet_items(menu, row, submenu, cx);
        // Archived chats cannot be pinned, as on the phone; a locked
        // one keeps the place it had when it was locked.
        if !archived && !locked {
            menu = if row.pinned {
                menu.action(Icon::Pin, cx.tr("Unpin chat"), act(ChatAction::Pin(false)))
            } else if can_pin {
                menu.action(Icon::Pin, cx.tr("Pin chat"), act(ChatAction::Pin(true)))
            } else {
                menu.action(
                    Icon::Pin,
                    cx.tr("Pin chat"),
                    show(&view, ChatPopup::PinLimit),
                )
            };
        }
        // The chat list's Favorites, as on the phone: added or
        // removed here, it follows there. Not the status
        // saver's favourite star in a profile, and not a label
        // in the submenu below.
        if self.list.read(cx).can_favorite(row, cx) {
            let favorite = row.favorite;
            let (view, row) = (view.clone(), row.clone());
            menu = menu.action(
                Icon::Star,
                cx.tr(if favorite {
                    "Remove from Favorites"
                } else {
                    "Add to Favorites"
                }),
                move |_, cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.close_popup(cx);
                        this.list
                            .update(cx, |list, cx| list.set_favorite(&row, !favorite, cx));
                    });
                },
            );
        }
        // Blurring this chat alone, whatever the privacy setting says.
        menu = menu.action(
            Icon::Blur,
            cx.tr(if row.blurred {
                "Unblur this chat"
            } else {
                "Blur this chat"
            }),
            {
                let (view, row) = (view.clone(), row.clone());
                move |_, cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.close_popup(cx);
                        this.list.read(cx).set_blurred(&row, !row.blurred);
                    });
                }
            },
        );
        // Submenus fly out beside the menu, which stays showing;
        // hovering or pressing a parent opens its flyout, and hovering
        // another parent swaps the flyout to that one.
        menu = menu.submenu(
            Icon::Download,
            cx.tr("Download files automatically"),
            submenu == Some(Submenu::Download),
            open_submenu(&view, Submenu::Download),
        );
        menu = menu.submenu(
            Icon::Star,
            cx.tr("Labels"),
            matches!(submenu, Some(Submenu::Labels | Submenu::EditLabels)),
            open_submenu(&view, Submenu::Labels),
        );
        self.lasting(menu.separator(), row, cx)
    }

    /// Recovering this chat's missing messages (fix565): recent
    /// pages, today only, or the entire chat compared against
    /// what stands here — new messages added, nothing lost.
    fn recover_menu(&self, row: &ChatRow, cx: &mut Context<Self>) -> Menu {
        let view = cx.weak_entity();
        Menu::new()
            .action(Icon::ChevronUp, cx.tr("Recover recent messages"), {
                let (view, row) = (view.clone(), row.clone());
                move |_, cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.close_popup(cx);
                        this.selected = Some(row.id.clone());
                        cx.emit(RecoverRequested(row.clone()));
                    });
                }
            })
            .action(Icon::ChevronUp, cx.tr("Sync today's messages"), {
                let (view, row) = (view.clone(), row.clone());
                move |_, cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.close_popup(cx);
                        this.selected = Some(row.id.clone());
                        cx.emit(SyncTodayRequested(row.clone()));
                    });
                }
            })
            .action(
                Icon::ChevronUp,
                cx.tr("Recover entire chat (this chat only)"),
                {
                    let (view, row) = (view.clone(), row.clone());
                    move |_, cx| {
                        let _ = view.update(cx, |this, cx| {
                            this.close_popup(cx);
                            this.selected = Some(row.id.clone());
                            cx.emit(RecoverEntireRequested(row.clone()));
                        });
                    }
                },
            )
    }

    /// Whether this chat's files download on their own: the account
    /// setting's way, always, or never; a tick on the one in force.
    fn download_menu(&self, row: &ChatRow, cx: &mut Context<Self>) -> Menu {
        let view = cx.weak_entity();
        // No dismiss of its own: pressing outside the menu and its
        // flyout together closes both, and a press on the menu is not
        // outside the pair.
        let mut menu = Menu::new();
        for (label, on) in [
            ("Default", None),
            ("Always", Some(true)),
            ("Never", Some(false)),
        ] {
            let text = if row.auto_download == on {
                format!("✓ {}", cx.tr(label))
            } else {
                cx.tr(label).to_owned()
            };
            let (view, row) = (view.clone(), row.clone());
            menu = menu.action(Icon::Download, text, move |_, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.close_popup(cx);
                    this.list.read(cx).set_auto_download(&row, on);
                });
            });
        }
        menu
    }

    /// Muting the chat, and letting it through Do Not Disturb, or no
    /// longer.
    fn quiet_items(
        &self,
        menu: Menu,
        row: &ChatRow,
        submenu: Option<Submenu>,
        cx: &mut Context<Self>,
    ) -> Menu {
        let view = cx.weak_entity();
        let menu = menu.submenu(
            Icon::Muted,
            cx.tr("Mute notifications"),
            matches!(submenu, Some(Submenu::Mute | Submenu::Tone)),
            open_submenu(&view, Submenu::Mute),
        );
        let menu = menu.submenu(
            Icon::Clock,
            cx.tr(if row.snoozed_until.is_some() {
                "Snoozed"
            } else {
                "Snooze chat"
            }),
            submenu == Some(Submenu::Snooze),
            open_submenu(&view, Submenu::Snooze),
        );
        let through = self.let_through.contains(&row.id);
        let (chat, title) = (row.id.clone(), row.title.clone());
        let menu = menu.action(
            Icon::Moon,
            cx.tr(if through {
                "Stop letting through Do not disturb"
            } else {
                "Let through Do not disturb"
            }),
            {
                let view = view.clone();
                move |_, cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.close_popup(cx);
                        cx.emit(LetThroughToggled {
                            chat: chat.clone(),
                            title: title.clone(),
                            let_through: !through,
                        });
                    });
                }
            },
        );
        let hidden = row
            .addresses
            .iter()
            .chain([&row.id])
            .any(|address| self.preview_hidden.contains(address));
        let (chat, addresses) = (row.id.clone(), Arc::clone(&row.addresses));
        let preview_view = view.clone();
        let menu = menu.action(
            Icon::Bell,
            cx.tr(if hidden {
                "Show notification preview"
            } else {
                "Hide notification preview"
            }),
            move |_, cx| {
                let _ = preview_view.update(cx, |this, cx| {
                    this.close_popup(cx);
                    cx.emit(PreviewHiddenToggled {
                        chat: chat.clone(),
                        addresses: Arc::clone(&addresses),
                        hidden: !hidden,
                    });
                });
            },
        );
        menu
    }

    /// Blocking, clearing and deleting, which ask first; unblocking does
    /// not.
    fn lasting(&self, mut menu: Menu, row: &ChatRow, cx: &mut Context<Self>) -> Menu {
        let list = self.list.read(cx);
        let (blocked, can_block) = (list.is_blocked(row), list.can_block(row, cx));
        let view = cx.weak_entity();
        let ask = |question| show(&view, ChatPopup::Asking(row.id.clone(), question));
        if can_block {
            menu = if blocked {
                let (unblocking, row) = (view.clone(), row.clone());
                menu.action(Icon::Block, cx.tr("Unblock"), move |_, cx| {
                    let _ = unblocking.update(cx, |this, cx| {
                        this.close_popup(cx);
                        this.list
                            .update(cx, |list, cx| list.set_blocked(&row, false, cx));
                    });
                })
            } else {
                menu.danger(Icon::Block, cx.tr("Block"), ask(Question::Block))
            };
        }
        menu = menu.action(Icon::Clear, cx.tr("Clear chat"), ask(Question::Clear));
        // A group's chat goes only once the user left the group.
        if !row.id.is_group() {
            menu = menu.danger(Icon::Trash, cx.tr("Delete chat"), ask(Question::Delete));
        }
        menu
    }
}

/// Opens `submenu` beside the menu, on its parent's hover or press.
fn open_submenu(
    view: &WeakEntity<ChatListView>,
    submenu: Submenu,
) -> impl Fn(&mut Window, &mut App) + use<> {
    let view = view.clone();
    move |_, cx| {
        let _ = view.update(cx, |this, cx| this.open_submenu(submenu, cx));
    }
}

/// Opens `popup` in place of the menu.
fn show(
    view: &WeakEntity<ChatListView>,
    popup: ChatPopup,
) -> impl Fn(&mut Window, &mut App) + use<> {
    let view = view.clone();
    move |_, cx| {
        let _ = view.update(cx, |this, cx| {
            this.popup = Some(popup.clone());
            cx.notify();
        });
    }
}

impl ChatListView {
    fn answer(&mut self, question: Question, row: &ChatRow, cx: &mut Context<Self>) {
        match question {
            Question::Block => {
                self.list
                    .update(cx, |list, cx| list.set_blocked(row, true, cx));
            }
            Question::Clear | Question::Delete => {
                let deleted = question == Question::Delete;
                let action = if deleted {
                    ChatAction::Delete
                } else {
                    ChatAction::Clear
                };
                self.list.read(cx).act(row, action, cx);
                if deleted && self.selected.as_ref() == Some(&row.id) {
                    self.selected = None;
                }
                cx.emit(ChatForgotten {
                    addresses: Arc::clone(&row.addresses),
                    deleted,
                });
            }
        }
    }
}
