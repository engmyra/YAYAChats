//! Editing a photo from the carousel or a message's menu: the shared
//! editor in its small centered panel, then the edited copy sent as
//! a new photo in this chat (through the attach preview, caption
//! and all), saved, or copied. The original is never touched.

use std::path::PathBuf;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{AnyElement, Context, Focusable as _, Window, anchored, deferred, div, point, px};
use natizap_ui::{EditClosed, EditForward, EditSend, PhotoEdit};

use super::ConversationView;
use crate::items::MediaView;

impl ConversationView {
    /// Opens `media`'s photo in the editor, downloading it first if it
    /// is not here yet. `resend` sends the edited copy the moment the
    /// editor is done; otherwise a preview bar offers send, save and
    /// copy.
    pub(super) fn edit_photo(
        &mut self,
        media: &MediaView,
        resend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let file = media
            .file
            .clone()
            .filter(|file| file.exists())
            .or_else(|| self.log.read(cx).saved_file(&media.fetch));
        match file {
            Some(file) => self.open_editor(file, resend, window, cx),
            None => {
                self.download_media(media, cx);
                let media = media.clone();
                cx.spawn_in(window, async move |this, cx| {
                    for _ in 0..240 {
                        cx.background_executor()
                            .timer(Duration::from_millis(500))
                            .await;
                        let opened = this.update_in(cx, |this, window, cx| {
                            if this.editing_photo.is_some() {
                                return true;
                            }
                            let file = media
                                .file
                                .clone()
                                .filter(|file| file.exists())
                                .or_else(|| this.log.read(cx).saved_file(&media.fetch));
                            match file {
                                Some(file) => {
                                    this.open_editor(file, resend, window, cx);
                                    true
                                }
                                None => false,
                            }
                        });
                        if !matches!(opened, Ok(false)) {
                            return;
                        }
                    }
                })
                .detach();
            }
        }
    }

    fn open_editor(
        &mut self,
        file: PathBuf,
        resend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(carousel) = self.carousel.as_mut() {
            carousel.menu = None;
        }
        let editor = cx.new(|cx| PhotoEdit::new(file, true, resend, cx));
        cx.subscribe_in(&editor, window, |this, _, send: &EditSend, window, cx| {
            this.editing_photo = None;
            this.close_carousel(cx);
            // The attach preview: caption editable, then send, as a new
            // photo in this chat.
            this.stage(vec![send.0.clone()], Some(false), window, cx);
        })
        .detach();
        cx.subscribe_in(&editor, window, |this, _, forward: &EditForward, _, cx| {
            this.editing_photo = None;
            this.close_carousel(cx);
            // The picker asks which chats; the edited copy goes up
            // as a new photo to each, as it is only on this computer.
            let file = forward.0.clone();
            this.log.update(cx, |log, cx| {
                log.request_file_send(file, None, true, cx);
            });
        })
        .detach();
        cx.subscribe_in(&editor, window, |this, _, _: &EditClosed, _, cx| {
            this.editing_photo = None;
            cx.notify();
        })
        .detach();
        window.focus(&editor.focus_handle(cx), cx);
        self.editing_photo = Some(editor);
        cx.notify();
    }

    /// The editor's small centered panel over the window, when a
    /// photo is being edited.
    pub(super) fn photo_editor_view(
        &self,
        window: &Window,
        _cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let editor = self.editing_photo.clone()?;
        let viewport = window.viewport_size();
        Some(
            deferred(
                anchored().position(point(px(0.0), px(0.0))).child(
                    div()
                        .w(viewport.width)
                        .h(viewport.height)
                        .overflow_hidden()
                        .occlude()
                        .child(editor),
                ),
            )
            .with_priority(4)
            .into_any_element(),
        )
    }
}
