//! How the photo editor is drawn: the photo with what is being drawn,
//! cropped or hidden over it, the tools below and undo and done above.

use std::sync::Arc;

use crate::theme::ActiveTheme as _;
use crate::{AlertDialog, Button, ButtonVariant, Icon, Tr as _};
use gpui::Focusable as _;
use gpui::prelude::*;
use gpui::{
    Bounds, Context, Corners, Div, FontWeight, Hsla, KeyDownEvent, MouseButton, PathBuilder,
    Pixels, Window, canvas, div, fill, point, px, rgb, rgba, size,
};

use super::edit::{Area, ShapeKind, Spot};
use super::{Drag, ImageEditor, Placed, Tool};
use super::{RedoEdit, UndoEdit};

mod panels;

/// What is outside the crop is dimmed this much.
const OUTSIDE_CROP: u32 = 0x00_00_00_99;
/// A corner handle's side.
const HANDLE: f32 = 12.0;

impl Render for ImageEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        for image in self.retired.drain(..) {
            if let Err(error) = window.drop_image(image) {
                tracing::debug!(%error, "could not free an edited photo");
            }
        }
        // The editor takes the keyboard as it opens and keeps it,
        // so Escape, Ctrl+Z and Ctrl+Y always reach it; a text
        // field inside it (words, watermark) keeps it while used.
        let field_focused = self
            .writing
            .as_ref()
            .is_some_and(|writing| writing.input.focus_handle(cx).is_focused(window))
            || self.watermark.focus_handle(cx).is_focused(window);
        if !field_focused && !self.focus.contains_focused(window, cx) {
            window.focus(&self.focus, cx);
        }
        div()
            .track_focus(&self.focus)
            .key_context("ImageEditor")
            .on_action(cx.listener(|this, _: &UndoEdit, _, cx| this.undo(cx)))
            .on_action(cx.listener(|this, _: &RedoEdit, _, cx| this.redo(cx)))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if key.key == "escape" {
                    cx.stop_propagation();
                    this.escape(window, cx);
                } else if key.modifiers.secondary(cx)
                    && this.writing.is_none()
                    && !this.watermark.focus_handle(cx).is_focused(window)
                {
                    // Ctrl+Z undoes, Ctrl+Y (or Ctrl+Shift+Z) redoes,
                    // handled here as well as by the bound actions so
                    // they work wherever the keyboard rests in the
                    // editor.
                    match key.key.as_str() {
                        "z" if key.modifiers.shift => {
                            cx.stop_propagation();
                            this.redo(cx);
                        }
                        "z" => {
                            cx.stop_propagation();
                            this.undo(cx);
                        }
                        "y" => {
                            cx.stop_propagation();
                            this.redo(cx);
                        }
                        _ => {}
                    }
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(rgb(theme.pane))
            .child(self.top_bar(cx))
            .child(self.stage(cx))
            .child(self.tools(cx))
            .children(self.discard_dialog(cx))
    }
}

impl ImageEditor {
    /// The question Escape or the close button asks when changes
    /// were made: Save keeps them (as Done), Discard exits losing
    /// them, and backing out of it, by Escape, pressing outside
    /// or Keep editing, keeps editing.
    fn discard_dialog(&self, cx: &mut Context<Self>) -> Option<AlertDialog> {
        if !self.asking_discard {
            return None;
        }
        let editor = cx.weak_entity();
        let keep = {
            let editor = editor.clone();
            move |window: &mut Window, cx: &mut gpui::App| {
                let _ = editor.update(cx, |editor, cx| {
                    editor.asking_discard = false;
                    window.focus(&editor.focus, cx);
                    cx.notify();
                });
            }
        };
        // Over the viewer layer the editor sits in: at the plain
        // dialog priority the question was drawn under it, so the
        // close button and Escape looked as if they did nothing.
        Some(
            AlertDialog::new(cx.tr("Save changes?"), keep.clone())
                .over()
                .description(cx.tr("Save the changes, or exit and lose them."))
                .action(cx.tr("Keep editing"), ButtonVariant::Ghost, keep)
                .action(cx.tr("Discard"), ButtonVariant::Danger, {
                    let editor = editor.clone();
                    move |_, cx| {
                        let _ = editor.update(cx, |_, cx| Self::cancel(cx));
                    }
                })
                .action(cx.tr("Save"), ButtonVariant::Primary, move |_, cx| {
                    let _ = editor.update(cx, |editor, cx| {
                        editor.asking_discard = false;
                        editor.done(cx);
                    });
                }),
        )
    }

    /// Cancel, undo and redo, and done.
    fn top_bar(&self, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        let faded = |enabled: bool| if enabled { 1.0 } else { 0.35 };
        div()
            .flex_none()
            .h(px(super::TOP_BAR))
            .flex()
            .items_center()
            .gap_2()
            .px_4()
            .py_3()
            .bg(rgb(theme.pane))
            .child(
                Button::new("cancel-edit")
                    .icon(Icon::Close)
                    .variant(ButtonVariant::Ghost)
                    .round()
                    .tooltip(cx.tr("Close"))
                    .on_click(cx.listener(|this, _, _, cx| this.ask_cancel(cx))),
            )
            .child(
                div()
                    .flex_1()
                    .font_weight(FontWeight::MEDIUM)
                    .child(cx.tr("Edit photo").to_owned()),
            )
            .when(self.failed, |bar| {
                bar.child(
                    div()
                        .text_size(px(12.5))
                        .text_color(rgb(theme.alert))
                        .child(cx.tr("Could not edit this photo").to_owned()),
                )
            })
            .child(
                div().opacity(faded(self.can_undo())).child(
                    Button::new("undo-edit")
                        .icon(Icon::Undo)
                        .label(cx.tr("Undo").to_owned())
                        .variant(ButtonVariant::Ghost)
                        .tooltip(cx.tr("Undo (Ctrl+Z)"))
                        .on_click(cx.listener(|this, _, _, cx| this.undo(cx))),
                ),
            )
            .child(
                div().opacity(faded(self.can_redo())).child(
                    Button::new("redo-edit")
                        .icon(Icon::Redo)
                        .label(cx.tr("Redo").to_owned())
                        .variant(ButtonVariant::Ghost)
                        .tooltip(cx.tr("Redo (Ctrl+Y)"))
                        .on_click(cx.listener(|this, _, _, cx| this.redo(cx))),
                ),
            )
            .child(
                div().opacity(faded(self.can_undo())).child(
                    Button::new("reset-edit")
                        .icon(Icon::Clear)
                        .variant(ButtonVariant::Ghost)
                        .round()
                        .tooltip(cx.tr("Reset"))
                        .on_click(cx.listener(|this, _, _, cx| this.reset(cx))),
                ),
            )
            .child(
                Button::new("expand-edit")
                    .icon(if self.expanded {
                        Icon::FullScreenExit
                    } else {
                        Icon::FullScreen
                    })
                    .variant(ButtonVariant::Ghost)
                    .round()
                    .selected(self.expanded)
                    .tooltip(if self.expanded {
                        cx.tr("Shrink")
                    } else {
                        cx.tr("Expand")
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_expanded(cx))),
            )
            .child(
                Button::new("finish-edit")
                    .label(if self.saving.is_some() {
                        cx.tr("Saving…").to_owned()
                    } else {
                        cx.tr("Done").to_owned()
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.done(cx))),
            )
    }

    /// The photo, as large as fits, and what is being done to it.
    fn stage(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.shown.clone();
        let placed = self.placed.clone();
        let aspect = self.aspect;
        let overlay = self.overlay();
        div()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .flex()
            .items_center()
            .justify_center()
            .p(px(super::STAGE_MARGIN))
            .child(
                div()
            .id("edit-stage")
            .relative()
            // The stage takes its cap as its size, never past the
            // room the host gives it (fix606): w_full/h_full with a
            // raised max cap alone left the stage at its small size
            // inside a flex row, so Expand looked as if it did
            // nothing.
            .w(px(if self.expanded {
                super::STAGE_EXPANDED_W
            } else {
                super::STAGE_MAX_W
            }))
            .h(px(if self.expanded {
                super::STAGE_EXPANDED_H
            } else {
                super::STAGE_MAX_H
            }))
            .max_w_full()
            .max_h_full()
            // The photo is fitted to this room and clipped to it, so
            // it can never paint over the bars above or below. The
            // room itself is capped, so a large window does not
            // make the photo huge.
            .overflow_hidden()
            .cursor_crosshair()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    this.press(event.position, window, cx);
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, cx| {
                if event.dragging() {
                    this.drag_to(event.position, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.release(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.release(cx)),
            )
            .child(
                canvas(
                    move |bounds, _, _| {
                        let fitted = fit(bounds, aspect);
                        placed.set(Placed {
                            photo: fitted,
                            stage: bounds,
                        });
                        fitted
                    },
                    move |_, fitted, window, _| {
                        if let Some(shown) = shown
                            && let Err(error) = window.paint_image(
                                fitted,
                                fitted,
                                Corners::all(px(6.0)),
                                Arc::clone(&shown),
                                0,
                                false,
                            )
                        {
                            tracing::debug!(%error, "could not draw the photo being edited");
                        }
                        overlay.paint(fitted, window);
                    },
                )
                .size_full(),
            )
            .children(self.writing_field()),
            )
    }

    /// What the overlay draws this frame, copied out of the editor.
    fn overlay(&self) -> Overlay {
        let line = match &self.drag {
            Some(Drag::Line(points)) => Some((points.clone(), self.color, self.weight.line())),
            Some(Drag::Mosaic(points)) => {
                Some((points.clone(), 0x00ff_ffff, self.weight.line() * 6.0))
            }
            Some(Drag::Erase(points)) => {
                Some((points.clone(), 0x00ff_ffff, self.weight.line() * 3.0))
            }
            Some(Drag::Shape { from, to })
                if matches!(self.shape, ShapeKind::Arrow | ShapeKind::Line)
                    && self.tool == Tool::Shape =>
            {
                Some((vec![*from, *to], self.color, self.weight.line()))
            }
            _ => None,
        };
        let hiding = match &self.drag {
            Some(Drag::Hide { from, to }) => Some(Area::spanning(*from, *to, None, self.aspect)),
            _ => None,
        };
        let shape = match &self.drag {
            Some(Drag::Shape { from, to }) => Some((
                Area::spanning(*from, *to, None, self.aspect),
                self.color,
                self.tool == Tool::Highlight || self.filled,
                self.tool == Tool::Shape && self.shape == ShapeKind::Circle,
            )),
            _ => None,
        };
        Overlay {
            line,
            hiding,
            shape,
            crop: (self.tool == Tool::Crop).then_some(self.crop),
        }
    }

    /// The field words are typed into, where they will be written.
    fn writing_field(&self) -> Option<Div> {
        let writing = self.writing.as_ref()?;
        let Placed { photo, stage } = self.placed.get();
        let text_size = photo.size.width.min(photo.size.height) * self.weight.text();
        let line = text_size * 1.25;
        // The field sits inside the stage, so it is placed from the
        // stage's corner.
        let left = photo.origin.x - stage.origin.x + photo.size.width * writing.at.x;
        let top = photo.origin.y - stage.origin.y + photo.size.height * writing.at.y - line / 2.0;
        Some(
            div()
                .absolute()
                .left(left)
                .top(top)
                .w((photo.right() - stage.origin.x - left).max(px(40.0)))
                .h(line)
                .line_height(line)
                .text_size(text_size)
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(self.color))
                // A press in the field moves its cursor, not the words.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(writing.input.clone()),
        )
    }

    /// The tools in groups (cut and turn; mark; hide and lift; adjust
    /// the photo), and the choices of the tool in use under them.
    fn tools(&self, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        let tool = |id: &'static str, icon: Icon, which: Tool, tip: &'static str| {
            Button::new(id)
                .icon(icon)
                .variant(ButtonVariant::Ghost)
                .round()
                .selected(self.tool == which)
                .tooltip(cx.tr(tip))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.choose_tool(which, window, cx);
                }))
        };
        let action = |id: &'static str, icon: Icon, tip: &'static str| {
            Button::new(id)
                .icon(icon)
                .variant(ButtonVariant::Ghost)
                .round()
                .tooltip(cx.tr(tip))
        };
        let gap = || div().w(px(10.0));
        let tools = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_center()
            .gap_1()
            .child(tool("crop-tool", Icon::Crop, Tool::Crop, "Crop"))
            .child(
                action("rotate-photo", Icon::Rotate, "Rotate")
                    .on_click(cx.listener(|this, _, _, cx| this.turn(cx))),
            )
            .child(
                action("flip-photo", Icon::Flip, "Mirror")
                    .on_click(cx.listener(|this, _, _, cx| this.mirror(cx))),
            )
            .child(
                action("flip-v-photo", Icon::FlipV, "Flip vertical")
                    .on_click(cx.listener(|this, _, _, cx| this.mirror_v(cx))),
            )
            .child(gap())
            .child(tool("draw-tool", Icon::Brush, Tool::Draw, "Draw"))
            // Fast access: one press for a rectangular box, no need to
            // open Arrow and shapes and pick Rectangle there.
            .child(
                Button::new("box-tool")
                    .icon(Icon::Rectangle)
                    .variant(ButtonVariant::Ghost)
                    .round()
                    .selected(self.tool == Tool::Shape && self.shape == ShapeKind::Rectangle)
                    .tooltip(cx.tr("Rectangular box"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.choose_tool(Tool::Shape, window, cx);
                        this.choose_shape(ShapeKind::Rectangle, cx);
                    })),
            )
            .child(tool(
                "highlight-tool",
                Icon::Highlight,
                Tool::Highlight,
                "Highlight",
            ))
            .child(tool(
                "shape-tool",
                Icon::Arrow,
                Tool::Shape,
                "Arrow and shapes",
            ))
            .child(tool("text-tool", Icon::Text, Tool::Text, "Write"))
            .child(tool("stamp-tool", Icon::Emoji, Tool::Stamp, "Emoji stamps"))
            .child(tool(
                "marker-tool",
                Icon::Location,
                Tool::Marker,
                "Numbered markers",
            ))
            .child(gap())
            .child(tool(
                "mosaic-tool",
                Icon::Mosaic,
                Tool::Mosaic,
                "Mosaic brush",
            ))
            .child(tool("hide-tool", Icon::Blur, Tool::Hide, "Hide part"))
            .child(tool("eraser-tool", Icon::Eraser, Tool::Eraser, "Eraser"))
            .child(tool(
                "eyedropper-tool",
                Icon::Eyedropper,
                Tool::Eyedropper,
                "Pick a color",
            ))
            .child(gap())
            .child(tool("adjust-tool", Icon::Sliders, Tool::Adjust, "Adjust"))
            .child(tool("filter-tool", Icon::Filter, Tool::Filter, "Filters"))
            .child(tool("border-tool", Icon::Frame, Tool::Border, "Border"))
            .child(tool(
                "watermark-tool",
                Icon::Watermark,
                Tool::Watermark,
                "Watermark",
            ))
            .child(tool(
                "export-tool",
                Icon::Download,
                Tool::Export,
                "Size and quality",
            ));
        let choices = match self.tool {
            Tool::Crop => self.ratios(cx),
            Tool::Draw | Tool::Highlight | Tool::Marker => self.inks(cx),
            Tool::Shape => self.shape_choices(cx),
            Tool::Text => self.text_choices(cx),
            Tool::Stamp => self.stamp_choices(cx),
            Tool::Mosaic | Tool::Eraser => self.weights(cx),
            Tool::Hide => self.hint(cx, "Drag over what should not be seen"),
            Tool::Eyedropper => self.inks(cx),
            Tool::Adjust => self.adjust_choices(cx),
            Tool::Filter => self.filter_choices(cx),
            Tool::Border => self.border_choices(cx),
            Tool::Watermark => self.watermark_choices(cx),
            Tool::Export => self.export_choices(cx),
        };
        div()
            .flex_none()
            .min_h(px(super::TOOLS_BAR))
            .flex()
            .flex_col()
            .items_center()
            .gap_2()
            .px_4()
            .pb_4()
            .bg(rgb(theme.pane))
            .child(
                div()
                    .min_h(px(34.0))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .child(choices),
            )
            .child(tools)
    }
}

/// The largest rectangle `aspect` wide for each unit high that fits
/// `bounds`, centered in it.
fn fit(bounds: Bounds<Pixels>, aspect: f32) -> Bounds<Pixels> {
    let aspect = aspect.max(0.01);
    let width = bounds.size.width.min(bounds.size.height * aspect);
    let height = width / aspect;
    Bounds::new(
        point(
            bounds.origin.x + (bounds.size.width - width) / 2.0,
            bounds.origin.y + (bounds.size.height - height) / 2.0,
        ),
        size(width, height),
    )
}

/// What is drawn over the photo.
struct Overlay {
    line: Option<(Vec<Spot>, u32, f32)>,
    hiding: Option<Area>,
    /// The shape or highlight being dragged: its area, color, whether
    /// filled, whether round.
    shape: Option<(Area, u32, bool, bool)>,
    crop: Option<Area>,
}

impl Overlay {
    fn paint(self, photo: Bounds<Pixels>, window: &mut Window) {
        let at = |spot: Spot| {
            point(
                photo.origin.x + photo.size.width * spot.x,
                photo.origin.y + photo.size.height * spot.y,
            )
        };
        let rect = |area: Area| {
            Bounds::new(
                at(Spot::new(area.x, area.y)),
                size(photo.size.width * area.w, photo.size.height * area.h),
            )
        };
        let shorter = photo.size.width.min(photo.size.height);
        if let Some((points, color, width)) = self.line {
            let mut path = PathBuilder::stroke(shorter * width);
            if let gpui::PathStyle::Stroke(options) = &mut path.style {
                options.line_cap = gpui::LineCap::Round;
                options.line_join = gpui::LineJoin::Round;
            }
            if let Some((first, rest)) = points.split_first() {
                path.move_to(at(*first));
                if rest.is_empty() {
                    path.line_to(at(*first) + point(px(0.01), px(0.0)));
                }
                for spot in rest {
                    path.line_to(at(*spot));
                }
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, rgb(color));
            }
        }
        if let Some((area, color, filled, round)) = self.shape {
            let bounds = rect(area);
            let mut quad = if filled {
                fill(bounds, rgba((color << 8) | 0x66))
            } else {
                fill(bounds, rgba(0))
                    .border_widths(px(2.0))
                    .border_color(rgb(color))
            };
            if round {
                quad = quad.corner_radii(bounds.size.width.min(bounds.size.height) / 2.0);
            }
            window.paint_quad(quad);
        }
        if let Some(area) = self.hiding {
            window.paint_quad(
                fill(rect(area), rgba(0xff_ff_ff_33))
                    .border_widths(px(1.5))
                    .border_color(Hsla::white()),
            );
        }
        if let Some(crop) = self.crop {
            let inside = rect(crop);
            let dim = rgba(OUTSIDE_CROP);
            let (left, top) = (photo.origin.x, photo.origin.y);
            let (right, bottom) = (photo.right(), photo.bottom());
            for shade in [
                Bounds::from_corners(point(left, top), point(right, inside.top())),
                Bounds::from_corners(point(left, inside.bottom()), point(right, bottom)),
                Bounds::from_corners(
                    point(left, inside.top()),
                    point(inside.left(), inside.bottom()),
                ),
                Bounds::from_corners(
                    point(inside.right(), inside.top()),
                    point(right, inside.bottom()),
                ),
            ] {
                window.paint_quad(fill(shade, dim));
            }
            window.paint_quad(
                fill(inside, rgba(0))
                    .border_widths(px(1.5))
                    .border_color(Hsla::white()),
            );
            for corner in [
                inside.origin,
                inside.top_right(),
                inside.bottom_left(),
                inside.bottom_right(),
            ] {
                let half = px(HANDLE / 2.0);
                window.paint_quad(
                    fill(
                        Bounds::new(corner - point(half, half), size(px(HANDLE), px(HANDLE))),
                        Hsla::white(),
                    )
                    .corner_radii(px(3.0)),
                );
            }
        }
    }
}
