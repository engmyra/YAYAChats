//! What a right click on a message offers, and the question deleting asks.

use std::path::Path;

use gpui::prelude::*;
use gpui::{App, ClipboardItem, Context, Pixels, Point, SharedString, WeakEntity, div, px, rgb};
use natizap_protocol::{ChatId, ContentKind, Extra, PinFor};
use natizap_ui::Tr as _;
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{AlertDialog, Button, ButtonSize, ButtonVariant, Icon, Menu, fill};

use super::ConversationView;
use super::thread::{replies_label, reply_count};
use crate::items::{Body, Bubble, Item, MediaView};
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
    /// Renaming this attachment's downloaded file (fix262).
    Renaming(MediaView),
    /// Adding or editing the local note beside this bubble (fix263).
    Noting(SharedString),
    /// Saving these messages to a topic (fix467, fix468).
    Topics(ChatId, Vec<Vec<String>>),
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
                // A picture folded into an album carries its own
                // message id; its bubble is the album head's.
                // Matching only the head id left Reply/Forward off
                // every folded picture in the viewer.
                Item::Bubble(bubble) if bubble.holds(id) => Some(bubble.as_ref().clone()),
                _ => None,
            })
    }

    /// The open menu or question, if any.
    pub(super) fn message_popup(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        match self.message_popup.as_ref()? {
            MessagePopup::Menu(id, position) => {
                let bubble = self.bubble(id, cx)?;
                // Pinned now, this bubble or a picture folded
                // into its album: the menu offers Unpin.
                let pinned = bubble.pinned;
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
                let admin = self.own_admin(cx);
                Some(Self::delete_dialog(&bubble, admin, cx).into_any_element())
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
            MessagePopup::Renaming(media) => Some(self.rename_dialog(media, cx).into_any_element()),
            MessagePopup::Noting(id) => {
                let bubble = self.bubble(id, cx)?;
                Some(self.note_dialog(&bubble, cx).into_any_element())
            }
            MessagePopup::Topics(chat, ids) => {
                Some(self.topic_dialog(chat, ids, cx).into_any_element())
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
        // A failed scheduled-call invitation goes again as the
        // invitation (fix389), never as its title in a plain text:
        // that is the message the invited phone showed, with no
        // card and no Join on it.
        // Unsent (fix549): failed, or still `sending` hung on
        // a dead connection — both offer Resend by right-click.
        let unsent = matches!(bubble.delivery, Delivery::Failed | Delivery::Sending);
        let failed_scheduled = match &bubble.body {
            Body::Content {
                extra: Some(extra @ Extra::ScheduledCall(_)),
                ..
            } if unsent => Some(extra.clone()),
            _ => None,
        };
        if let Some(extra) = failed_scheduled {
            let (sending, id) = (view.clone(), bubble.id.to_string());
            menu = menu.action(Icon::Send, cx.tr("Resend"), move |_, cx| {
                let extra = extra.clone();
                let _ = sending.update(cx, |view, cx| {
                    view.close_message_popup(cx);
                    let pane = view.pane;
                    view.log.update(cx, |log, cx| {
                        log.send_extra_again(pane, id.clone(), extra, cx);
                    });
                });
            });
        }
        // A text alone: sending a failed photo's caption again would lose
        // the photo. A scheduled call's title is not a text to send
        // again either; the branch above sends the invitation.
        let failed_text = unsent
            && bubble.media.is_none()
            && !matches!(
                &bubble.body,
                Body::Content {
                    extra: Some(Extra::ScheduledCall(_)),
                    ..
                }
            );
        if let (true, Some(text)) = (failed_text, &bubble.source_text) {
            let (sending, id, text) = (view.clone(), bubble.id.to_string(), text.clone());
            menu = menu.action(Icon::Send, cx.tr("Resend"), move |_, cx| {
                let _ = sending.update(cx, |view, cx| {
                    view.close_message_popup(cx);
                    let pane = view.pane;
                    view.log.update(cx, |log, cx| {
                        log.send_again(pane, id.clone(), text.clone(), cx);
                    });
                });
            });
        }
        // A failed file with its kept copy on disk can go again as
        // itself, caption included (fix269); view-once (sealed)
        // never, and an album head retries only its own file.
        if unsent
            && bubble.sealed.is_none()
            && let Some(media) = &bubble.media
            && let Some(file) = &media.file
        {
            let (sending, id, file, caption, kind) = (
                view.clone(),
                bubble.id.to_string(),
                file.clone(),
                bubble.source_text.clone(),
                media.fetch.kind,
            );
            menu = menu.action(Icon::Send, cx.tr("Resend"), move |_, cx| {
                let _ = sending.update(cx, |view, cx| {
                    view.close_message_popup(cx);
                    let pane = view.pane;
                    view.log.update(cx, |log, cx| {
                        log.send_file_again(
                            pane,
                            id.clone(),
                            file.clone(),
                            caption.clone(),
                            kind,
                            cx,
                        );
                    });
                });
            });
        }
        // A message WhatsApp never took is only on this computer: it can be
        // sent again, copied or deleted, nothing more.
        let taken = !unsent;
        if !deleted {
            if taken {
                let (replying, replied) = (view.clone(), bubble.clone());
                menu = menu.action(Icon::Reply, cx.tr("Reply"), move |window, cx| {
                    let _ = replying.update(cx, |view, cx| {
                        view.close_message_popup(cx);
                        view.reply_to(&replied, window, cx);
                    });
                });
            }
            if taken && bubble.chat.is_group() && !bubble.from_me && bubble.sender.is_some() {
                let (replying, replied) = (view.clone(), bubble.clone());
                menu = menu.action(Icon::Reply, cx.tr("Reply privately"), move |_, cx| {
                    let _ = replying.update(cx, |view, cx| {
                        view.close_message_popup(cx);
                        view.reply_privately(&replied, cx);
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
                // A photo's caption edit and its photo edit are
                // different actions; name each for what it edits
                // instead of two rows both saying Edit (fix270).
                let label = if bubble
                    .media
                    .as_ref()
                    .is_some_and(|media| media.fetch.kind == ContentKind::Photo)
                {
                    cx.tr("Edit caption")
                } else {
                    cx.tr("Edit")
                };
                menu = menu.action(Icon::Edit, label, move |window, cx| {
                    let _ = editing.update(cx, |view, cx| {
                        view.close_message_popup(cx);
                        view.edit(&edited, window, cx);
                    });
                });
            }
            let has_selection = selected.is_some();
            if let Some(selected) = selected {
                let copying = view.clone();
                menu = menu.action(Icon::Copy, cx.tr("Copy selection"), move |_, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(selected.clone()));
                    let _ = copying.update(cx, ConversationView::close_message_popup);
                });
            }
            // One Copy row (fix270): a photo's Copy copies the
            // image (in with_saving below), so the caption gets
            // no second Copy row; selecting caption text still
            // offers Copy selection above. A selection likewise
            // replaces the whole-text Copy.
            // A failed photo gets no live actions below, so
            // its caption Copy stays.
            let photo = taken
                && bubble
                    .media
                    .as_ref()
                    .is_some_and(|media| media.fetch.kind == ContentKind::Photo);
            if let Some(text) = text.filter(|_| !photo && !has_selection) {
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
                menu = Self::with_task(menu, bubble, &view, cx);
                let (saving, chat) = (view.clone(), bubble.chat.clone());
                // One group: an album bubble saves as ONE
                // wallet item holding all its photos (fix508).
                let ids: Vec<Vec<String>> = vec![
                    std::iter::once(bubble.id.to_string())
                        .chain(
                            bubble
                                .album
                                .iter()
                                .map(|media| media.fetch.message_id.clone()),
                        )
                        .collect(),
                ];
                menu = menu.action(Icon::Summary, cx.tr("Save to wallet"), move |_, cx| {
                    let _ = saving.update(cx, |view, cx| {
                        view.open_topic_picker(chat.clone(), ids.clone(), cx);
                    });
                });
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

    /// Delete for everyone — this account's own messages, and another
    /// member's where this account is a group admin (fix353b) — or for
    /// this account's devices.
    fn delete_dialog(bubble: &Bubble, admin: bool, cx: &mut Context<Self>) -> AlertDialog {
        let view = cx.weak_entity();
        let close = {
            let view = view.clone();
            move |_: &mut gpui::Window, cx: &mut App| {
                let _ = view.update(cx, ConversationView::close_message_popup);
            }
        };
        // Another member's message may go for everyone too, where this
        // account is a group admin (fix353b).
        let for_everyone = (bubble.from_me || admin)
            && !matches!(bubble.body, Body::Deleted)
            && bubble.delivery != Delivery::Failed;
        let mut dialog = AlertDialog::new(cx.tr("Delete message?"), close.clone()).description(
            cx.tr(if for_everyone {
                "Delete it for everyone in this chat, or only from your devices."
            } else {
                "It is deleted from your devices; others still see it."
            }),
        );
        dialog = dialog.action(cx.tr("Cancel"), ButtonVariant::Ghost, close);
        let (id, from_me, sender) = (
            bubble.id.to_string(),
            bubble.from_me,
            bubble.participant.clone(),
        );
        {
            let (view, id, sender) = (view.clone(), id.clone(), sender.clone());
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
        if for_everyone {
            dialog = dialog.action(
                cx.tr("Delete for everyone"),
                ButtonVariant::Danger,
                move |_, cx| {
                    let _ = view.update(cx, |view, cx| {
                        view.close_message_popup(cx);
                        let pane = view.pane;
                        view.log.update(cx, |log, cx| {
                            log.delete_for_everyone(pane, id.clone(), from_me, sender.as_ref(), cx)
                        });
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

    /// Opens the rename dialog for `media`'s downloaded file,
    /// its current name ready to edit. The viewer closes first:
    /// the dialog stands over the chat, not the carousel.
    pub(crate) fn ask_to_rename(&mut self, media: MediaView, cx: &mut Context<Self>) {
        // Only the part after the fixed date-time prefix is
        // edited; the input starts on that part alone.
        let current = rename_suffix(&media);
        self.close_carousel(cx);
        self.rename_error = None;
        self.rename_input =
            cx.new(|cx| natizap_ui::TextInput::new("New file name", cx).starting_with(&current));
        self.message_popup = Some(MessagePopup::Renaming(media));
        cx.notify();
    }

    /// Rename file (fix262): type the new name, extension kept.
    /// A refused name stays in the dialog with the reason.
    fn rename_dialog(&self, media: &MediaView, cx: &mut Context<Self>) -> AlertDialog {
        let view = cx.weak_entity();
        let close = {
            let view = view.clone();
            move |_: &mut gpui::Window, cx: &mut App| {
                let _ = view.update(cx, ConversationView::close_message_popup);
            }
        };
        let theme = *cx.theme();
        let hint = self.rename_error.clone().unwrap_or_else(|| {
            cx.tr(
                "The extension stays fixed. The date and time stay in the media folder name only.",
            )
            .into()
        });
        // Fix282: no date-time shown here; it stays in the
        // media folder file name only.
        let extension = rename_extension(media);
        let media = media.clone();
        AlertDialog::new(cx.tr("Rename file"), close.clone())
            .body(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .px_3()
                            .h(px(36.0))
                            .flex()
                            .items_center()
                            .rounded_full()
                            .bg(rgb(theme.raised))
                            .text_size(px(14.0))
                            .child(div().flex_1().min_w_0().child(self.rename_input.clone()))
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(rgb(theme.muted))
                                    .child(extension),
                            ),
                    )
                    .child(
                        div()
                            .px_2()
                            .text_size(px(12.5))
                            .text_color(rgb(if self.rename_error.is_some() {
                                theme.alert
                            } else {
                                theme.muted
                            }))
                            .child(hint),
                    ),
            )
            .action(cx.tr("Cancel"), ButtonVariant::Ghost, close)
            .action(cx.tr("Rename"), ButtonVariant::Primary, move |_, cx| {
                let _ = view.update(cx, |view, cx| {
                    let typed = view.rename_input.read(cx).text().to_owned();
                    let Some(file) = media.file.clone() else {
                        view.rename_error =
                            Some(cx.tr("This file is not on this computer anymore.").into());
                        cx.notify();
                        return;
                    };
                    let done = view.log.update(cx, |log, cx| {
                        log.rename_media(&media.fetch, &file, &typed, cx)
                    });
                    match done {
                        Ok(_) => view.close_message_popup(cx),
                        Err(reason) => {
                            view.rename_error = Some(reason.into());
                            cx.notify();
                        }
                    }
                });
            })
    }

    /// Opens the local-note dialog for `bubble` (fix263), its
    /// current note ready to edit. The viewer closes first, as
    /// for renaming: the dialog stands over the chat.
    pub(crate) fn ask_to_note(&mut self, bubble: &Bubble, cx: &mut Context<Self>) {
        self.close_carousel(cx);
        self.note_input = cx.new(|cx| {
            natizap_ui::TextInput::new("Note", cx)
                .wrapping()
                .starting_with(bubble.local_note.as_deref().unwrap_or_default())
        });
        self.message_popup = Some(MessagePopup::Noting(bubble.id.clone()));
        cx.notify();
    }

    /// Add/Edit note (fix263): a note only this computer shows
    /// beside the file bubble. Saving an empty note, or Delete
    /// note, takes it away. Nothing is sent to the other side.
    fn note_dialog(&self, bubble: &Bubble, cx: &mut Context<Self>) -> AlertDialog {
        let view = cx.weak_entity();
        let close = {
            let view = view.clone();
            move |_: &mut gpui::Window, cx: &mut App| {
                let _ = view.update(cx, ConversationView::close_message_popup);
            }
        };
        let id = bubble.id.to_string();
        let theme = *cx.theme();
        let typed = self.note_input.read(cx).text().trim().chars().count();
        let mut dialog = AlertDialog::new(
            cx.tr(if bubble.local_note.is_some() {
                "Edit note"
            } else {
                "Add note"
            }),
            close.clone(),
        )
        .description(
            cx.tr("Only you see this note, beside the file. It is not sent to the other side. Maximum 120 characters."),
        )
        .body(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(self.note_input.clone())
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(rgb(if typed > 120 {
                            theme.alert
                        } else {
                            theme.muted
                        }))
                        .child(format!("{typed}/120")),
                ),
        )
        .action(cx.tr("Cancel"), ButtonVariant::Ghost, close);
        if bubble.local_note.is_some() {
            let (view, id) = (view.clone(), id.clone());
            dialog = dialog.action(cx.tr("Delete note"), ButtonVariant::Danger, move |_, cx| {
                let _ = view.update(cx, |view, cx| {
                    view.close_message_popup(cx);
                    view.log
                        .update(cx, |log, _| log.set_local_note(id.clone(), None));
                });
            });
        }
        dialog.action(cx.tr("Save note"), ButtonVariant::Primary, move |_, cx| {
            let _ = view.update(cx, |view, cx| {
                let typed = view.note_input.read(cx).text().to_owned();
                if typed.trim().chars().count() > 120 {
                    cx.notify();
                    return;
                }
                view.close_message_popup(cx);
                view.log
                    .update(cx, |log, _| log.set_local_note(id.clone(), Some(typed)));
            });
        })
    }

    /// Opens the topic picker for `ids` in the open chat.
    pub(super) fn open_topic_picker(
        &mut self,
        chat: ChatId,
        groups: Vec<Vec<String>>,
        cx: &mut Context<Self>,
    ) {
        let ids: Vec<String> = groups.iter().flatten().cloned().collect();
        self.topic_warn = false;
        self.topic_dup = None;
        self.topic_drop = false;
        self.topic_chosen = self
            .topics
            .as_ref()
            .map(|topics| topics.read(cx).holding(&chat, &ids).into_iter().collect())
            .unwrap_or_default();
        self.message_popup = Some(MessagePopup::Topics(chat, groups));
        cx.notify();
    }

    /// The picker: every topic with a tick where these messages
    /// already stand in it, pressing toggles, and a new topic can
    /// be made and saved to in the same step.
    fn topic_dialog(&self, chat: &ChatId, groups: &[Vec<String>], cx: &mut Context<Self>) -> AlertDialog {
        let ids_owned: Vec<String> = groups.iter().flatten().cloned().collect();
        let ids: &[String] = &ids_owned;
        let view = cx.weak_entity();
        let close = {
            let view = view.clone();
            move |_: &mut gpui::Window, cx: &mut App| {
                let _ = view.update(cx, ConversationView::close_message_popup);
            }
        };
        let theme = *cx.theme();
        let chat = Some(chat.clone());
        let mut body = div().flex().flex_col().gap_1();
        if let (Some(topics), Some(chat)) = (&self.topics, &chat) {
            let holding = topics.read(cx).holding(chat, ids);
            if !holding.is_empty() {
                let names: Vec<String> = topics
                    .read(cx)
                    .topics()
                    .iter()
                    .filter(|topic| holding.contains(&topic.id))
                    .map(|topic| topic.name.clone())
                    .collect();
                body = body.child(
                    div()
                        .px_2()
                        .py_1()
                        .text_size(px(13.0))
                        .text_color(rgb(theme.alert))
                        .child(format!(
                            "{}: {}",
                            cx.tr("Already saved in"),
                            names.join(", ")
                        )),
                );
            }
            let chosen_names: Vec<String> = topics
                .read(cx)
                .topics()
                .iter()
                .filter(|topic| self.topic_chosen.contains(&topic.id))
                .map(|topic| topic.name.clone())
                .collect();
            let drop_label = if chosen_names.is_empty() {
                cx.tr("Choose wallet").to_owned()
            } else {
                chosen_names.join(", ")
            };
            body = body.child(
                div()
                    .id("save-wallet-drop")
                    .px_2()
                    .py_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(rgb(theme.line))
                    .cursor_pointer()
                    .hover(|row| row.bg(theme.hover))
                    .on_click({
                        let view = view.clone();
                        move |_, _, cx| {
                            let _ = view.update(cx, |view, cx| {
                                view.topic_drop = !view.topic_drop;
                                cx.notify();
                            });
                        }
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(14.0))
                            .text_color(rgb(theme.text))
                            .child(drop_label),
                    )
                    .child(div().text_color(rgb(theme.muted)).child("▾")),
            );
            for topic in topics.read(cx).topics() {
                if !self.topic_drop {
                    break;
                }
                // Ticked for this save is not already saved
                // (fix561): the tick follows the staged choice,
                // the "Already" label only the exact holding
                // check (this chat + these message ids). Before,
                // ticking any wallet labelled every message
                // "Already in this wallet".
                let chosen = self.topic_chosen.contains(&topic.id);
                let already = holding.contains(&topic.id);
                let (view, topic_id) = (view.clone(), topic.id);
                body = body.child(
                    div()
                        .id(SharedString::from(format!("save-topic-{topic_id}")))
                        .px_2()
                        .py_2()
                        .flex()
                        .items_center()
                        .gap_2()
                        .rounded(px(10.0))
                        .cursor_pointer()
                        .hover(|row| row.bg(theme.hover))
                        .on_click(move |_, _, cx| {
                            let _ = view.update(cx, |view, cx| {
                                if !view.topic_chosen.remove(&topic_id) {
                                    view.topic_chosen.insert(topic_id);
                                }
                                view.topic_warn = false;
                                cx.notify();
                            });
                        })
                        .child(
                            div()
                                .text_size(px(16.0))
                                .text_color(rgb(if chosen {
                                    theme.accent
                                } else {
                                    theme.muted
                                }))
                                .child(if chosen { "☑" } else { "☐" }),
                        )
                        .child(
                            div()
                                .size(px(12.0))
                                .flex_none()
                                .rounded_full()
                                .bg(rgb(topic.color_value())),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(14.5))
                                .text_color(rgb(theme.text))
                                .child(topic.name.clone()),
                        )
                        .when(already, |row| {
                            row.child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(rgb(theme.alert))
                                    .child(cx.tr("Already in this wallet")),
                            )
                            .child(
                                gpui::svg()
                                    .path(Icon::Check.path())
                                    .size(px(16.0))
                                    .text_color(rgb(theme.accent)),
                            )
                        }),
                );
            }
        }
        body = body.child(
            div()
                .pt_2()
                .flex()
                .items_center()
                .gap_2()
                .child(div().flex_1().min_w_0().child(self.topic_input.clone()))
                .child(
                    Button::new("topic-create-save")
                        .icon(Icon::Plus)
                        .label(cx.tr("Add & save"))
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Primary)
                        .on_click({
                            let (view, ids) = (view.clone(), ids.to_vec());
                            move |_, window, cx| {
                                let _ = view.update(cx, |view, cx| {
                                    let name = view.topic_input.read(cx).text().to_owned();
                                    let chat = match &view.message_popup {
                                        Some(MessagePopup::Topics(chat, _)) => Some(chat.clone()),
                                        _ => None,
                                    };
                                    if let (Some(topics), Some(chat)) = (view.topics.clone(), chat)
                                    {
                                        let color = natizap_ui::theme::LABEL_COLORS[topics
                                            .read(cx)
                                            .topics()
                                            .len()
                                            % natizap_ui::theme::LABEL_COLORS.len()]
                                        .0;
                                        let made = topics
                                            .update(cx, |book, cx| book.create(&name, color, cx));
                                        if made.is_none() && !name.trim().is_empty() {
                                            view.topic_dup = Some(
                                                format!(
                                                    "{}: {}",
                                                    cx.tr("A wallet with this name already exists"),
                                                    name.trim()
                                                )
                                                .into(),
                                            );
                                        }
                                        if let Some(id) = made {
                                            view.topic_chosen.insert(id);
                                            view.topic_drop = true;
                                            view.topic_warn = false;
                                            view.topic_input
                                                .update(cx, |input, cx| input.clear(window, cx));
                                        }
                                    }
                                    cx.notify();
                                });
                            }
                        }),
                ),
        );
        body = body.child(
            div()
                .pt_2()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_size(px(13.0))
                        .text_color(rgb(theme.muted))
                        .child(cx.tr("Add Note")),
                )
                .child(self.topic_note_input.clone()),
        );
        if let Some(dup) = &self.topic_dup {
            body = body.child(
                div()
                    .pt_2()
                    .text_size(px(13.0))
                    .text_color(rgb(theme.alert))
                    .child(dup.clone()),
            );
        }
        if self.topic_warn {
            body = body.child(
                div()
                    .pt_2()
                    .text_size(px(13.0))
                    .text_color(rgb(theme.alert))
                    .child(cx.tr("Choose a wallet first, or press Cancel.")),
            );
        }
        let ok = {
            let (view, ids, groups) = (view.clone(), ids.to_vec(), groups.to_vec());
            move |_: &mut gpui::Window, cx: &mut App| {
                let _ = view.update(cx, |view, cx| {
                    let chat = match &view.message_popup {
                        Some(MessagePopup::Topics(chat, _)) => Some(chat.clone()),
                        _ => None,
                    };
                    if !view.topic_chosen.is_empty() {
                        if let (Some(topics), Some(chat)) = (view.topics.clone(), chat) {
                            let holding = topics.read(cx).holding(&chat, &ids);
                            let all: Vec<i64> = topics
                                .read(cx)
                                .topics()
                                .iter()
                                .map(|topic| topic.id)
                                .collect();
                            let note = view.topic_note_input.read(cx).text().to_owned();
                            for topic_id in all {
                                if view.topic_chosen.contains(&topic_id) {
                                    topics.update(cx, |book, cx| {
                                        book.save_groups(topic_id, &chat, &groups, cx)
                                    });
                                    if !note.trim().is_empty() {
                                        // The note stands on the
                                        // item's head; an album
                                        // shows it whole (fix508).
                                        for id in groups.iter().filter_map(|g| g.first()) {
                                            topics.update(cx, |book, cx| {
                                                book.set_entry_note(
                                                    topic_id,
                                                    &chat,
                                                    id,
                                                    Some(&note),
                                                    cx,
                                                )
                                            });
                                        }
                                    }
                                } else if holding.contains(&topic_id) {
                                    topics.update(cx, |book, cx| {
                                        book.remove(topic_id, &chat, &ids, cx)
                                    });
                                }
                            }
                        }
                        view.topic_warn = false;
                        view.close_message_popup(cx);
                    } else {
                        // Nothing chosen: warn, stay open (fix478).
                        view.topic_warn = true;
                        cx.notify();
                    }
                });
            }
        };
        AlertDialog::new(cx.tr("Save to wallet"), close.clone())
            .description(cx.tr("Only on this computer. Nothing is sent."))
            .body(body)
            .action(cx.tr("Cancel"), ButtonVariant::Ghost, close)
            .action(cx.tr("OK"), ButtonVariant::Primary, ok)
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
        // The one Copy row for a photo copies the image
        // (fix270); the caption copy row is suppressed above.
        let (copying, copying_media) = (view.clone(), media.clone());
        menu = menu.action(Icon::Copy, cx.tr("Copy"), move |_, cx| {
            let _ = copying.update(cx, |view, cx| {
                view.close_message_popup(cx);
                view.copy_media_image(&copying_media, cx);
            });
        });
        // One Edit row (fix270): the editor's preview bar
        // offers Send, Save and Copy when done, so the old
        // Edit and resend shortcut row is gone; sending the
        // edited copy is still one press there.
        let (editing, editing_media) = (view.clone(), media.clone());
        menu = menu.action(Icon::Edit, cx.tr("Edit photo"), move |window, cx| {
            let _ = editing.update(cx, |view, cx| {
                view.close_message_popup(cx);
                view.edit_photo(&editing_media, false, window, cx);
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
    // No Open with system player row (fix270): it called the
    // same open_media_external as Open file below, an exact
    // duplicate for video and audio.
    // A document the reader reads can take a main tab like a
    // chat's, not only the reader dialog over this chat.
    let readable = media.fetch.kind == ContentKind::Document
        && media
            .fetch
            .media
            .file_name
            .as_deref()
            .is_some_and(|name| crate::office::DocumentKind::of_name(name).is_some());
    if readable {
        let (tabbing, tabbed) = (view.clone(), media.clone());
        menu = menu.action(Icon::Plus, cx.tr("Open in new tab"), move |_, cx| {
            let _ = tabbing.update(cx, |view, cx| {
                view.close_message_popup(cx);
                view.open_media_in_tab(&tabbed, cx);
            });
        });
    }
    // Dangerous extension (fix551): show real type, offer Remove
    // block (rename .blocked back) instead of opening it.
    let danger_name = media.file.as_deref()
        .map(|f| f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
        .filter(|n| !n.is_empty())
        .or_else(|| media.fetch.media.file_name.clone());
    if let Some(ext) = danger_name.as_deref().and_then(crate::log::downloads::dangerous_extension) {
        let (unblocking, unblocked) = (view.clone(), media.clone());
        menu = menu.action(Icon::PopOut,
            format!("Remove block (.{ext}) — rename in folder"),
            move |_, cx| {
                let _ = unblocking.update(cx, |view, cx| {
                    view.close_message_popup(cx);
                    view.remove_media_block(&unblocked, cx);
                });
            });
    }
    let (opening, opened) = (view.clone(), media.clone());
    menu = menu.action(Icon::PopOut, cx.tr("Open file"), move |_, cx| {
        let _ = opening.update(cx, |view, cx| {
            view.close_message_popup(cx);
            view.open_media_external(&opened, cx);
        });
    });
    if !media.fetch.view_once && media.file.as_deref().is_some_and(Path::exists) {
        let (redownloading, redownloaded) = (view.clone(), media.clone());
        menu = menu.action(Icon::Download, cx.tr("Redownload file"), move |_, cx| {
            let _ = redownloading.update(cx, |view, cx| {
                view.close_message_popup(cx);
                view.redownload_media(&redownloaded, cx);
            });
        });
        let (renaming, renamed) = (view.clone(), media.clone());
        menu = menu.action(Icon::Edit, cx.tr("Rename file"), move |_, cx| {
            let _ = renaming.update(cx, |view, cx| {
                view.close_message_popup(cx);
                view.ask_to_rename(renamed.clone(), cx);
            });
        });
    }
    if !media.fetch.view_once {
        let (noting, noted) = (view.clone(), bubble.clone());
        menu = menu.action(
            Icon::Edit,
            cx.tr(if bubble.local_note.is_some() {
                "Edit note"
            } else {
                "Add note"
            }),
            move |_, cx| {
                let _ = noting.update(cx, |view, cx| {
                    view.close_message_popup(cx);
                    view.ask_to_note(&noted, cx);
                });
            },
        );
    }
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

/// The fixed sending date-time part of `media`'s file name,
/// `YYYY-MM-DD_HH-MM-SS_` local time (fix262): locked in the
/// rename dialog. Stickers keep their unprefixed naming.
fn rename_prefix(media: &MediaView) -> String {
    use chrono::TimeZone as _;
    if media.fetch.kind == ContentKind::Sticker || media.fetch.sent_at <= 0 {
        return String::new();
    }
    chrono::Local
        .timestamp_opt(media.fetch.sent_at, 0)
        .single()
        .map(|sent| format!("{}_", sent.format("%Y-%m-%d_%H-%M-%S")))
        .unwrap_or_default()
}

/// The fixed extension of `media`'s file, with its dot.
fn rename_extension(media: &MediaView) -> String {
    let shown = media
        .file
        .as_deref()
        .and_then(|file| file.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| name.contains('.'))
        .unwrap_or_else(|| media.fetch.save_name());
    Path::new(&shown)
        .extension()
        .map(|ext| format!(".{}", ext.to_string_lossy()))
        .unwrap_or_default()
}

/// The editable part of `media`'s current file name: after the
/// fixed date-time prefix, before the fixed extension.
fn rename_suffix(media: &MediaView) -> String {
    let shown = media
        .file
        .as_deref()
        .and_then(|file| file.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| name.contains('.'))
        .unwrap_or_else(|| media.fetch.save_name());
    let prefix = rename_prefix(media);
    let rest = shown.strip_prefix(&prefix).unwrap_or(&shown);
    // An old file carrying a different date-time prefix: that
    // part is fixed too, replaced by the sending one on rename.
    let rest = if rest.len() > 20
        && rest.as_bytes()[10] == b'_'
        && rest.as_bytes()[19] == b'_'
        && rest[..19]
            .chars()
            .all(|ch| ch.is_ascii_digit() || ch == '-' || ch == '_')
    {
        &rest[20..]
    } else {
        rest
    };
    Path::new(rest)
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| rest.to_owned())
}
