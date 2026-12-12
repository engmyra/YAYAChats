//! Editing a photo from a viewer: the editor over the window, and when
//! it is done a preview of the edited copy, fitted to the window, with
//! what can be done with it — send it (where the host can), forward or
//! share it to a chat the host picks (where the photo came from a
//! channel, which cannot be posted to from here), save it where
//! picked, or copy it. The original is never touched.

use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{
    ClipboardItem, Context, CursorStyle, Entity, EventEmitter, FocusHandle, Focusable, Image,
    ImageFormat, MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit, Pixels, Point,
    ScrollEvent, Window, div, img, point, px, rgb,
};

use crate::image_editor::{EditCancelled, EditDone, ImageEditor};
use crate::theme::ActiveTheme as _;
use crate::{Button, ButtonVariant, Icon, PictureSize, Tr as _, Vec2, Zoom, pictures};

/// The user chose to send the edited photo at this path.
#[derive(Debug, Clone)]
pub struct EditSend(pub PathBuf);

/// The user chose to forward, share or send the edited photo at this
/// path to a chat: the host asks which, as a message forwards, and
/// sends the edited copy there as a new photo.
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
    /// The edited copy's size in pixels, read once when it lands, so
    /// the preview fits it to the window by its own shape.
    done_size: Option<(u32, u32)>,
    /// How far the preview is zoomed, and where a drag last was.
    zoom: Zoom,
    dragging: Option<Point<Pixels>>,
    can_send: bool,
    /// Forward to…, Share and Send to a picked chat show on the
    /// preview bar, for a host with nowhere of its own to send to.
    can_forward: bool,
    /// Done sends at once (Edit and resend), with no preview bar.
    send_on_done: bool,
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
    /// editor is done instead of showing the bar. `can_forward`
    /// offers Forward to…, Share and Send, each asking the host for
    /// a chat to send the edited copy to.
    pub fn new(
        source: PathBuf,
        can_send: bool,
        send_on_done: bool,
        can_forward: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let editor = cx.new(|cx| ImageEditor::new(source, cx));
        cx.subscribe(&editor, |this, _, done: &EditDone, cx| {
            if this.send_on_done && this.can_send {
                cx.emit(EditSend(done.0.clone()));
            } else {
                this.done_size = image::image_dimensions(&done.0).ok();
                this.done = Some(done.0.clone());
                this.zoom = Zoom::default();
                this.dragging = None;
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
            done_size: None,
            zoom: Zoom::default(),
            dragging: None,
            can_send,
            can_forward,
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

    /// The preview bar under the edited copy, with the zoom controls
    /// for the preview above it.
    fn preview_bar(&self, geometry: Preview, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        div()
            .flex()
            .flex_wrap()
            .flex_none()
            .items_center()
            .justify_center()
            .gap_2()
            .px_4()
            .py_3()
            .child(
                Button::new("edit-back")
                    .icon(Icon::Back)
                    .label(cx.tr("Back to editing").to_owned())
                    .variant(ButtonVariant::Secondary)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.done = None;
                        this.done_size = None;
                        this.zoom = Zoom::default();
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
            // A channel cannot be posted to from here, so each of
            // these asks the host for a chat or contact to send the
            // edited copy to, through the forward picker.
            .when(self.can_forward, |bar| {
                bar.child(forward_button(
                    "edit-forward",
                    Icon::Forward,
                    cx.tr("Forward to…").to_owned(),
                    ButtonVariant::Secondary,
                    cx,
                ))
                .child(forward_button(
                    "edit-share",
                    Icon::Forward,
                    cx.tr("Share").to_owned(),
                    ButtonVariant::Secondary,
                    cx,
                ))
                .child(forward_button(
                    "edit-send-to",
                    Icon::Send,
                    cx.tr("Send").to_owned(),
                    ButtonVariant::Primary,
                    cx,
                ))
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
                Button::new("edit-zoom-out")
                    .icon(Icon::Minus)
                    .variant(ButtonVariant::Ghost)
                    .round()
                    .tooltip(cx.tr("Zoom out"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.zoom =
                            this.zoom
                                .wheel(-1.0, Vec2::default(), geometry.fit, geometry.room);
                        cx.notify();
                    })),
            )
            .child(
                Button::new("edit-zoom-fit")
                    .label(format!("{}%", (self.zoom.scale * 100.0).round() as i32))
                    .variant(ButtonVariant::Ghost)
                    .tooltip(cx.tr("Fit to window"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.zoom = Zoom::default();
                        cx.notify();
                    })),
            )
            .child(
                Button::new("edit-zoom-in")
                    .icon(Icon::Plus)
                    .variant(ButtonVariant::Ghost)
                    .round()
                    .tooltip(cx.tr("Zoom in"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.zoom =
                            this.zoom
                                .wheel(1.0, Vec2::default(), geometry.fit, geometry.room);
                        cx.notify();
                    })),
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

/// One of the preview bar's ways to a picked chat: Forward to…,
/// Share or Send, all asking the host for the chat.
fn forward_button(
    id: &'static str,
    icon: Icon,
    label: String,
    variant: ButtonVariant,
    cx: &mut Context<PhotoEdit>,
) -> Button {
    Button::new(id)
        .icon(icon)
        .label(label)
        .variant(variant)
        .on_click(cx.listener(|this, _, _, cx| {
            if let Some(done) = &this.done {
                cx.emit(EditForward(done.clone()));
            }
        }))
}

/// Where the edited copy shows in its preview: the room it may fill,
/// the size at which it fits in that room, and the room's centre on
/// the window, for zooming around the pointer. The room leaves a
/// margin on every side and the preview bar its own row under it, so
/// the photo never fills the window or slides under the buttons,
/// however big the window or the photo.
#[derive(Debug, Clone, Copy)]
struct Preview {
    fit: Vec2,
    room: Vec2,
    centre: Point<Pixels>,
}

/// The preview bar's row and the margins around the room.
const BAR_HEIGHT: f32 = 64.0;
const MARGIN: f32 = 32.0;
/// The most room the preview takes, on a big window.
const MOST_WIDE: f32 = 880.0;
const MOST_TALL: f32 = 620.0;
/// One notch of the wheel, in pixels of scroll.
const NOTCH_PIXELS: f32 = 40.0;

impl Preview {
    fn of(size: Option<(u32, u32)>, viewport: gpui::Size<Pixels>) -> Self {
        let room = Vec2::new(
            (f32::from(viewport.width) - 2.0 * MARGIN).clamp(0.0, MOST_WIDE),
            (f32::from(viewport.height) - BAR_HEIGHT - 2.0 * MARGIN).clamp(0.0, MOST_TALL),
        );
        let ratio = size
            .filter(|(width, height)| *width > 0 && *height > 0)
            .map_or(4.0 / 3.0, |(width, height)| width as f32 / height as f32);
        let fit = if room.x / ratio <= room.y {
            Vec2::new(room.x, room.x / ratio)
        } else {
            Vec2::new(room.y * ratio, room.y)
        };
        Self {
            fit,
            room,
            centre: point(
                viewport.width / 2.0,
                px((f32::from(viewport.height) - BAR_HEIGHT) / 2.0),
            ),
        }
    }

    fn off_centre(&self, position: Point<Pixels>) -> Vec2 {
        Vec2::new(
            f32::from(position.x - self.centre.x),
            f32::from(position.y - self.centre.y),
        )
    }
}

impl Render for PhotoEdit {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        match &self.done {
            None => div().size_full().child(self.editor.clone()),
            Some(done) => {
                let geometry = Preview::of(self.done_size, window.viewport_size());
                let (origin, size) = self.zoom.placed(geometry.fit, geometry.room);
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .bg(rgb(theme.pane))
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                // Exactly the room the geometry
                                // measured, the photo placed inside
                                // it at its fitted size: the bar
                                // below is its own row, never under
                                // the photo. The wheel zooms around
                                // the pointer, a drag moves the photo
                                // once zoomed, a double click zooms
                                // in or back to fit, as in a viewer.
                                div()
                                    .id("edit-preview")
                                    .relative()
                                    .flex_none()
                                    .w(px(geometry.room.x))
                                    .h(px(geometry.room.y))
                                    .overflow_hidden()
                                    .when(self.zoom.zoomed(), |room| {
                                        room.cursor(CursorStyle::OpenHand)
                                    })
                                    .on_scroll(cx.listener(
                                        move |this, event: &ScrollEvent, _, cx| {
                                            let notches = f32::from(
                                                event.delta.pixel_delta(px(NOTCH_PIXELS)).y,
                                            ) / NOTCH_PIXELS;
                                            let pointer = geometry.off_centre(event.position);
                                            this.zoom = this.zoom.wheel(
                                                notches,
                                                pointer,
                                                geometry.fit,
                                                geometry.room,
                                            );
                                            cx.stop_propagation();
                                            cx.notify();
                                        },
                                    ))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            if event.click_count == 2 {
                                                let pointer = geometry.off_centre(event.position);
                                                this.zoom = this.zoom.toggle(
                                                    pointer,
                                                    geometry.fit,
                                                    geometry.room,
                                                );
                                                this.dragging = None;
                                            } else if this.zoom.zoomed() {
                                                this.dragging = Some(event.position);
                                            }
                                            cx.notify();
                                        }),
                                    )
                                    .on_mouse_move(cx.listener(
                                        move |this, event: &MouseMoveEvent, _, cx| {
                                            let Some(from) = this.dragging else {
                                                return;
                                            };
                                            if event.pressed_button != Some(MouseButton::Left) {
                                                this.dragging = None;
                                                return;
                                            }
                                            let delta = Vec2::new(
                                                f32::from(event.position.x - from.x),
                                                f32::from(event.position.y - from.y),
                                            );
                                            this.dragging = Some(event.position);
                                            this.zoom =
                                                this.zoom.drag(delta, geometry.fit, geometry.room);
                                            cx.notify();
                                        },
                                    ))
                                    .on_mouse_up(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, _| {
                                            this.dragging = None;
                                        }),
                                    )
                                    .child(
                                        pictures(PictureSize::Full).absolute().size_full().child(
                                            img(done.clone())
                                                .absolute()
                                                .left(px(origin.x))
                                                .top(px(origin.y))
                                                .w(px(size.x))
                                                .h(px(size.y))
                                                .rounded(px(8.0))
                                                .object_fit(ObjectFit::Contain),
                                        ),
                                    ),
                            ),
                    )
                    .child(self.preview_bar(geometry, cx))
            }
        }
    }
}
