//! The composer under a conversation: attach, emoji, the text field and
//! send, with the reply being composed above them.

use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{
    ClickEvent, Context, Div, Focusable as _, MouseButton, PathPromptOptions, SharedString,
    Stateful, Window, div, point, px, rgb, svg,
};
use natizap_protocol::{Answer, ContentKind, Reply};
use natizap_ui::Tr as _;
use natizap_ui::motion::{fade_in, rise_in};
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{Button, ButtonSize, ButtonVariant, FilesPasted, Icon};

use super::ConversationView;
use crate::quote::quote_block;
use crate::send_preview::{
    PreviewCaptionLeft, PreviewChanged, PreviewClosed, PreviewDiscarded, PreviewMinimized,
    PreviewSent, SendPreview, caption_left, write_pasted,
};
use crate::text_pill::text_pill;

impl ConversationView {
    /// Sends what the composer holds, if anything, and empties it.
    pub(super) fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.composer.read(cx).text().trim().to_owned();
        if text.is_empty() {
            return;
        }
        // An edit sent: what was being written before it is already
        // back in the composer (fix443), so nothing is cleared here.
        if self.finish_edit(&text, window, cx) {
            return;
        }
        let reply = self.replying.take().map(|replying| replying.reply);
        // WhatsApp keeps `@all` for admins in groups over 32: say so
        // plainly and keep the message, instead of sending dead text.
        let mention_all_allowed = self.log.read(cx).mention_all_allowed(self.pane);
        if mention_all_allowed == Some(false) && super::mentions::typed_all(&text) {
            self.show_media_notice(
                "@all is for admins in groups with more than 32 members.",
                cx,
            );
            return;
        }
        self.learn_sent_words(&text, cx);
        let (text, mentions, mention_all) = self.take_mentions(&text, mention_all_allowed);
        self.unread.caught_up();
        let open = self
            .log
            .read(cx)
            .open_chat(self.pane)
            .map(|chat| chat.id.clone());
        match open.filter(|_| self.log.read(cx).undo_send()) {
            Some(chat) => self.log.update(cx, |log, cx| {
                log.hold(chat, text, reply, mentions, mention_all, cx)
            }),
            None => self.log.update(cx, |log, cx| {
                log.send(self.pane, text, reply, &mentions, mention_all, cx);
            }),
        }
        // What was just sent shows, as on the phone.
        self.messages.scroll_to_end();
        self.away_from_end = false;
        self.composer
            .update(cx, |composer, cx| composer.clear(window, cx));
    }

    /// Taps a business's quick-reply button labelled `label` on
    /// `offered`, the message it is under.
    pub(crate) fn answer(
        &mut self,
        label: String,
        answer: Answer,
        offered: Reply,
        cx: &mut Context<Self>,
    ) {
        self.log.update(cx, |log, cx| {
            log.send_answer(self.pane, label, answer, offered, cx);
        });
        self.messages.scroll_to_end();
        self.away_from_end = false;
    }

    /// Shows files and pictures pasted into the composer before sending
    /// them. Pictures, which have no file, are written to one first.
    pub(super) fn stage_pasted(pasted: &FilesPasted, window: &mut Window, cx: &mut Context<Self>) {
        let mut paths = pasted.paths.clone();
        let images = pasted.images.clone();
        cx.spawn_in(window, async move |this, cx| {
            let written = cx
                .background_spawn(async move { write_pasted(&images) })
                .await;
            paths.extend(written);
            let _ = this.update_in(cx, |this, window, cx| {
                this.stage(paths, None, window, cx);
            });
        })
        .detach();
    }

    /// Shows `paths` before sending them, adding them to the files
    /// already shown. `as_document` is how the user asked for them to
    /// go out — `Some(true)` from Document, `Some(false)` from Photos
    /// & videos or Audio, `None` for a drop or paste, which keeps how
    /// the preview already sends and otherwise lets each file's type
    /// decide (anything that is not a photo, video or sound goes as
    /// a document). Text in the composer becomes the first file's
    /// caption.
    pub(super) fn stage(
        &mut self,
        paths: Vec<PathBuf>,
        as_document: Option<bool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() || self.log.read(cx).open_chat(self.pane).is_none() {
            return;
        }
        if let Some(preview) = &self.sending {
            preview.update(cx, |preview, cx| {
                if let Some(as_document) = as_document {
                    preview.set_as_document(as_document, cx);
                }
                preview.add(paths, cx);
            });
            if self.sending_minimized {
                // More files staged from the composer (attach, drop
                // or paste) while minimized: show them joining the
                // rest instead of hiding the change behind the bar.
                self.restore_preview(window, cx);
            }
            return;
        }
        let caption = self.composer.read(cx).text().trim().to_owned();
        self.composer
            .update(cx, |composer, cx| composer.clear(window, cx));
        let quick_replies = self.log.read(cx).quick_replies().to_vec();
        let preview = cx.new(|cx| {
            SendPreview::new(
                paths,
                as_document.unwrap_or(false),
                caption,
                quick_replies,
                window,
                cx,
            )
        });
        self.photo_draft_open = None;
        self.auto_draft_saved = None;
        self.show_preview(preview, window, cx);
    }

    /// Shows `preview` over the conversation and hears what the user
    /// does with it: send, change what is staged (its draft follows
    /// automatically), close (the draft stays) or throw it away.
    pub(super) fn show_preview(
        &mut self,
        preview: gpui::Entity<SendPreview>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.subscribe_in(
            &preview,
            window,
            |this, _, sent: &PreviewSent, window, cx| {
                // Sent: the draft goes with them, and a keeping still
                // under way must not bring it back.
                this.auto_draft_gen += 1;
                if let Some(chat) = this.shown_chat.clone() {
                    this.auto_draft_pending
                        .retain(|(kept, _)| kept != chat.as_str());
                }
                this.auto_draft_saved = None;
                let reply = this.replying.take().map(|replying| replying.reply);
                let PreviewSent {
                    files,
                    send_as,
                    separately,
                } = sent.clone();
                let pane = this.pane;
                match this.photo_draft_open.take() {
                    // A kept draft sent at last: its files are copied
                    // out and the draft forgotten before they go, so
                    // the send never reads a deleted file. If the copy
                    // fails the draft stays kept, to open and retry.
                    Some(id) => {
                        let chat = this
                            .log
                            .read(cx)
                            .open_chat(pane)
                            .map(|chat| chat.id.as_str().to_owned());
                        let taking = this.log.read(cx).take_photo_draft(id.clone(), files, cx);
                        cx.spawn_in(window, async move |this, cx| match taking.await {
                            Ok(files) => {
                                let _ = this.update(cx, |this, cx| {
                                    // Taken to send: the list stops
                                    // previewing it as a draft. (Kept
                                    // again below if the chat was left,
                                    // under its new id.)
                                    if this.drafts.forget_media(&id) {
                                        this.emit_drafts(cx);
                                    }
                                    let still = this
                                        .log
                                        .read(cx)
                                        .open_chat(pane)
                                        .map(|open| open.id.as_str().to_owned());
                                    if still == chat {
                                        this.log.update(cx, |log, cx| {
                                            log.send_files(
                                                pane, files, reply, send_as, separately, cx,
                                            );
                                        });
                                    } else if let Some(chat) = chat {
                                        // The chat was left while copying:
                                        // keep the draft for it again rather
                                        // than send it to the chat now open.
                                        let kept = files
                                            .into_iter()
                                            .map(|(path, caption)| {
                                                (path, caption.unwrap_or_default())
                                            })
                                            .collect();
                                        let saving = this.log.read(cx).save_photo_draft(
                                            chat,
                                            kept,
                                            send_as == crate::send_preview::SendAs::Document,
                                            send_as == crate::send_preview::SendAs::ViewOnce,
                                            separately,
                                            None,
                                            cx,
                                        );
                                        cx.spawn(async move |this, cx| {
                                            let saved = saving.await;
                                            let _ = this.update(cx, |this, cx| {
                                                if let Ok(draft) = &saved
                                                    && this.drafts.keep_media(draft)
                                                {
                                                    this.emit_drafts(cx);
                                                }
                                                this.refresh_photo_drafts(cx);
                                            });
                                        })
                                        .detach();
                                    }
                                    this.refresh_photo_drafts(cx);
                                });
                            }
                            Err(error) => {
                                tracing::warn!(%error, "could not take a photo draft to send");
                                let _ = this.update(cx, |this, cx| {
                                    this.refresh_photo_drafts(cx);
                                });
                            }
                        })
                        .detach();
                    }
                    None => {
                        this.log.update(cx, |log, cx| {
                            log.send_files(pane, files, reply, send_as, separately, cx);
                        });
                    }
                }
                this.close_preview(window, cx);
            },
        )
        .detach();
        cx.subscribe_in(&preview, window, |this, _, _: &PreviewChanged, _, cx| {
            this.schedule_auto_draft(cx);
        })
        .detach();
        cx.subscribe_in(
            &preview,
            window,
            |this, _, left: &PreviewCaptionLeft, window, cx| {
                // A file was removed: its caption stays as composer
                // text (under anything already typed there), so
                // removing the picture never deletes the words.
                let existing = this.composer.read(cx).text().to_owned();
                let text = caption_left(&existing, &left.0);
                this.composer
                    .update(cx, |composer, cx| composer.set_text(&text, window, cx));
            },
        )
        .detach();
        cx.subscribe_in(&preview, window, |this, _, _: &PreviewMinimized, _, cx| {
            // Minimized to the Photo draft bar: the staged
            // files and captions stay in the preview entity,
            // their draft is kept now (not on the debounce),
            // and the composer takes the keyboard back at the
            // next draw, when it is on screen again.
            let chat = this.shown_chat.clone();
            this.flush_preview_draft(chat.as_ref().map(SharedString::as_str), cx);
            this.sending_minimized = true;
            this.refocus = true;
            cx.notify();
        })
        .detach();
        cx.subscribe_in(
            &preview,
            window,
            |this, _, _: &PreviewClosed, window, cx| {
                // Closed, what was staged stays as the chat's draft,
                // kept automatically; its bar offers it again.
                let chat = this.shown_chat.clone();
                this.flush_preview_draft(chat.as_ref().map(SharedString::as_str), cx);
                this.photo_draft_open = None;
                this.auto_draft_saved = None;
                this.close_preview(window, cx);
            },
        )
        .detach();
        cx.subscribe_in(
            &preview,
            window,
            |this, _, _: &PreviewDiscarded, window, cx| {
                // Thrown away: the draft goes too.
                this.forget_auto_draft(cx);
                this.close_preview(window, cx);
            },
        )
        .detach();
        window.focus(&preview.read(cx).focus_handle(cx), cx);
        self.sending = Some(preview);
        self.sending_minimized = false;
        // Staged just now: keep its draft without waiting for a change,
        // so switching account or closing the app loses nothing.
        self.schedule_auto_draft(cx);
        cx.notify();
    }

    /// Open on the Photo draft bar: the minimized preview shows
    /// again exactly as it was, caption field focused.
    pub(super) fn restore_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(preview) = &self.sending {
            self.sending_minimized = false;
            window.focus(&preview.read(cx).focus_handle(cx), cx);
            cx.notify();
        }
    }

    /// Goes back from the files about to be sent to the conversation.
    pub(super) fn close_preview(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.sending_minimized = false;
        if self.sending.take().is_some() {
            // The composer was not drawn while the preview showed,
            // so focusing it now would focus a field not on screen:
            // it takes the keyboard back at the next draw instead
            // (the `refocus` path in render), on send, close and
            // discard alike — all three come through here.
            self.refocus = true;
            cx.notify();
        }
    }

    /// Asks for files of any type — the picker filters nothing out —
    /// and shows them before sending, as documents when `as_document`.
    pub(super) fn attach(as_document: Option<bool>, window: &mut Window, cx: &mut Context<Self>) {
        let picking = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(cx.tr("Send").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let paths = match picking.await {
                Ok(Ok(Some(paths))) if !paths.is_empty() => paths,
                Ok(Ok(_)) | Err(_) => return,
                Ok(Err(error)) => {
                    tracing::warn!(%error, "could not ask for files");
                    return;
                }
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.stage(paths, as_document, window, cx);
            });
        })
        .detach();
    }

    fn reply_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        let theme = *cx.theme();
        let replying = self.replying.as_ref()?;
        Some(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    quote_block(
                        replying.author.clone(),
                        None,
                        replying.color.of(theme),
                        replying.reply.text.clone().into(),
                        ContentKind::Text,
                        None,
                        theme,
                    )
                    .flex_1()
                    .min_w_0(),
                )
                .child(
                    div()
                        .id("cancel-reply")
                        .size(px(28.0))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(theme.raised)))
                        // Acts on press, so nothing else can claim the click
                        // first.
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.replying = None;
                                cx.notify();
                            }),
                        )
                        .child(
                            svg()
                                .path(Icon::Close.path())
                                .size(px(16.0))
                                .text_color(rgb(theme.muted)),
                        ),
                ),
        )
    }

    /// Why this account cannot write here, when only admins may and it is
    /// not one: shown where the composer would be, as on the phone.
    fn who_may_write(&self, cx: &Context<Self>) -> Option<&'static str> {
        let group = self.log.read(cx).group(self.pane)?;
        (group.admins_only && !group.own_admin).then_some(if group.community_announcements {
            "Only community admins can send messages"
        } else {
            "Only admins can send messages"
        })
    }

    pub(super) fn composer(&self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = *cx.theme();
        if let Some(notice) = self.who_may_write(cx) {
            return div()
                .id("composer")
                .flex_none()
                .flex()
                .justify_center()
                .px_4()
                .py_4()
                .text_size(px(13.5))
                .text_color(rgb(theme.muted))
                .child(cx.tr(notice));
        }
        div()
            .id("composer")
            .relative()
            .flex_none()
            .flex()
            .flex_col()
            .gap_2()
            // Floats on the pane: its field and buttons are the glass.
            .px_4()
            .pt_1()
            .pb_3()
            .map(|composer| Self::with_edit_key(composer, cx))
            .map(|composer| Self::with_quick_keys(composer, cx))
            .map(|composer| Self::with_mention_keys(composer, cx))
            .map(|composer| Self::with_suggestion_keys(composer, cx))
            .children(self.mention_list(window, cx))
            .children(self.quick_list(cx))
            .children(self.tray_popover(cx))
            .children(self.edit_bar(cx).map(|bar| rise_in("editing-in", bar, 8.0)))
            .children(self.reply_bar(cx).map(|bar| {
                let id = self
                    .replying
                    .as_ref()
                    .map_or_default(|replying| replying.reply.id.clone());
                rise_in(SharedString::from(format!("reply-{id}")), bar, 8.0)
            }))
            .children(self.plan_bar(cx))
            .children(self.held_bar(cx))
            .children(self.scheduled_bar(cx))
            .children(self.photo_draft_bar(cx))
            .children(self.mic_problem(cx))
            .children(self.dictation_bar(cx))
            .when(self.recording(), |composer| {
                composer.child(rise_in("recording-in", self.recording_bar(cx), 8.0))
            })
            .when(self.pending_voice(), |composer| {
                composer.child(rise_in("voice-in", self.voice_preview_bar(cx), 8.0))
            })
            .when(self.noting(), |composer| {
                composer.child(rise_in("noting-in", self.note_bar(cx), 8.0))
            })
            .children(self.smart_chips(cx))
            .children(self.suggestion_strip(cx))
            .when(
                !self.recording() && !self.pending_voice() && !self.noting(),
                |composer| composer.child(self.writing_bar(window, cx)),
            )
    }

    /// Attach, emoji, dictation, the text field, and send or record.
    fn writing_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .items_end()
            .gap_3()
            .child(
                Button::new("attach")
                    .icon(Icon::Plus)
                    .variant(ButtonVariant::Ghost)
                    .size(ButtonSize::Large)
                    .round()
                    .tooltip(cx.tr("Attach"))
                    .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                        // Above the pointer, clear of the button's tooltip.
                        this.attach_at = Some(event.position() - point(px(0.0), px(20.0)));
                        cx.notify();
                    })),
            )
            .child(
                Button::new("emoji")
                    .icon(Icon::Emoji)
                    .variant(ButtonVariant::Ghost)
                    .size(ButtonSize::Large)
                    .round()
                    .selected(self.tray.is_open())
                    .tooltip(cx.tr(if self.sticker_picker.is_some() {
                        "Emoji and stickers"
                    } else {
                        "Emoji"
                    }))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.tray.toggle();
                        cx.notify();
                    })),
            )
            .child(self.dictate_button(cx))
            .child(
                text_pill("composer-scrollbar", &self.composer, window, cx)
                    .flex_1()
                    .min_w_0(),
            )
            // A video note is recorded from an empty field, as on the phone.
            .when(self.composer.read(cx).text().trim().is_empty(), |bar| {
                bar.child(fade_in("note-in", div().child(Self::note_button(cx))))
            })
            // Send and record swap places as the field fills and empties;
            // each fades in, so the swap reads as one control changing.
            .child(fade_in(
                if self.composer.read(cx).text().trim().is_empty() {
                    "record-in"
                } else {
                    "send-in"
                },
                div()
                    .child(self.send_or_record(cx))
                    // A right click on send offers to send later.
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                            if !this.composer.read(cx).text().trim().is_empty() {
                                this.later_at = Some(event.position - point(px(160.0), px(12.0)));
                                cx.notify();
                            }
                        }),
                    ),
            ))
    }
}
