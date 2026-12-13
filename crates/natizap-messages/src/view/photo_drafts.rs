//! Photo drafts in the conversation: the bar over the composer that
//! offers a chat's kept drafts again, and what saving, reopening,
//! sending and deleting one do. The files and their index are the
//! log's (`crate::log`); this is only their face here.

use gpui::prelude::*;
use gpui::{Context, Div, SharedString, Window, div, px, rgb, svg};
use natizap_ui::Tr as _;
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{Button, ButtonVariant, Icon};

use super::ConversationView;
use crate::photo_drafts::{PhotoDraft, drafts_dir};
use crate::send_preview::{PreviewDrafted, SendPreview};

impl ConversationView {
    /// Reads the open chat's photo drafts again, for the bar over the
    /// composer. A chat left behind while reading keeps its own.
    pub(super) fn refresh_photo_drafts(&mut self, cx: &mut Context<Self>) {
        let chat = self.shown_chat.clone();
        let drafts = self.log.read(cx).photo_drafts_here(self.pane, cx);
        cx.spawn(async move |this, cx| {
            let drafts = drafts.await;
            let _ = this.update(cx, |this, cx| {
                if this.shown_chat == chat {
                    this.photo_drafts = drafts;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The open chat's photo drafts, over the composer: each to reopen
    /// in the preview, or delete for good.
    pub(super) fn photo_draft_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        if self.photo_drafts.is_empty() {
            return None;
        }
        let theme = *cx.theme();
        Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .children(self.photo_drafts.iter().map(|draft| {
                    let open = draft.clone();
                    let delete = draft.id.clone();
                    let first = draft.files.first();
                    let label = first
                        .map(|file| file.caption.trim())
                        .filter(|caption| !caption.is_empty())
                        .map_or_else(
                            || first.map_or_else(String::new, |file| file.name.clone()),
                            str::to_owned,
                        );
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_size(px(13.0))
                        .child(
                            svg()
                                .path(Icon::Camera.path())
                                .size(px(14.0))
                                .flex_none()
                                .text_color(rgb(theme.accent)),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_color(rgb(theme.accent))
                                .child(cx.tr("Photo draft")),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(rgb(theme.muted))
                                .child(if draft.files.len() > 1 {
                                    format!("{label} · {}", draft.files.len())
                                } else {
                                    label
                                }),
                        )
                        .child(
                            Button::new(SharedString::from(format!(
                                "open-photo-draft-{}",
                                draft.id
                            )))
                            .label(cx.tr("Open").to_owned())
                            .variant(ButtonVariant::Secondary)
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.open_photo_draft(&open, window, cx);
                                },
                            )),
                        )
                        .child(
                            Button::new(SharedString::from(format!(
                                "delete-photo-draft-{}",
                                draft.id
                            )))
                            .icon(Icon::Trash)
                            .variant(ButtonVariant::Ghost)
                            .round()
                            .tooltip(cx.tr("Delete draft"))
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.delete_photo_draft(&delete, cx);
                                },
                            )),
                        )
                })),
        )
    }

    /// Shows a kept draft in the preview again, captions and all, to
    /// send, edit, keep again or close and leave kept.
    fn open_photo_draft(
        &mut self,
        draft: &PhotoDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sending.is_some() {
            return;
        }
        let root = drafts_dir(&self.log.read(cx).store_path());
        let files = draft.staged(&root);
        if files.is_empty() {
            return;
        }
        let preview =
            cx.new(|cx| SendPreview::draft(files, draft.as_document, draft.view_once, window, cx));
        self.photo_draft_open = Some(draft.id.clone());
        self.show_preview(preview, window, cx);
    }

    /// Deletes a kept draft for good, unless it is open in the preview.
    fn delete_photo_draft(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.photo_draft_open.as_deref() == Some(id) {
            return;
        }
        self.photo_drafts.retain(|draft| draft.id != id);
        let deleting = self.log.read(cx).delete_photo_draft(id.to_owned(), cx);
        cx.spawn(async move |this, cx| {
            deleting.await;
            let _ = this.update(cx, |this, cx| this.refresh_photo_drafts(cx));
        })
        .detach();
        cx.notify();
    }

    /// Keeps what the preview staged as a draft for the open chat. The
    /// preview stays until the files are safely copied; a draft that
    /// was reopened and kept again replaces the one it came from.
    pub(super) fn save_photo_draft(
        &mut self,
        drafted: &PreviewDrafted,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.saving_photo_draft {
            return;
        }
        let Some(chat) = self
            .log
            .read(cx)
            .open_chat(self.pane)
            .map(|chat| chat.id.as_str().to_owned())
        else {
            return;
        };
        self.saving_photo_draft = true;
        let shown = self.shown_chat.clone();
        let replace = self.photo_draft_open.clone();
        let saving = self.log.read(cx).save_photo_draft(
            chat,
            drafted.files.clone(),
            drafted.as_document,
            drafted.view_once,
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let saved = saving.await;
            let replaced = match (&saved, &replace) {
                (Ok(draft), Some(old)) if *old != draft.id => {
                    let deleting = this
                        .update(cx, |this, cx| {
                            this.log.read(cx).delete_photo_draft(old.clone(), cx)
                        })
                        .ok();
                    if let Some(deleting) = deleting {
                        deleting.await;
                    }
                    true
                }
                _ => false,
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.saving_photo_draft = false;
                match saved {
                    Ok(_) => {
                        if this.shown_chat == shown {
                            if replaced || replace.is_some() {
                                this.photo_draft_open = None;
                            }
                            this.close_preview(window, cx);
                        }
                        this.refresh_photo_drafts(cx);
                    }
                    // The preview stays open: nothing was kept, and the
                    // files are still there to send or try again.
                    Err(error) => {
                        tracing::warn!(%error, "could not save a photo draft");
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
}
