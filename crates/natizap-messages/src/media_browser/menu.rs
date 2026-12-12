//! What a right click offers on something in the window: opening it, going
//! to the message it came in, saving or copying it, and copying a link.

use gpui::prelude::*;
use gpui::{
    App, ClipboardItem, Context, MouseButton, MouseDownEvent, Pixels, Point, SharedString,
    WeakEntity, Window, anchored, deferred, px,
};
use natizap_ui::Tr as _;
use natizap_ui::{Icon, Menu};

use natizap_protocol::ContentKind;

use super::global::GlobalChannelAction;
use super::{GlobalMediaKind, MediaBrowser, MediaChosen, MediaUse, MessageWanted, Pick};

impl MediaBrowser {
    /// The menu a right click opened, when one is open. It floats over the
    /// window, which itself floats over the app.
    pub(super) fn menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let (position, pick) = self.menu?;
        let browser = cx.weak_entity();
        let act = move |action: Action| {
            let browser = browser.clone();
            move |_: &mut Window, cx: &mut App| {
                let _ = browser.update(cx, |this, cx| this.act(pick, action, cx));
            }
        };
        let dismiss = cx.weak_entity();
        let mut menu = Menu::new()
            .action(
                Icon::Maximize,
                cx.tr(open_label(pick)),
                act(Action::Use(MediaUse::Open)),
            )
            .action(Icon::Chats, cx.tr("Go to message"), act(Action::GoTo));
        if matches!(pick, Pick::Link(_)) {
            menu = menu.action(Icon::Copy, cx.tr("Copy link"), act(Action::Copy));
        } else {
            let photo = matches!(pick, Pick::Media(index) if self.library.as_ref()
                .and_then(|library| library.media.get(index))
                .is_some_and(|item| item.media.fetch.kind == ContentKind::Photo));
            if photo {
                menu = menu.action(
                    Icon::Copy,
                    cx.tr("Copy image"),
                    act(Action::Use(MediaUse::CopyImage)),
                );
            }
            menu = menu.action(
                Icon::Download,
                cx.tr("Save as…"),
                act(Action::Use(MediaUse::SaveAs)),
            );
            if self.is_global() {
                menu = menu
                    .action(Icon::Download, cx.tr("Download"), act(Action::Download))
                    .action(
                        Icon::File,
                        cx.tr("Show in folder"),
                        act(Action::ShowInFolder),
                    )
                    .action(Icon::Forward, cx.tr("Forward"), act(Action::Forward));
            }
        }
        if self.is_global() && matches!(pick, Pick::Link(_)) {
            menu = menu.action(Icon::Forward, cx.tr("Forward"), act(Action::Forward));
        }
        let menu = menu.on_dismiss(move |_, cx| {
            let _ = dismiss.update(cx, |this, cx| {
                this.menu = None;
                cx.notify();
            });
        });
        Some(
            deferred(
                anchored()
                    .position(position)
                    .snap_to_window_with_margin(px(8.0))
                    .child(menu),
            )
            // Above the window, which is a dialog.
            .with_priority(3),
        )
    }

    fn act(&mut self, pick: Pick, action: Action, cx: &mut Context<Self>) {
        self.menu = None;
        cx.notify();
        let Some(library) = self.library.clone() else {
            return;
        };
        let (media, link) = match pick {
            Pick::Media(index) => (library.media.get(index), None),
            Pick::Doc(index) => (library.docs.get(index), None),
            Pick::Link(index) => (None, library.links.get(index)),
        };
        match action {
            Action::Use(how) if self.is_global() && how != MediaUse::Open => {
                self.global_use(pick, how, cx);
            }
            Action::Use(MediaUse::Open) if self.is_global() => {
                if let Some(link) = link {
                    cx.open_url(&link.target);
                } else {
                    self.open_global(pick, cx);
                }
            }
            Action::Use(how) => {
                if let Some(item) = media {
                    cx.emit(MediaChosen(item.media.clone(), how));
                } else if let Some(link) = link {
                    cx.open_url(&link.target);
                }
            }
            Action::Download => self.global_download(pick, cx),
            Action::ShowInFolder => self.global_show_in_folder(pick, cx),
            Action::Forward => {
                if let Some(wanted) = self.wanted(pick, GlobalMediaKind::Forward) {
                    cx.emit(wanted);
                }
            }
            Action::GoTo if self.is_global() => {
                if let Some(wanted) = self.wanted(pick, GlobalMediaKind::GoTo) {
                    cx.emit(wanted);
                }
            }
            Action::GoTo => {
                let wanted = media
                    .map(|item| {
                        (
                            SharedString::from(item.media.fetch.message_id.clone()),
                            item.sent_at,
                        )
                    })
                    .or_else(|| link.map(|link| (link.message_id.clone(), link.sent_at)));
                if let Some((id, sent_at)) = wanted {
                    cx.emit(MessageWanted {
                        id,
                        sent_at,
                        chats: self.chats.clone(),
                    });
                }
            }
            Action::Copy => {
                if let Some(link) = link {
                    cx.write_to_clipboard(ClipboardItem::new_string(link.target.to_string()));
                }
            }
        }
    }
}

/// What the menu can do.
#[derive(Debug, Clone, Copy)]
enum Action {
    /// Open, save or copy a photo, video or document; open a link.
    Use(MediaUse),
    GoTo,
    Copy,
    /// Download it where downloads live (all-chats browser).
    Download,
    /// Show its file in the file manager (all-chats browser).
    ShowInFolder,
    /// Forward it to chats the user picks (all-chats browser).
    Forward,
}

fn open_label(pick: Pick) -> &'static str {
    match pick {
        Pick::Media(_) | Pick::Doc(_) => "Open",
        Pick::Link(_) => "Open link",
    }
}

/// Opens the menu for `pick` where the right click landed.
pub(super) fn on_right_click(
    browser: &WeakEntity<MediaBrowser>,
    pick: Pick,
) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    let browser = browser.clone();
    move |event, _, cx| {
        cx.stop_propagation();
        let at: Point<Pixels> = event.position;
        let _ = browser.update(cx, |this, cx| {
            this.menu = Some((at, pick));
            cx.notify();
        });
    }
}

/// The button a right click is.
pub(super) const RIGHT: MouseButton = MouseButton::Right;

impl MediaBrowser {
    /// The shelved item `pick` names, in the all-chats browser.
    fn shelved(&self, pick: Pick) -> Option<crate::library::Shelved> {
        let library = self.library.as_ref()?;
        match pick {
            Pick::Media(index) => library.media.get(index).cloned(),
            Pick::Doc(index) => library.docs.get(index).cloned(),
            Pick::Link(_) => None,
        }
    }

    /// Saves or copies a global item through its own account (or its
    /// channel), downloading it first if needed.
    fn global_use(&mut self, pick: Pick, how: MediaUse, cx: &mut Context<Self>) {
        let Some(item) = self.shelved(pick) else {
            return;
        };
        if how == MediaUse::SaveAs {
            self.global_save_as(item, cx);
            return;
        }
        // Copy image.
        if let Some(act) = self.channel_act(&item) {
            act(GlobalChannelAction::CopyImage, cx);
        } else if let Some(log) = self.item_log(&item) {
            let (fetch, file) = (item.media.fetch.clone(), item.media.file.clone());
            log.update(cx, |log, cx| log.copy_image(fetch, file.as_deref(), cx));
        }
    }

    fn global_save_as(&mut self, item: crate::library::Shelved, cx: &mut Context<Self>) {
        let Some(dir) = dirs::download_dir().or_else(dirs::home_dir) else {
            return;
        };
        let picking = cx.prompt_for_new_path(&dir, Some(&item.media.fetch.save_name()));
        let act = self.channel_act(&item);
        let log = self.item_log(&item);
        cx.spawn(async move |_, cx| {
            let dest = match picking.await {
                Ok(Ok(Some(dest))) => dest,
                _ => return,
            };
            let _ = cx.update(|cx| {
                if let Some(act) = act {
                    act(GlobalChannelAction::SaveAs(dest), cx);
                } else if let Some(log) = log {
                    let (fetch, file) = (item.media.fetch.clone(), item.media.file.clone());
                    log.update(cx, |log, cx| {
                        log.save_as(fetch, file.as_deref(), dest, cx);
                    });
                }
            });
        })
        .detach();
    }

    fn global_download(&mut self, pick: Pick, cx: &mut Context<Self>) {
        let Some(item) = self.shelved(pick) else {
            return;
        };
        if let Some(act) = self.channel_act(&item) {
            act(GlobalChannelAction::Download, cx);
        } else if let Some(log) = self.item_log(&item) {
            let fetch = item.media.fetch.clone();
            log.update(cx, |log, cx| log.download(fetch, cx));
        }
    }

    fn global_show_in_folder(&mut self, pick: Pick, cx: &mut Context<Self>) {
        let Some(item) = self.shelved(pick) else {
            return;
        };
        if let Some(act) = self.channel_act(&item) {
            act(GlobalChannelAction::ShowInFolder, cx);
        } else if let Some(log) = self.item_log(&item) {
            let (fetch, file) = (item.media.fetch.clone(), item.media.file.clone());
            log.update(cx, |log, cx| {
                log.show_in_folder(fetch, file.as_deref(), cx);
            });
        }
    }

    /// Its account's message log, for a chat item.
    fn item_log(
        &self,
        item: &crate::library::Shelved,
    ) -> Option<gpui::Entity<crate::log::MessageLog>> {
        self.global
            .as_ref()?
            .account_at(item.origin.account)
            .map(|account| account.log.clone())
    }

    /// How its channel acts on its file, for a channel post.
    fn channel_act(
        &self,
        item: &crate::library::Shelved,
    ) -> Option<std::rc::Rc<dyn Fn(GlobalChannelAction, &mut App)>> {
        let post = item.origin.channel_post?;
        let chat = item.origin.chat.clone()?;
        self.global
            .as_ref()?
            .channel_acts
            .get(&(item.origin.account, chat, post))
            .cloned()
    }
}
