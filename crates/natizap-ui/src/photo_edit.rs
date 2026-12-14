//! Editing a photo from a viewer: the editor over the window, and when
//! it is done a preview of the edited copy with what can be done with
//! it — send it (where the host can), save it where picked, or copy it.
//! The original is never touched.

use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{
    ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, Image,
    ImageFormat, ObjectFit, Window, div, img, px, rgb,
};

use crate::image_editor::{EditCancelled, EditDone, ImageEditor, STAGE_MARGIN, TOOLS_BAR, TOP_BAR};
use crate::theme::ActiveTheme as _;
use crate::{Button, ButtonVariant, Icon, PictureSize, Tr as _, pictures};

/// The user chose to send the edited photo at this path.
#[derive(Debug, Clone)]
pub struct EditSend(pub PathBuf);

/// The user left the editor, with nothing to send.
#[derive(Debug, Clone, Copy)]
pub struct EditClosed;

/// One photo being edited from a viewer.
#[derive(Debug)]
pub struct PhotoEdit {
    editor: Entity<ImageEditor>,
    /// The edited copy, once done: the preview shows instead.
    done: Option<PathBuf>,
    can_send: bool,
    /// Done sends at once (Edit and resend), with no preview bar.
    send_on_done: bool,
}

impl EventEmitter<EditSend> for PhotoEdit {}
impl EventEmitter<EditClosed> for PhotoEdit {}

impl Focusable for PhotoEdit {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.editor.focus_handle(cx)
    }
}

impl PhotoEdit {
    /// Opens the photo at `source` in the editor. `can_send` offers
    /// Send on the preview bar; `send_on_done` sends the moment the
    /// editor is done instead of showing the bar.
    pub fn new(
        source: PathBuf,
        can_send: bool,
        send_on_done: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let editor = cx.new(|cx| ImageEditor::new(source, cx));
        cx.subscribe(&editor, |this, _, done: &EditDone, cx| {
            if this.send_on_done && this.can_send {
                cx.emit(EditSend(done.0.clone()));
            } else {
                this.done = Some(done.0.clone());
                cx.notify();
            }
        })
        .detach();
        cx.subscribe(&editor, |_, _, _: &EditCancelled, cx| {
            cx.emit(EditClosed);
        })
        .detach();
        Self {
            editor,
            done: None,
            can_send,
            send_on_done,
        }
    }

    /// Asks where to save the edited copy, then copies it there.
    fn save_as(&self, cx: &mut Context<Self>) {
        let Some(done) = self.done.clone() else {
            return;
        };
        let Some(dir) = dirs::download_dir().or_else(dirs::home_dir) else {
            tracing::warn!("no folder to offer for saving an edited photo");
            return;
        };
        let name = done.file_name().map_or_else(
            || "yayachats-edited.png".to_owned(),
            |name| name.to_string_lossy().into_owned(),
        );
        let picking = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |_, _cx| {
            let dest = match picking.await {
                Ok(Ok(Some(dest))) => dest,
                Ok(Ok(None)) | Err(_) => return,
                Ok(Err(error)) => {
                    tracing::warn!(%error, "could not ask where to save an edited photo");
                    return;
                }
            };
            if dest != done
                && let Err(error) = std::fs::copy(&done, &dest)
            {
                tracing::warn!(%error, dest = %dest.display(), "could not save an edited photo");
            }
        })
        .detach();
    }

    /// Puts the edited copy on the clipboard.
    fn copy_image(&self, cx: &mut Context<Self>) {
        let Some(done) = self.done.clone() else {
            return;
        };
        let png = done
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("png"));
        let reading = cx.background_spawn(async move { std::fs::read(&done) });
        cx.spawn(async move |_, cx| match reading.await {
            Ok(bytes) => {
                let format = if png {
                    ImageFormat::Png
                } else {
                    ImageFormat::Jpeg
                };
                let image = Image::from_bytes(format, bytes);
                cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_image(&image)));
            }
            Err(error) => tracing::warn!(%error, "could not read an edited photo to copy"),
        })
        .detach();
    }

    /// The preview bar under the edited copy. It stands where the
    /// editor's tools stood and is at least as tall, so the picture
    /// keeps the size it was edited at; the buttons wrap inside it
    /// on a narrow window instead of widening it.
    fn preview_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        div()
            .flex_none()
            .min_h(px(TOOLS_BAR))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_center()
            .gap_2()
            .px_4()
            // Its own opaque row under the picture, so the edited copy
            // can never paint under the buttons.
            .bg(rgb(theme.pane))
            .child(
                Button::new("edit-back")
                    .icon(Icon::Back)
                    .label(cx.tr("Back to editing").to_owned())
                    .variant(ButtonVariant::Secondary)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.done = None;
                        cx.notify();
                    })),
            )
            .when(self.can_send, |bar| {
                bar.child(
                    Button::new("edit-send")
                        .icon(Icon::Send)
                        .label(cx.tr("Send").to_owned())
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(done) = &this.done {
                                cx.emit(EditSend(done.clone()));
                            }
                        })),
                )
            })
            .child(
                Button::new("edit-save-as")
                    .icon(Icon::Download)
                    .label(cx.tr("Save as…").to_owned())
                    .variant(ButtonVariant::Secondary)
                    .on_click(cx.listener(|this, _, _, cx| this.save_as(cx))),
            )
            .child(
                Button::new("edit-copy")
                    .icon(Icon::Copy)
                    .label(cx.tr("Copy image").to_owned())
                    .variant(ButtonVariant::Secondary)
                    .on_click(cx.listener(|this, _, _, cx| this.copy_image(cx))),
            )
            .child(
                Button::new("edit-close")
                    .icon(Icon::Close)
                    .variant(ButtonVariant::Ghost)
                    .round()
                    .tooltip(cx.tr("Close"))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(EditClosed))),
            )
            .text_color(rgb(theme.text))
    }
}

impl Render for PhotoEdit {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        match &self.done {
            None => div()
                .size_full()
                .overflow_hidden()
                .child(self.editor.clone()),
            // The editor's own frame again — top bar, stage with
            // its margin, tools-height bar under it — so Done
            // changes only the bars, never the picture's size: a
            // portrait photo stays as tall as it was while edited
            // instead of growing over the whole window.
            Some(done) => div()
                .size_full()
                .flex()
                .flex_col()
                .overflow_hidden()
                .bg(rgb(theme.pane))
                .child(
                    div()
                        .flex_none()
                        .h(px(TOP_BAR))
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_4()
                        .py_3()
                        .bg(rgb(theme.pane))
                        .child(
                            div()
                                .flex_1()
                                .font_weight(FontWeight::MEDIUM)
                                .child(cx.tr("Edit photo").to_owned()),
                        )
                        .text_color(rgb(theme.text)),
                )
                .child(
                    // The stage, bounded on every side exactly as
                    // the editor's: fitted inside it (never at the
                    // photo's own size) and clipped, so it cannot
                    // exceed the frame or slide under the bars,
                    // however big it is.
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .min_w_0()
                        .overflow_hidden()
                        .m(px(STAGE_MARGIN))
                        .child(
                            pictures(PictureSize::Full).absolute().inset_0().child(
                                img(done.clone())
                                    .size_full()
                                    .max_w_full()
                                    .max_h_full()
                                    .rounded(px(6.0))
                                    .object_fit(ObjectFit::Contain),
                            ),
                        ),
                )
                .child(self.preview_bar(cx)),
        }
    }
}
