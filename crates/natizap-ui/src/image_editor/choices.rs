//! Choosing tools and their settings, and the one-press changes:
//! filters, border, watermark, erasing, picking a color, turning.

use gpui::{Context, Window};

use super::edit::{Area, Filter, Op, ShapeKind, Spot, erased, float, whole};
use super::{Adjusting, ImageEditor, Ratio, Tool, Weight};

impl ImageEditor {
    pub(crate) fn choose_tool(&mut self, tool: Tool, window: &mut Window, cx: &mut Context<Self>) {
        self.settle(cx);
        self.tool = tool;
        if tool == Tool::Crop {
            self.crop = Area::largest(self.ratio.value(), self.aspect);
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(crate) fn choose_ratio(&mut self, ratio: Ratio, cx: &mut Context<Self>) {
        self.ratio = ratio;
        self.crop = Area::largest(ratio.value(), self.aspect);
        cx.notify();
    }

    pub(crate) fn choose_shape(&mut self, shape: ShapeKind, cx: &mut Context<Self>) {
        self.shape = shape;
        cx.notify();
    }

    pub(crate) fn toggle_filled(&mut self, cx: &mut Context<Self>) {
        self.filled = !self.filled;
        cx.notify();
    }

    pub(crate) fn choose_stamp(&mut self, stamp: &'static str, cx: &mut Context<Self>) {
        self.stamp = stamp;
        cx.notify();
    }

    pub(crate) fn toggle_pill(&mut self, cx: &mut Context<Self>) {
        self.pill = !self.pill;
        cx.notify();
    }

    /// A slider moved: the photo follows at once, the step is put on it
    /// when the user leaves the sliders or is done.
    pub(crate) fn adjust(&mut self, adjusting: Adjusting, cx: &mut Context<Self>) {
        self.adjusting = adjusting;
        self.refresh(cx);
        cx.notify();
    }

    pub(crate) fn apply_filter(&mut self, filter: Filter, cx: &mut Context<Self>) {
        self.settle(cx);
        self.push(Op::Filter(filter), cx);
    }

    pub(crate) fn apply_border(&mut self, cx: &mut Context<Self>) {
        self.settle(cx);
        self.push(
            Op::Border {
                color: self.color,
                width: self.weight.line() * 2.0,
            },
            cx,
        );
    }

    pub(crate) fn apply_watermark(&mut self, cx: &mut Context<Self>) {
        let text = self.watermark.read(cx).text().trim().to_owned();
        if text.is_empty() {
            return;
        }
        self.settle(cx);
        self.push(
            Op::Watermark {
                text,
                corner: self.watermark_corner,
                opacity: self.watermark_opacity,
            },
            cx,
        );
    }

    /// The number the next marker gets: one past those already placed.
    pub(crate) fn next_marker(&self) -> u32 {
        let placed = self
            .ops
            .iter()
            .filter(|op| matches!(op, Op::Marker { .. }))
            .count();
        u32::try_from(placed).unwrap_or(u32::MAX - 1) + 1
    }

    /// Takes the drawn marks an eraser dragged through `points` touches
    /// off the photo, as one undoable change.
    pub(crate) fn erase(&mut self, points: &[Spot], cx: &mut Context<Self>) {
        let radius = self.weight.line() * 1.5;
        let ops = erased(&self.ops, points, radius);
        self.commit(ops, cx);
    }

    /// Picks the color under `spot` from the photo as shown.
    pub(crate) fn pick_color(&mut self, spot: Spot, cx: &mut Context<Self>) {
        let Some(pixels) = &self.shown_pixels else {
            return;
        };
        let x = whole(spot.x * float(pixels.width())).min(pixels.width().saturating_sub(1));
        let y = whole(spot.y * float(pixels.height())).min(pixels.height().saturating_sub(1));
        let [red, green, blue, _] = pixels.get_pixel(x, y).0;
        self.color = (u32::from(red) << 16) | (u32::from(green) << 8) | u32::from(blue);
        cx.notify();
    }

    pub(crate) fn choose_weight(&mut self, weight: Weight, cx: &mut Context<Self>) {
        self.weight = weight;
        cx.notify();
    }

    pub(crate) fn turn(&mut self, cx: &mut Context<Self>) {
        self.settle(cx);
        self.push(Op::Rotate, cx);
        self.after_reshape(cx);
    }

    pub(crate) fn mirror(&mut self, cx: &mut Context<Self>) {
        self.settle(cx);
        self.push(Op::Flip, cx);
        self.after_reshape(cx);
    }

    pub(crate) fn mirror_v(&mut self, cx: &mut Context<Self>) {
        self.settle(cx);
        self.push(Op::FlipV, cx);
        self.after_reshape(cx);
    }

    /// Takes every step off, back to the photo as it opened (undo
    /// brings them back).
    pub(crate) fn reset(&mut self, cx: &mut Context<Self>) {
        self.writing = None;
        self.crop = Area::WHOLE;
        self.adjusting = Adjusting::default();
        self.commit(Vec::new(), cx);
        cx.notify();
    }

    /// Starts the crop over once the photo changed shape under it.
    fn after_reshape(&mut self, cx: &mut Context<Self>) {
        if self.tool == Tool::Crop {
            self.tool = Tool::Draw;
        }
        cx.notify();
    }

    pub(crate) fn undo(&mut self, cx: &mut Context<Self>) {
        if self.writing.take().is_some()
            || self.crop != Area::WHOLE
            || self.adjusting != Adjusting::default()
        {
            self.crop = Area::WHOLE;
            self.adjusting = Adjusting::default();
            if self.tool == Tool::Crop {
                self.tool = Tool::Draw;
            }
            self.refresh(cx);
        } else if let Some(ops) = self.past.pop() {
            self.future.push(std::mem::replace(&mut self.ops, ops));
            self.refresh(cx);
        }
        cx.notify();
    }

    pub(crate) fn redo(&mut self, cx: &mut Context<Self>) {
        if let Some(ops) = self.future.pop() {
            self.past.push(std::mem::replace(&mut self.ops, ops));
            self.refresh(cx);
        }
        cx.notify();
    }

    pub(crate) fn can_undo(&self) -> bool {
        !self.past.is_empty()
            || self.writing.is_some()
            || self.crop != Area::WHOLE
            || self.adjusting != Adjusting::default()
    }

    pub(crate) fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }
}
