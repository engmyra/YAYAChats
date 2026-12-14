//! Where the call under way shows in the main window, as the user last
//! arranged it: a bar only, docked over the chat, filling the chat's area,
//! or floating as a small picture. Chats stay beside it in all of them.

use std::time::Duration;

use gpui::{Context, Pixels, Size, px, size};

use super::CallDesk;
use crate::choices::Choices;

/// The docked call's height when the user has not chosen one.
const DOCKED_HEIGHT: f32 = 320.0;
/// The floating picture's width when the user has not chosen one.
const FLOATING_WIDTH: f32 = 352.0;
/// How tall the floating picture is for its width: 16:9, as video is.
const FLOATING_ASPECT: f32 = 9.0 / 16.0;

/// The floating picture's size, `width` wide.
fn floating(width: f32) -> Size<Pixels> {
    size(px(width), px(width * FLOATING_ASPECT))
}

/// How the call shows in the main window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallLayout {
    /// Only the bar across the top of the window.
    Bar,
    /// Over the chat, which goes on below it.
    Docked,
    /// Over the whole of the chat's area.
    Filled,
    /// A small picture floating over the window.
    Floating,
}

/// The user's arrangement of the call, kept from one call to the next.
#[derive(Debug, Clone, Copy)]
pub(super) struct Arrangement {
    pub(super) layout: CallLayout,
    pub(super) docked_height: Pixels,
    floating_size: Size<Pixels>,
    /// The call fills the whole screen. Unlike the rest, it lasts only
    /// for the call it was chosen in.
    pub(super) full_screen: bool,
}

impl Default for Arrangement {
    fn default() -> Self {
        Self {
            layout: CallLayout::Bar,
            docked_height: px(DOCKED_HEIGHT),
            floating_size: floating(FLOATING_WIDTH),
            full_screen: false,
        }
    }
}

impl Arrangement {
    /// Sizes the docked and floating call as the user last left them, as
    /// kept in `choices`.
    pub(super) fn sized_as(&mut self, choices: &Choices) {
        if let Some(height) = choices.docked_height {
            self.docked_height = px(height);
        }
        if let Some(width) = choices.floating_width {
            self.floating_size = floating(width);
        }
    }
}

impl CallDesk {
    /// How the call shows in the main window.
    #[must_use]
    pub fn layout(&self) -> CallLayout {
        self.arrangement.layout
    }

    /// Shows the call as `layout` says.
    pub fn set_layout(&mut self, layout: CallLayout, cx: &mut Context<Self>) {
        self.arrangement.layout = layout;
        cx.notify();
    }

    /// Whether the call fills the whole screen, in place of the window's
    /// content.
    #[must_use]
    pub fn full_screen(&self) -> bool {
        self.arrangement.full_screen && self.call.is_some()
    }

    /// Fills the whole screen with the call, or (`false`) gives the window
    /// its content back.
    pub fn set_full_screen(&mut self, full: bool, cx: &mut Context<Self>) {
        self.arrangement.full_screen = full;
        cx.notify();
    }

    /// Where the user put the ringing card, as fractions of the room it
    /// has across and down: the middle until they move it.
    #[must_use]
    pub fn ring_card_place(&self) -> (f32, f32) {
        self.choices.ring_card.unwrap_or((0.5, 0.5))
    }

    /// Keeps the ringing card where the user put it, for the next calls
    /// and the next runs.
    pub fn set_ring_card_place(&mut self, place: (f32, f32), cx: &mut Context<Self>) {
        self.choices.ring_card = Some((place.0.clamp(0.0, 1.0), place.1.clamp(0.0, 1.0)));
        self.choices.write(self.settings.clone(), cx);
    }

    /// The docked call's height.
    #[must_use]
    pub fn docked_height(&self) -> Pixels {
        self.arrangement.docked_height
    }

    /// Docks the call `height` tall.
    pub fn set_docked_height(&mut self, height: Pixels, cx: &mut Context<Self>) {
        self.arrangement.docked_height = height;
        cx.notify();
    }

    /// The floating picture's size.
    #[must_use]
    pub fn floating_size(&self) -> Size<Pixels> {
        self.arrangement.floating_size
    }

    /// Floats the call's picture `width` wide, as tall as 16:9 makes it.
    pub fn set_floating_width(&mut self, width: Pixels, cx: &mut Context<Self>) {
        self.arrangement.floating_size = floating(f32::from(width));
        cx.notify();
    }

    /// How tall the floating picture is for a `width`.
    pub(crate) fn floating_height(width: Pixels) -> Pixels {
        width * FLOATING_ASPECT
    }

    /// Where the user left the call's small floating window, as screen
    /// coordinates, if they have moved it.
    #[must_use]
    pub fn mini_place(&self) -> Option<(f32, f32)> {
        self.choices.mini_place
    }

    /// Keeps the small floating window at `place`, for the next calls
    /// and the next runs, once it rests there: a drag sets dozens.
    pub fn set_mini_place(&mut self, place: (f32, f32), cx: &mut Context<Self>) {
        if self.choices.mini_place == Some(place) {
            return;
        }
        self.choices.mini_place = Some(place);
        self.keeping = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            let _ = this.update(cx, |desk, cx| desk.choices.write(desk.settings.clone(), cx));
        }));
    }

    /// Where the user left the floating ringing box, as screen
    /// coordinates, if they have moved it.
    #[must_use]
    pub fn ring_place(&self) -> Option<(f32, f32)> {
        self.choices.ring_place
    }

    /// Keeps the floating ringing box at `place`, for the next calls
    /// and the next runs, once it rests there: a drag sets dozens.
    pub fn set_ring_place(&mut self, place: (f32, f32), cx: &mut Context<Self>) {
        if self.choices.ring_place == Some(place) {
            return;
        }
        self.choices.ring_place = Some(place);
        self.keeping = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            let _ = this.update(cx, |desk, cx| desk.choices.write(desk.settings.clone(), cx));
        }));
    }

    /// Keeps the docked call's height and the floating picture's width,
    /// once the user has let go of them, for the next runs.
    pub fn keep_sizes(&mut self, cx: &mut Context<Self>) {
        self.choices.docked_height = Some(f32::from(self.arrangement.docked_height));
        self.choices.floating_width = Some(f32::from(self.arrangement.floating_size.width));
        self.choices.write(self.settings.clone(), cx);
    }

    /// A call gained video: one showing as a bar only docks, for its
    /// pictures to be seen.
    pub(super) fn show_video(&mut self) {
        if self.arrangement.layout == CallLayout::Bar {
            self.arrangement.layout = CallLayout::Docked;
        }
    }

    /// A call starts: a voice call shows as a bar, a video call docked,
    /// unless the user moved calls elsewhere.
    pub(super) fn arrange_new_call(&mut self, video: bool) {
        let layout = &mut self.arrangement.layout;
        *layout = match (*layout, video) {
            (CallLayout::Filled | CallLayout::Floating, true) => *layout,
            (_, true) => CallLayout::Docked,
            (_, false) => CallLayout::Bar,
        };
    }
}
