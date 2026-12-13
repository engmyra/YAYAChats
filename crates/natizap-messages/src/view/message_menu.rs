//! What a right click on a message offers, and the question deleting asks.

use std::path::Path;

use gpui::prelude::*;
use gpui::{
    App, ClipboardItem, Context, Pixels, Point, SharedString, WeakEntity, div, px, rgb, svg,
};
use natizap_protocol::{ContentKind, PinFor};
use natizap_ui::Tr as _;
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{AlertDialog, ButtonVariant, Icon, Menu, fill};

use super::ConversationView;
use super::header::PINNED_HEIGHT;
use super::thread::{replies_label, reply_count};
use crate::items::{Body, Bubble, Item};
use crate::log::Pinned;
use crate::log::Translation;
use crate::message::Delivery;

/// The message a menu or the delete question is about.
#[derive(Debug, Clone)]
pub(super) enum MessagePopup {
    /// The right-click menu, where the click happened.
    Menu(SharedString, Point<Pixels>),
    /// Asking how to delete.
    Deleting(SharedString),
    /// Asking how long to pin for.
    Pinning(SharedString),
    /// Asking when to be reminded.
    Reminding(SharedString),
    /// Asking before downloading the translation models.
    Translating(SharedString),
}

impl ConversationView {
    /// Asks how to delete message `id`.
    pub(super) fn ask_to_delete(&mut self, id: SharedString, cx: &mut Context<Self>) {
        self.message_popup = Some(MessagePopup::Deleting(id));
        cx.notify();
    }

    /// Opens the actions of message `id` at `position`.
    pub(crate) fn open_message_menu(
        &mut self,
        id: SharedString,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.close_popups(cx);
        self.message_popup = Some(MessagePopup::Menu(id, position));
        cx.notify();
    }

    pub(super) fn bubble(&self, id: &SharedString, cx: &Context<Self>) -> Option<Bubble> {
        self.log
            .read(cx)
            .items(self.pane)
            .iter()
            .find_map(|item| match item {
                Item::Bubble(bubble) if bubble.id == *id => Some(bubble.as_ref().clone()),
                _ => None,
            })
    }

    /// The open menu or question, if any.
    pub(super) fn message_popup(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        match self.message_popup.as_ref()? {
            MessagePopup::Menu(id, position) => {
                let bubble = self.bubble(id, cx)?;
                let pinned = self
                    .log
                    .read(cx)
                    .pinned(self.pane)
                    .is_some_and(|pinned| pinned.id == bubble.id);
                // A sticker's or a GIF's own action comes first.
                let start = self.with_favorite_sticker(Menu::new(), &bubble, cx);
                let start = self.with_favorite_gif(start, &bubble, cx);
                // The selection, when it takes in some of this message.
                let selected = self
                    .selection
                    .as_ref()
                    .filter(|selection| {
                        selection.touches(&bubble.id, self.log.read(cx).items(self.pane))
                    })
                    .and_then(|_| self.selected_text(cx));
                let reminder = self.log.read(cx).reminder_at(&bubble.id);
                let translated = self.log.read(cx).translations().get(&*bubble.id).cloned();
                let replies = reply_count(self.log.read(cx).items(self.pane), &bubble.id);
                Some(
                    Self::menu(
                        &bubble, pinned, reminder, translated, selected, replies, start, cx,
                    )
                    .at(*position)
                    .into_any_element(),
                )
            }
            MessagePopup::Deleting(id) => {
                let bubble = self.bubble(id, cx)?;
                Some(Self::delete_dialog(&bubble, cx).into_any_element())
            }
            MessagePopup::Pinning(id) => {
                let bubble = self.bubble(id, cx)?;
                Some(Self::pin_dialog(&bubble, cx).into_any_element())
            }
            MessagePopup::Reminding(id) => {
                let bubble = self.bubble(id, cx)?;
                Some(self.remind_dialog(&bubble, cx).into_any_element())
            }
            MessagePopup::Translating(id) => {
                let bubble = self.bubble(id, cx)?;
                Some(self.translate_dialog(&bubble, cx).into_any_element())
            }
        }
    }

    /// Reply, copy, react and delete, as on the phone, after what `start`
    /// already offers. Copy only shows for messages with text, and only
    /// delete for deleted ones; `selected`, the part of the text selected,
    /// can be copied on its own. `reminder` is when the message is to be
    /// reminded of, if it is; `translated`, how its translation stands.
    fn menu(
        bubble: &Bubble,
        pinned: bool,
        reminder: Option<i64>,
        translated: Option<Translation>,
        selected: Option<String>,
        replies: usize,
        start: Menu,
        cx: &mut Context<Self>,
    ) -> Menu {
        let view = cx.weak_entity();
        let close = {
            let view = view.clone();
            move |_: &mut gpui::Window, cx: &mut App| {
                let _ = view.update(cx, ConversationView::close_message_popup);
            }
        };
        let deleted = matches!(bubble.body, Body::Deleted);
        let text = match &bubble.body {
            Body::Content {
                text: Some(text), ..
            } => Some(text.text.to_string()),
            _ => None,
        };
        let mut menu = start.on_dismiss(close);
        // A text alone: sending a failed photo's caption again would lose
        // the photo.
        let failed_text = bubble.delivery == Delivery::Failed && bubble.media.is_none();
        if let (true, Some(text)) = (failed_text, &bubble.source_text) {
            let (sending, id, text) = (view.clone(), bubble.id.to_string(), text.clone());
            menu = menu.action(Icon::Send, cx.tr("Send again"), move |_, cx| {
                let _ = sending.update(cx, |view, cx| {
                    view.close_message_popup(cx);
                    let pane = view.pane;
                    view.log.update(cx, |log, cx| {
                        log.send_again(pane, id.clone(), text.clone(), cx);
                    });
                });
            });
        }
        // A message WhatsApp never took is only on this computer: it can be
        // sent again, copied or deleted, nothing more.
        let taken = bubble.delivery != Delivery::Failed;
        if !deleted {
            if taken {
                let (replying, replied) = (view.clone(), bubble.clone());
                menu = menu.action(Icon::Reply, cx.tr("Reply"), move |_, cx| {
                    let _ = replying.update(cx, |view, cx| {
                        view.close_message_popup(cx);
                        view.reply_to(&replied, cx);
                    });
                });
            }
            if replies > 0 {
                let (threading, id) = (view.clone(), bubble.id.clone());
                menu = menu.action(
                    Icon::Reply,
                    format!("{} · {}", cx.tr("View replies"), replies_label(replies, cx)),
                    move |_, cx| {
                        let _ = threading.update(cx, |view, cx| {
                            view.open_thread(id.clone(), cx);
                        });
                    },
                );
            }
            if Self::can_edit(bubble) {
                let (editing, edited) = (view.clone(), bubble.clone());
                menu = menu.action(Icon::Edit, cx.tr("Edit"), move |window, cx| {
                    let _ = editing.update(cx, |view, cx| {
                        view.close_message_popup(cx);
                        view.edit(&edited, window, cx);
                    });
                });
            }
            if let Some(selected) = selected {
                let copying = view.clone();
                menu = menu.action(Icon::Copy, cx.tr("Copy selection"), move |_, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(selected.clone()));
                    let _ = copying.update(cx, ConversationView::close_message_popup);
                });
            }
            if let Some(text) = text {
                let copying = view.clone();
                menu = menu.action(Icon::Copy, cx.tr("Copy"), move |_, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                    let _ = copying.update(cx, ConversationView::close_message_popup);
                });
            }
            menu = Self::with_translation(menu, bubble, translated.as_ref(), &view, cx);
            if taken {
                menu = Self::with_live_actions(menu, bubble, pinned, &view, cx);
                menu = Self::with_reminder(menu, bubble, reminder, &view, cx);
            }
            if taken && bubble.from_me {
                let (showing, shown) = (view.clone(), bubble.clone());
                menu = menu.action(Icon::Checks, cx.tr("Info"), move |_, cx| {
                    let _ = showing.update(cx, |view, cx| {
                        view.close_message_popup(cx);
                        view.show_info(&shown, cx);
                    });
                });
            }
            menu = menu.separator();
        }
        let id = bubble.id.clone();
        menu.danger(Icon::Trash, cx.tr("Delete"), move |_, cx| {
            let _ = view.update(cx, |view, cx| view.ask_to_delete(id.clone(), cx));
        })
    }

    /// React, save, forward, pin, star and select: what a message
    /// WhatsApp has can be done with.
    fn with_live_actions(
        mut menu: Menu,
        bubble: &Bubble,
        pinned: bool,
        view: &WeakEntity<ConversationView>,
        cx: &App,
    ) -> Menu {
        let (reacting, id) = (view.clone(), bubble.id.clone());
        menu = menu.action(Icon::Emoji, cx.tr("React"), move |_, cx| {
            let _ = reacting.update(cx, |view, cx| {
                view.close_message_popup(cx);
                view.toggle_reactions(&id, cx);
            });
        });
        menu = with_saving(menu, bubble, view, cx);
        menu = with_forward(menu, bubble, view, cx);
        menu = with_pin(menu, bubble, pinned, view, cx);
        menu = with_star(menu, bubble, view, cx);
        let (marking, id) = (view.clone(), bubble.id.clone());
        menu.action(Icon::Check, cx.tr("Select"), move |_, cx| {
            let _ = marking.update(cx, |view, cx| {
                view.close_message_popup(cx);
                view.start_marking(id.clone(), cx);
            });
        })
    }

    /// Delete for everyone, offered for this account's own messages only,
    /// or for this account's devices.
    fn delete_dialog(bubble: &Bubble, cx: &mut Context<Self>) -> AlertDialog {
        let view = cx.weak_entity();
        let close = {
            let view = view.clone();
            move |_: &mut gpui::Window, cx: &mut App| {
                let _ = view.update(cx, ConversationView::close_message_popup);
            }
        };
        let mine = bubble.from_me
            && !matches!(bubble.body, Body::Deleted)
            && bubble.delivery != Delivery::Failed;
        let mut dialog =
            AlertDialog::new(cx.tr("Delete message?"), close.clone()).description(cx.tr(if mine {
                "Delete it for everyone in this chat, or only from your devices."
            } else {
                "It is deleted from your devices; others still see it."
            }));
        dialog = dialog.action(cx.tr("Cancel"), ButtonVariant::Ghost, close);
        let (id, from_me, sender) = (
            bubble.id.to_string(),
            bubble.from_me,
            bubble.participant.clone(),
        );
        {
            let (view, id) = (view.clone(), id.clone());
            dialog = dialog.action(
                cx.tr("Delete for me"),
                ButtonVariant::Secondary,
                move |_, cx| {
                    let _ = view.update(cx, |view, cx| {
                        view.close_message_popup(cx);
                        let pane = view.pane;
                        view.log.update(cx, |log, cx| {
                            log.delete_for_me(pane, id.clone(), from_me, sender.as_ref(), cx);
                        });
                    });
                },
            );
        }
        if mine {
            dialog = dialog.action(
                cx.tr("Delete for everyone"),
                ButtonVariant::Danger,
                move |_, cx| {
                    let _ = view.update(cx, |view, cx| {
                        view.close_message_popup(cx);
                        let pane = view.pane;
                        view.log
                            .update(cx, |log, cx| log.delete_for_everyone(pane, id.clone(), cx));
                    });
                },
            );
        }
        dialog
    }

    /// How long to pin for: 24 hours, 7 days or 30 days, as on the phone.
    fn pin_dialog(bubble: &Bubble, cx: &mut Context<Self>) -> AlertDialog {
        let view = cx.weak_entity();
        let close = {
            let view = view.clone();
            move |_: &mut gpui::Window, cx: &mut App| {
                let _ = view.update(cx, ConversationView::close_message_popup);
            }
        };
        let mut dialog = AlertDialog::new(cx.tr("Choose how long your pin lasts"), close.clone())
            .description(cx.tr("You can unpin at any time."))
            .action(cx.tr("Cancel"), ButtonVariant::Ghost, close);
        for pin in PinFor::ALL {
            let view = view.clone();
            let (id, from_me, sender) = (
                bubble.id.to_string(),
                bubble.from_me,
                bubble.participant.clone(),
            );
            dialog = dialog.action(
                cx.tr(pin.label()),
                ButtonVariant::Secondary,
                move |_, cx| {
                    let _ = view.update(cx, |view, cx| {
                        view.close_message_popup(cx);
                        let pane = view.pane;
                        view.log.update(cx, |log, cx| {
                            log.set_pinned(
                                pane,
                                id.clone(),
                                from_me,
                                sender.as_ref(),
                                Some(pin),
                                cx,
                            );
                        });
                    });
                },
            );
        }
        dialog
    }

    /// The pinned message under the header; clicking it scrolls to the
    /// message when it is among those loaded.
    pub(super) fn pinned_bar(
        &self,
        pinned: &Pinned,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = *cx.theme();
        let index = self
            .log
            .read(cx)
            .items(self.pane)
            .iter()
            .position(|item| matches!(item, Item::Bubble(bubble) if bubble.id == pinned.id));
        div()
            .id("pinned")
            .h(px(PINNED_HEIGHT))
            .flex_none()
            .flex()
            .items_center()
            .gap_3()
            .mx_3()
            .px_4()
            .rounded_full()
            .bg(theme.glass_fill())
            .map(|bar| theme.glass(bar))
            .text_size(px(13.5))
            .when(index.is_some(), |bar| {
                bar.cursor_pointer().hover(|bar| bar.bg(rgb(theme.raised)))
            })
            .on_click(cx.listener(move |this, _, _, _| {
                if let Some(index) = index {
                    this.messages.scroll_to_reveal_item(index);
                }
            }))
            .child(
                svg()
                    .path(Icon::Pin.path())
                    .size(px(15.0))
                    .flex_none()
                    .text_color(rgb(theme.muted)),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(theme.text))
                    .child(pinned.text.read(|text| cx.tr(text))),
            )
    }

    pub(super) fn close_message_popup(&mut self, cx: &mut Context<Self>) {
        if self.message_popup.take().is_some() {
            cx.notify();
        }
    }
}

/// Forward: asks the app which chats to send the message to.
/// Copy image for photos, and Save as for any attachment.
fn with_saving(
    mut menu: Menu,
    bubble: &Bubble,
    view: &WeakEntity<ConversationView>,
    cx: &App,
) -> Menu {
    let Some(media) = bubble.media.clone() else {
        return menu;
    };
    if media.fetch.kind == ContentKind::Photo {
        let (copying, copying_media) = (view.clone(), media.clone());
        menu = menu.action(Icon::Copy, cx.tr("Copy image"), move |_, cx| {
            let _ = copying.update(cx, |view, cx| {
                view.close_message_popup(cx);
                view.copy_media_image(&copying_media, cx);
            });
        });
        let (editing, editing_media) = (view.clone(), media.clone());
        menu = menu.action(Icon::Edit, cx.tr("Edit"), move |window, cx| {
            let _ = editing.update(cx, |view, cx| {
                view.close_message_popup(cx);
                view.edit_photo(&editing_media, false, window, cx);
            });
        });
        let (resending, resending_media) = (view.clone(), media.clone());
        menu = menu.action(Icon::Send, cx.tr("Edit and resend"), move |window, cx| {
            let _ = resending.update(cx, |view, cx| {
                view.close_message_popup(cx);
                view.edit_photo(&resending_media, true, window, cx);
            });
        });
    }
    if !bubble.album.is_empty() {
        // Download all fetches what is missing into the download
        // folder; Save all to… copies what is already downloaded
        // into a folder the user picks. Each is offered only when
        // it has something to do.
        let here =
            |media: &crate::items::MediaView| media.file.as_deref().is_some_and(Path::exists);
        let downloaded = bubble
            .media
            .iter()
            .chain(&bubble.album)
            .filter(|media| here(media))
            .count();
        let remaining = bubble
            .media
            .iter()
            .chain(&bubble.album)
            .filter(|media| !here(media))
            .count();
        if remaining > 0 {
            let (downloading, album_bubble) = (view.clone(), bubble.clone());
            menu = menu.action(
                Icon::Download,
                fill(
                    cx.tr("Download all ({count} remaining) to download folder"),
                    &[("count", &remaining.to_string())],
                ),
                move |_, cx| {
                    let _ = downloading.update(cx, |view, cx| {
                        view.close_message_popup(cx);
                        view.download_album(&album_bubble, cx);
                    });
                },
            );
        }
        if downloaded > 0 {
            let (saving, album_bubble) = (view.clone(), bubble.clone());
            let label = fill(
                cx.tr("Save all ({count} downloaded) to…"),
                &[("count", &downloaded.to_string())],
            );
            menu = menu.action(Icon::Archive, label, move |_, cx| {
                let _ = saving.update(cx, |view, cx| {
                    view.close_message_popup(cx);
                    view.save_downloaded_album(&album_bubble, cx);
                });
            });
        }
    }
    let (showing, shown) = (view.clone(), media.clone());
    menu = menu.action(Icon::Archive, cx.tr("Show in folder"), move |_, cx| {
        let _ = showing.update(cx, |view, cx| {
            view.close_message_popup(cx);
            view.show_media_in_folder(&shown, cx);
        });
    });
    if matches!(
        media.fetch.kind,
        ContentKind::Video | ContentKind::VoiceMessage | ContentKind::Audio
    ) {
        let (opening, opened) = (view.clone(), media.clone());
        menu = menu.action(
            Icon::Play,
            cx.tr("Open with system player"),
            move |_, cx| {
                let _ = opening.update(cx, |view, cx| {
                    view.close_message_popup(cx);
                    view.open_media_external(&opened, cx);
                });
            },
        );
    }
    let (opening, opened) = (view.clone(), media.clone());
    menu = menu.action(Icon::PopOut, cx.tr("Open file"), move |_, cx| {
        let _ = opening.update(cx, |view, cx| {
            view.close_message_popup(cx);
            view.open_media_external(&opened, cx);
        });
    });
    let view = view.clone();
    menu.action(Icon::Download, cx.tr("Save as…"), move |_, cx| {
        let _ = view.update(cx, |view, cx| {
            view.close_message_popup(cx);
            ConversationView::save_media_as(&media, cx);
        });
    })
}

fn with_forward(
    menu: Menu,
    bubble: &Bubble,
    view: &WeakEntity<ConversationView>,
    cx: &App,
) -> Menu {
    if !bubble.forwardable() {
        return menu;
    }
    let (view, bubble) = (view.clone(), bubble.clone());
    menu.action(Icon::Forward, cx.tr("Forward"), move |_, cx| {
        let _ = view.update(cx, |view, cx| view.forward(&bubble, cx));
    })
}

/// Pin asks for how long; unpin is immediate.
fn with_pin(
    menu: Menu,
    bubble: &Bubble,
    pinned: bool,
    view: &WeakEntity<ConversationView>,
    cx: &App,
) -> Menu {
    let view = view.clone();
    let (id, from_me, sender) = (
        bubble.id.clone(),
        bubble.from_me,
        bubble.participant.clone(),
    );
    menu.action(
        Icon::Pin,
        cx.tr(if pinned { "Unpin" } else { "Pin" }),
        move |_, cx| {
            let _ = view.update(cx, |view, cx| {
                if pinned {
                    view.close_message_popup(cx);
                    let pane = view.pane;
                    view.log.update(cx, |log, cx| {
                        log.set_pinned(pane, id.to_string(), from_me, sender.as_ref(), None, cx);
                    });
                } else {
                    view.message_popup = Some(MessagePopup::Pinning(id.clone()));
                    cx.notify();
                }
            });
        },
    )
}

fn with_star(menu: Menu, bubble: &Bubble, view: &WeakEntity<ConversationView>, cx: &App) -> Menu {
    let view = view.clone();
    let (id, from_me, sender, starred) = (
        bubble.id.to_string(),
        bubble.from_me,
        bubble.participant.clone(),
        bubble.starred,
    );
    menu.action(
        Icon::Star,
        cx.tr(if starred { "Unstar" } else { "Star" }),
        move |_, cx| {
            let _ = view.update(cx, |view, cx| {
                view.close_message_popup(cx);
                let pane = view.pane;
                view.log.update(cx, |log, cx| {
                    log.set_starred(pane, id.clone(), from_me, sender.as_ref(), !starred, cx);
                });
            });
        },
    )
}
