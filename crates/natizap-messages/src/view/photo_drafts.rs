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
    /// composer. A chat left behind while reading keeps its own. What
    /// is read also settles the chat list's keeping of this chat's
    /// media drafts, so one deleted or sent elsewhere stops lifting
    /// it here.
    pub(super) fn refresh_photo_drafts(&mut self, cx: &mut Context<Self>) {
        let chat = self.shown_chat.clone();
        let drafts = self.log.read(cx).photo_drafts_here(self.pane, cx);
        cx.spawn(async move |this, cx| {
            let drafts = drafts.await;
            let _ = this.update(cx, |this, cx| {
                if this.shown_chat == chat {
                    let mut changed = false;
                    if let Some(chat) = &chat {
                        let kept: Vec<&str> =
                            drafts.iter().map(|draft| draft.id.as_str()).collect();
                        let stale: Vec<String> = this
                            .drafts
                            .media
                            .iter()
                            .filter(|(id, (kept_chat, _, _))| {
                                kept_chat == chat && !kept.contains(&id.as_str())
                            })
                            .map(|(id, _)| id.clone())
                            .collect();
                        for id in stale {
                            changed |= this.drafts.forget_media(&id);
                        }
                    }
                    for draft in &drafts {
                        changed |= this.drafts.keep_media(draft);
                    }
                    if changed {
                        this.emit_drafts(cx);
                    }
                    this.photo_drafts = drafts;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The open chat's drafts, over the composer: staged files kept
    /// automatically when the chat or preview was left, each to reopen
    /// in the preview or delete for good.
    pub(super) fn photo_draft_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        let theme = *cx.theme();
        if self.sending_minimized
            && let Some(label) = self
                .sending
                .as_ref()
                .and_then(|preview| preview.read(cx).draft_label())
        {
            // The minimized preview itself, in the kept drafts' own
            // bar and words: it stands in for them (its auto-saved
            // draft is the same staging, and another draft cannot
            // open while files are staged), Open restores the
            // preview as it was, the trash throws the staged files
            // and their draft away. The label carries the count
            // when more than one file waits.
            return Some(
                div().flex().flex_col().gap_1().child(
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
                                .child(label),
                        )
                        .child(
                            Button::new("open-minimized-preview")
                                .label(cx.tr("Open").to_owned())
                                .variant(ButtonVariant::Secondary)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.restore_preview(window, cx);
                                })),
                        )
                        .child(
                            Button::new("discard-minimized-preview")
                                .icon(Icon::Trash)
                                .variant(ButtonVariant::Ghost)
                                .round()
                                .tooltip(cx.tr("Delete draft"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.forget_auto_draft(cx);
                                    this.close_preview(window, cx);
                                })),
                        ),
                ),
            );
        }
        if self.photo_drafts.is_empty() {
            return None;
        }
        Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .children(self.photo_drafts.iter().map(|draft| {
                    let open = draft.clone();
                    let delete = draft.id.clone();
                    let label = draft.preview();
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
                                .child(label),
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
                                move |this, _, window, cx| {
                                    this.delete_photo_draft(&delete, window, cx);
                                },
                            )),
                        )
                })),
        )
    }

    /// Shows a kept draft in the preview again, captions and all, to
    /// send or edit; changes keep themselves, closing leaves it kept,
    /// and Discard throws it away.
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
        self.auto_draft_saved = Some(PreviewDrafted {
            files: files
                .iter()
                .map(|(path, caption, _)| (path.clone(), caption.clone()))
                .collect(),
            as_document: draft.as_document,
            view_once: draft.view_once,
            separately: draft.separately,
        });
        let quick_replies = self.log.read(cx).quick_replies().to_vec();
        let preview = cx.new(|cx| {
            SendPreview::draft(
                files,
                draft.as_document,
                draft.view_once,
                draft.separately,
                quick_replies,
                window,
                cx,
            )
        });
        self.photo_draft_open = Some(draft.id.clone());
        self.show_preview(preview, window, cx);
    }

    /// Deletes a kept draft for good. The draft open in the preview
    /// goes the same way Discard throws it away: the preview closes
    /// with it, and a keeping still under way deletes its copy
    /// instead of bringing the draft back.
    fn delete_photo_draft(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.photo_draft_open.as_deref() == Some(id) {
            self.forget_auto_draft(cx);
            self.photo_drafts.retain(|draft| draft.id != id);
            self.close_preview(window, cx);
            cx.notify();
            return;
        }
        // The list lets the chat fall back at once, not when the
        // deleting lands.
        if self.drafts.forget_media(id) {
            self.emit_drafts(cx);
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

    /// The staged files changed: their draft follows on its own, a
    /// beat after the last change, so typing a caption does not copy
    /// files on every letter. There is no save button any more.
    pub(super) fn schedule_auto_draft(&mut self, cx: &mut Context<Self>) {
        self.auto_draft_schedule += 1;
        let generation = self.auto_draft_schedule;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(800))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.auto_draft_schedule == generation {
                    let chat = this.shown_chat.clone();
                    this.flush_preview_draft(chat.as_ref().map(SharedString::as_str), cx);
                }
            });
        })
        .detach();
    }

    /// Keeps what the preview stages now as `chat`'s draft, replacing
    /// the draft it came from or the one kept for this staging. Called
    /// as staging changes, and again on closing the preview, leaving
    /// the chat or backing out, so nothing staged is lost by moving.
    pub(super) fn flush_preview_draft(&mut self, chat: Option<&str>, cx: &mut Context<Self>) {
        let (Some(chat), Some(preview)) = (chat, self.sending.clone()) else {
            return;
        };
        let Some(drafted) = preview.update(cx, |preview, cx| preview.snapshot(cx)) else {
            return;
        };
        if self
            .auto_draft_saved
            .as_ref()
            .is_some_and(|saved| same_staging(saved, &drafted))
        {
            return;
        }
        self.auto_draft_saved = Some(drafted.clone());
        if self.saving_photo_draft {
            // One waiting snapshot per chat: the newest of each.
            self.auto_draft_pending.retain(|(kept, _)| kept != chat);
            self.auto_draft_pending.push((chat.to_owned(), drafted));
            return;
        }
        self.keep_auto_draft(chat.to_owned(), drafted, cx);
    }

    /// One keeping of the staged draft, off the UI thread. A newer
    /// snapshot waiting goes next; a save overtaken by sending or
    /// discarding deletes what it kept.
    fn keep_auto_draft(&mut self, chat: String, drafted: PreviewDrafted, cx: &mut Context<Self>) {
        self.saving_photo_draft = true;
        let generation = self.auto_draft_gen;
        let replace = self.photo_draft_open.clone();
        let saving = self.log.read(cx).save_photo_draft(
            chat.clone(),
            drafted.files.clone(),
            drafted.as_document,
            drafted.view_once,
            drafted.separately,
            replace,
            cx,
        );
        cx.spawn(async move |this, cx| {
            let saved = saving.await;
            let _ = this.update(cx, |this, cx| {
                this.saving_photo_draft = false;
                match saved {
                    Ok(draft) if this.auto_draft_gen == generation => {
                        this.draft_limit_warning = false;
                        // Kept: the list lifts the chat by the draft's
                        // stamp and previews it once the chat is left
                        // (in it, the preview itself is the draft).
                        // This lands even when the keeping was flushed
                        // by leaving the chat, so the chat moves up
                        // then, not only while staging.
                        if this.drafts.keep_media(&draft) {
                            this.emit_drafts(cx);
                        }
                        // The preview now points at the draft's copies,
                        // so the next keeping updates them in place.
                        if this.shown_chat.as_deref() == Some(chat.as_str())
                            && let Some(preview) = this.sending.clone()
                        {
                            let root = drafts_dir(&this.log.read(cx).store_path());
                            let paths = draft
                                .staged(&root)
                                .into_iter()
                                .map(|(path, _, _)| path)
                                .collect();
                            preview.update(cx, |preview, _| preview.adopt(paths));
                            this.photo_draft_open = Some(draft.id.clone());
                        }
                        this.refresh_photo_drafts(cx);
                    }
                    Ok(draft) => {
                        // Sent or thrown away while copying: the draft
                        // must not come back, in the list either.
                        if this.drafts.forget_media(&draft.id) {
                            this.emit_drafts(cx);
                        }
                        let deleting = this.log.read(cx).delete_photo_draft(draft.id.clone(), cx);
                        cx.spawn(async move |this, cx| {
                            deleting.await;
                            let _ = this.update(cx, |this, cx| {
                                this.refresh_photo_drafts(cx);
                            });
                        })
                        .detach();
                    }
                    Err(error) => {
                        tracing::warn!(%error, "could not keep the staged draft");
                        this.auto_draft_saved = None;
                        // The chat already holds three drafts:
                        // say this one will not be saved, over
                        // the composer, instead of losing it
                        // silently. The files stay staged, so
                        // sending now still works.
                        if error == crate::photo_drafts::DRAFT_LIMIT_WARNING {
                            this.draft_limit_warning = true;
                        }
                    }
                }
                if !this.auto_draft_pending.is_empty() {
                    let (chat, drafted) = this.auto_draft_pending.remove(0);
                    this.keep_auto_draft(chat, drafted, cx);
                }
            });
        })
        .detach();
    }

    /// The staged files were sent or thrown away: no draft of them
    /// stays, and a keeping still under way deletes its copy.
    pub(super) fn forget_auto_draft(&mut self, cx: &mut Context<Self>) {
        self.auto_draft_gen += 1;
        if let Some(chat) = self.shown_chat.clone() {
            self.auto_draft_pending
                .retain(|(kept, _)| kept != chat.as_str());
        }
        self.auto_draft_saved = None;
        if let Some(id) = self.photo_draft_open.take() {
            if self.drafts.forget_media(&id) {
                self.emit_drafts(cx);
            }
            let deleting = self.log.read(cx).delete_photo_draft(id, cx);
            cx.spawn(async move |this, cx| {
                deleting.await;
                let _ = this.update(cx, |this, cx| this.refresh_photo_drafts(cx));
            })
            .detach();
        }
    }
}

/// Whether two snapshots stage the same files with the same captions
/// and sending choices, wherever the files now live: a kept draft's
/// copies carry their place in front of the staged name.
fn same_staging(a: &PreviewDrafted, b: &PreviewDrafted) -> bool {
    fn key(drafted: &PreviewDrafted) -> Vec<(String, String)> {
        drafted
            .files
            .iter()
            .map(|(path, caption)| {
                let name = path.file_name().map_or_else(
                    || "file".to_owned(),
                    |name| name.to_string_lossy().into_owned(),
                );
                let name = name
                    .split_once('-')
                    .filter(|(place, _)| place.bytes().all(|byte| byte.is_ascii_digit()))
                    .map_or(name.as_str(), |(_, rest)| rest)
                    .to_owned();
                (name, caption.clone())
            })
            .collect()
    }
    a.as_document == b.as_document
        && a.view_once == b.view_once
        && a.separately == b.separately
        && key(a) == key(b)
}
