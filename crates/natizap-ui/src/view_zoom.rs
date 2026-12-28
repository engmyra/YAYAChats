//! The whole view's zoom: Ctrl+plus and Ctrl+minus make the chats and
//! the chat list bigger or smaller, as in a browser. One percent for
//! the whole app, kept in `layout.conf` by the layout crate and read
//! here wherever a size is drawn.

use std::sync::atomic::{AtomicU32, Ordering};

use gpui::{Pixels, px};

/// The smallest and largest zoom, in percent.
pub const LEAST_ZOOM: u32 = 70;
/// The largest zoom, in percent.
pub const MOST_ZOOM: u32 = 150;
/// One press of Ctrl+plus or Ctrl+minus, in percent.
pub const ZOOM_STEP: u32 = 10;

static ZOOM: AtomicU32 = AtomicU32::new(100);

/// The zoom in force, in percent.
#[must_use]
pub fn view_zoom() -> u32 {
    ZOOM.load(Ordering::Relaxed)
}

/// Puts `percent` in force, held inside the bounds.
pub fn set_view_zoom(percent: u32) {
    ZOOM.store(percent.clamp(LEAST_ZOOM, MOST_ZOOM), Ordering::Relaxed);
}

/// `base` pixels at the zoom in force.
#[must_use]
pub fn zoomed(base: f32) -> Pixels {
    px(base * view_zoom() as f32 / 100.0)
}

/// `base` at the zoom in force, as a plain number for layout maths.
#[must_use]
pub fn zoomed_f32(base: f32) -> f32 {
    base * view_zoom() as f32 / 100.0
}
