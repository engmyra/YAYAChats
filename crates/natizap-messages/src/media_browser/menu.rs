//! What a right click offers on something in the window: opening it, going
//! to the message it came in, saving or copying it, and copying a link.
//! A recording has no message to go to: it opens, shows in its
//! folder, can be chosen with others, or is removed from this
//! computer (asking first, as every removal here does).

use gpui::prelude::*;
use gpui::{
    App, ClipboardItem, Context, MouseButton, MouseDownEvent, Pixels, Point, SharedString,
    WeakEntity, Window, anchored, deferred, px,
};
use natizap_ui::Tr as _;
use natizap_ui::{Icon, Menu};

use natizap_protocol::{ChatId, ContentKind};

use super::{MediaBrowser, MediaChosen, MediaUse, MessageWanted, Pick};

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
        if matches!(pick, Pick::Recording(_)) {
            let menu = Menu::new()
                .action(
                    Icon::Maximize,
                    cx.tr("Open"),
                    act(Action::Use(MediaUse::Open)),
                )
                .action(
                    Icon::Archive,
                    cx.tr("Show in folder"),
                    act(Action::ShowInFolder),
                )
                .action(
                    Icon::Check,
                    cx.tr(if self.selected.contains(&pick) {
                        "Deselect"
                    } else {
                        "Select"
                    }),
                    act(Action::ToggleSelect),
                )
                .danger(Icon::Trash, cx.tr("Remove file"), act(Action::Remove))
                .on_dismiss(move |_, cx| {
                    let _ = dismiss.update(cx, |this, cx| {
                        this.menu = None;
                        cx.notify();
                    });
                });
            return Some(
                deferred(
                    anchored()
                        .position(position)
                        .snap_to_window_with_margin(px(8.0))
                        .child(menu),
                )
                .with_priority(3),
            );
        }
        let mut menu = Menu::new().action(
            Icon::Maximize,
            cx.tr(open_label(pick)),
            act(Action::Use(MediaUse::Open)),
        );
        // A status item has no message in a chat to go to.
        if !matches!(pick, Pick::Status(_)) {
            menu = menu.action(Icon::Chats, cx.tr("Go to message"), act(Action::GoTo));
        }
        let mut menu = menu.action(
            Icon::Check,
            cx.tr(if self.selected.contains(&pick) {
                "Deselect"
            } else {
                "Select"
            }),
            act(Action::ToggleSelect),
        );
        if matches!(pick, Pick::Link(_)) {
            menu = menu.action(Icon::Copy, cx.tr("Copy link"), act(Action::Copy));
        } else {
            let photo = self
                .library
                .as_ref()
                .and_then(|library| match pick {
                    Pick::Media(index) => library.media.get(index),
                    Pick::Status(index) => library.status.get(index),
                    _ => None,
                })
                .is_some_and(|item| item.media.fetch.kind == ContentKind::Photo);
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
            // The downloaded file only; a link has none, a
            // status item not downloaded yet has none either,
            // and the message itself is never touched from here.
            let on_disk = self
                .library
                .as_ref()
                .and_then(|library| match pick {
                    Pick::Media(index) => library.media.get(index),
                    Pick::Doc(index) => library.docs.get(index),
                    Pick::Status(index) => library.status.get(index),
                    _ => None,
                })
                .is_some_and(|item| item.downloaded && item.media.file.is_some());
            if on_disk {
                menu = menu
                    .action(
                        Icon::Edit,
                        cx.tr("Rename file"),
                        act(Action::Use(MediaUse::Rename)),
                    )
                    .action(
                        Icon::Archive,
                        cx.tr("Show in folder"),
                        act(Action::ShowInFolder),
                    )
                    .danger(Icon::Trash, cx.tr("Remove file"), act(Action::Remove));
            }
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
        if let Pick::Recording(index) = pick {
            match action {
                Action::Use(_) => {
                    if let Some(recording) = library.recordings.get(index) {
                        cx.open_with_system(&recording.path);
                    }
                }
                Action::ShowInFolder => {
                    if let Some(recording) = library.recordings.get(index) {
                        super::reveal(&recording.path, cx);
                    }
                }
                Action::ToggleSelect => {
                    self.selecting = true;
                    self.toggle_pick(pick, false, cx);
                }
                Action::Remove => self.ask_remove(vec![pick], 0, cx),
                Action::GoTo | Action::Copy => {}
            }
            return;
        }
        let (media, link) = match pick {
            Pick::Media(index) => (library.media.get(index), None),
            Pick::Doc(index) => (library.docs.get(index), None),
            Pick::Status(index) => (library.status.get(index), None),
            Pick::Link(index) => (None, library.links.get(index)),
            Pick::Recording(_) => (None, None),
        };
        match action {
            Action::Use(how) => {
                if let Some(item) = media {
                    let chats = if matches!(pick, Pick::Status(_)) {
                        vec![ChatId::new("status@broadcast")]
                    } else if self.global {
                        vec![item.chat.clone()]
                    } else {
                        self.chats.clone()
                    };
                    let shelf = self.viewer_shelf();
                    cx.emit(MediaChosen(item.media.clone(), how, chats, shelf));
                } else if let Some(link) = link {
                    if natizap_protocol::safe_sender_url(&link.target) { cx.open_url(&link.target); }
                }
            }
            Action::GoTo => {
                let wanted = media
                    .map(|item| {
                        (
                            SharedString::from(item.media.fetch.message_id.clone()),
                            item.sent_at,
                            item.chat.clone(),
                        )
                    })
                    .or_else(|| {
                        link.map(|link| (link.message_id.clone(), link.sent_at, link.chat.clone()))
                    });
                if let Some((id, sent_at, chat)) = wanted {
                    cx.emit(MessageWanted {
                        id,
                        sent_at,
                        chats: if self.global {
                            vec![chat]
                        } else {
                            self.chats.clone()
                        },
                    });
                }
            }
            Action::ToggleSelect => {
                self.selecting = true;
                self.toggle_pick(pick, false, cx);
            }
            Action::Copy => {
                if let Some(link) = link {
                    cx.write_to_clipboard(ClipboardItem::new_string(link.target.to_string()));
                }
            }
            Action::Remove => self.ask_remove(vec![pick], 0, cx),
            Action::ShowInFolder => {
                if let Some(file) = media.and_then(|item| item.media.file.as_ref()) {
                    super::reveal(file, cx);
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
    ToggleSelect,
    Copy,
    /// Show the downloaded file in its folder.
    ShowInFolder,
    /// Remove the downloaded file from this computer, asking first.
    Remove,
}

fn open_label(pick: Pick) -> &'static str {
    match pick {
        Pick::Media(_) | Pick::Doc(_) | Pick::Status(_) | Pick::Recording(_) => "Open",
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
