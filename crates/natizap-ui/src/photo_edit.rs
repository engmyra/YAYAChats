//! Editing a photo from a viewer: the editor in a small panel
//! centered over the window (never full screen), and when it is done
//! a preview of the edited copy in the same panel with what can be
//! done with it — send it (where the host can), save it where
//! picked, or copy it. The original is never touched.

use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{
    ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, Image,
    ImageFormat, KeyDownEvent, ObjectFit, Window, div, img, px, rgb,
};

use crate::image_editor::{
    EditCancelled, EditDone, EditExpanded, ImageEditor, STAGE_MARGIN, TOOLS_BAR, TOP_BAR,
};
use crate::theme::ActiveTheme as _;
use crate::{Button, ButtonVariant, Icon, PictureSize, Tr as _, pictures};

/// The panel the editor and the Done preview share never grows past
/// this, however large the window: a small window centered over a
/// scrim, the chat or channel still showing around it, not a
/// full-screen takeover. The same size in both states, so Done and
/// Back to editing do not resize it.
const PANEL_MAX_W: f32 = 720.0;
const PANEL_MAX_H: f32 = 620.0;
/// The panel while the editor is expanded (fix604): it takes
/// nearly the whole window, still inside the scrim's margin and
/// shrinking with a small window.
const PANEL_EXPANDED_W: f32 = 1600.0;
const PANEL_EXPANDED_H: f32 = 1000.0;
/// The Done preview's picture never grows past this inside the
/// panel: a small copy centered with its buttons under it, not a
/// full-panel picture. Smaller than the editor's stage on purpose.
const PREVIEW_MAX_W: f32 = 600.0;
const PREVIEW_MAX_H: f32 = 400.0;

/// The user chose to send the edited photo at this path.
#[derive(Debug, Clone)]
pub struct EditSend(pub PathBuf);

/// The user chose to forward the edited photo at this path: the host
/// asks which chats to send it to.
#[derive(Debug, Clone)]
pub struct EditForward(pub PathBuf);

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
    /// The preview's own keyboard focus, so Escape closes it.
    focus: FocusHandle,
    /// Done sends at once (Edit and resend), with no preview bar.
    send_on_done: bool,
    /// The editor asked for the room (fix604): the panel grows.
    expanded: bool,
}

impl EventEmitter<EditSend> for PhotoEdit {}
impl EventEmitter<EditForward> for PhotoEdit {}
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
        cx.subscribe(&editor, |this, _, expanded: &EditExpanded, cx| {
            this.expanded = expanded.0;
            cx.notify();
        })
        .detach();
        Self {
            editor,
            done: None,
            can_send,
            send_on_done,
            expanded: false,
            focus: cx.focus_handle(),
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

    /// The preview bar under the edited copy, centered below the
    /// small preview; the buttons wrap inside it on a narrow window
    /// instead of widening it.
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
                Button::new("edit-forward")
                    .icon(Icon::Forward)
                    .label(cx.tr("Forward").to_owned())
                    .variant(ButtonVariant::Secondary)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(done) = &this.done {
                            cx.emit(EditForward(done.clone()));
                        }
                    })),
            )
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
                Button::new("edit-undo")
                    .icon(Icon::Undo)
                    .label(cx.tr("Undo").to_owned())
                    .variant(ButtonVariant::Secondary)
                    .tooltip(cx.tr("Undo (Ctrl+Z)"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.done = None;
                        this.editor.update(cx, |editor, cx| editor.undo(cx));
                        window.focus(&this.editor.focus_handle(cx), cx);
                        cx.notify();
                    })),
            )
            .child(
                Button::new("edit-redo")
                    .icon(Icon::Redo)
                    .label(cx.tr("Redo").to_owned())
                    .variant(ButtonVariant::Secondary)
                    .tooltip(cx.tr("Redo (Ctrl+Y)"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.done = None;
                        this.editor.update(cx, |editor, cx| editor.redo(cx));
                        window.focus(&this.editor.focus_handle(cx), cx);
                        cx.notify();
                    })),
            )
            .child(
                Button::new("edit-close")
                    .icon(Icon::Close)
                    .label(cx.tr("Close").to_owned())
                    .variant(ButtonVariant::Secondary)
                    .tooltip(cx.tr("Close"))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(EditClosed))),
            )
            .text_color(rgb(theme.text))
    }
}

impl Render for PhotoEdit {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let inner = match &self.done {
            None => div()
                .size_full()
                .overflow_hidden()
                .child(self.editor.clone()),
            // A small preview, not full screen: top bar, the edited
            // copy capped at PREVIEW_MAX_W x PREVIEW_MAX_H and
            // centered, and its buttons in a bar under it.
            Some(done) => {
                // The preview takes the keyboard so Escape closes it.
                if !self.focus.contains_focused(window, cx) {
                    window.focus(&self.focus, cx);
                }
                div()
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        let key = &event.keystroke;
                        if key.key == "escape" {
                            cx.stop_propagation();
                            cx.emit(EditClosed);
                        } else if key.modifiers.secondary(cx)
                            && matches!(key.key.as_str(), "z" | "y")
                        {
                            cx.stop_propagation();
                            this.done = None;
                            let redo = key.key == "y" || key.modifiers.shift;
                            this.editor.update(cx, |editor, cx| {
                                if redo {
                                    editor.redo(cx);
                                } else {
                                    editor.undo(cx);
                                }
                            });
                            window.focus(&this.editor.focus_handle(cx), cx);
                            cx.notify();
                        }
                    }))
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
                            .child(
                                Button::new("edit-close-top")
                                    .icon(Icon::Close)
                                    .variant(ButtonVariant::Ghost)
                                    .round()
                                    .tooltip(cx.tr("Close"))
                                    .on_click(cx.listener(|_, _, _, cx| cx.emit(EditClosed))),
                            )
                            .text_color(rgb(theme.text)),
                    )
                    .child(
                        // The preview, bounded on every side: fitted
                        // inside the small cap (never at the photo's
                        // own size) and clipped, centered in the room
                        // left, so it cannot fill the window or slide
                        // under the bars, however big it is.
                        div()
                            .flex_1()
                            .min_h_0()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .p(px(STAGE_MARGIN))
                            .child(
                                div()
                                    .relative()
                                    // The box takes the photo's own
                                    // aspect inside the cap, so the
                                    // whole frame shows, never cut
                                    // to a fixed shape.
                                    .w(px(preview_size(done, self.expanded).0))
                                    .h(px(preview_size(done, self.expanded).1))
                                    .max_w_full()
                                    .max_h_full()
                                    .overflow_hidden()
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
                            ),
                    )
                    .child(self.preview_bar(cx))
            }
        };
        // A small panel centered over a scrim, in a chat and in a
        // channel alike: capped at PANEL_MAX_W x PANEL_MAX_H however
        // large the window, shrinking with a small one, so the
        // editor and its Done preview never take the whole window.
        // The scrim takes the presses around it (the hosts already
        // occlude the window); leaving stays with the close X and
        // Escape, which ask before throwing edits away.
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .bg(theme.scrim)
            .occlude()
            .child(
                div()
                    // The panel takes its cap as its size, never past
                    // the window (fix606): w_full/h_full with a raised
                    // max cap alone left it at the small size, so the
                    // editor's Expand did nothing visible.
                    .w(px(if self.expanded {
                        PANEL_EXPANDED_W
                    } else {
                        PANEL_MAX_W
                    }))
                    .h(px(if self.expanded {
                        PANEL_EXPANDED_H
                    } else {
                        PANEL_MAX_H
                    }))
                    .max_w_full()
                    .max_h_full()
                    .min_w_0()
                    .min_h_0()
                    .rounded(px(16.0))
                    .border_1()
                    .border_color(rgb(theme.line))
                    .overflow_hidden()
                    .bg(rgb(theme.pane))
                    .child(inner),
            )
    }
}

/// The Done preview's box: the photo's own aspect fitted inside
/// the cap, the full cap when its size cannot be read.
fn preview_size(done: &std::path::Path, expanded: bool) -> (f32, f32) {
    // Expanded (fix604), the Done preview keeps the room the
    // editor had instead of shrinking back to the small cap.
    let (cap_w, cap_h) = if expanded {
        (PANEL_EXPANDED_W, PANEL_EXPANDED_H)
    } else {
        (PREVIEW_MAX_W, PREVIEW_MAX_H)
    };
    let Ok((width, height)) = image::image_dimensions(done) else {
        return (cap_w, cap_h);
    };
    if width == 0 || height == 0 {
        return (cap_w, cap_h);
    }
    #[expect(clippy::cast_precision_loss, reason = "photo sides fit in f32")]
    let scale = (cap_w / width as f32).min(cap_h / height as f32);
    #[expect(clippy::cast_precision_loss, reason = "photo sides fit in f32")]
    (width as f32 * scale, height as f32 * scale)
}

#[cfg(test)]
mod tests {
    use super::{
        PANEL_EXPANDED_H, PANEL_EXPANDED_W, PANEL_MAX_H, PANEL_MAX_W, PREVIEW_MAX_H, PREVIEW_MAX_W,
    };
    use crate::image_editor::{STAGE_MARGIN, STAGE_MAX_H, STAGE_MAX_W, TOOLS_BAR, TOP_BAR};

    #[test]
    fn the_panel_and_its_pictures_stay_small() {
        // The panel is a small centered window, not the whole one,
        // and both pictures fit inside it with their bars.
        assert!(PANEL_MAX_W <= 720.0 && PANEL_MAX_H <= 620.0);
        assert!(STAGE_MAX_W + 2.0 * STAGE_MARGIN <= PANEL_MAX_W);
        assert!(TOP_BAR + STAGE_MAX_H + 2.0 * STAGE_MARGIN + TOOLS_BAR <= PANEL_MAX_H);
        assert!(PREVIEW_MAX_W < PANEL_MAX_W && PREVIEW_MAX_H < STAGE_MAX_H + STAGE_MARGIN);
        // Expanded (fix604) is the one way past the small panel.
        assert!(PANEL_EXPANDED_W > PANEL_MAX_W && PANEL_EXPANDED_H > PANEL_MAX_H);
    }
}
