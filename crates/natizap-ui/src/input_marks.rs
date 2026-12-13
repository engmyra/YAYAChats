//! What a [`TextInput`]'s owner marks on its text: stretches lit in the
//! link color and misspelled words underlined, and where the user right
//! clicked, for the owner's menu.

use std::ops::Range;

use gpui::{Context, EventEmitter, MouseDownEvent, Pixels, Point, Window};

use crate::input::TextInput;

/// The user right clicked a [`TextInput`]: the owner may offer a menu, e.g.
/// corrections for the word clicked.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContextClicked {
    /// The byte offset into the text the click landed on.
    pub index: usize,
    /// Where, in the window.
    pub position: Point<Pixels>,
}

impl EventEmitter<ContextClicked> for TextInput {}

impl TextInput {
    /// Shows the byte ranges `highlights` of the text in the theme's link
    /// color, e.g. people mentioned. The owner keeps them in step with the
    /// text as it changes.
    pub fn set_highlights(&mut self, highlights: Vec<Range<usize>>, cx: &mut Context<Self>) {
        if self.highlights != highlights {
            self.highlights = highlights;
            cx.notify();
        }
    }

    /// Underlines the byte ranges `misspelled` of the text with a wavy
    /// line. The owner keeps them in step with the text as it changes.
    pub fn set_misspelled(&mut self, misspelled: Vec<Range<usize>>, cx: &mut Context<Self>) {
        if self.misspelled != misspelled {
            self.misspelled = misspelled;
            cx.notify();
        }
    }

    pub(crate) fn on_right_click(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        let index = self.index_for_mouse_position(event.position);
        // A click inside the selection keeps it, for the menu to act
        // on; anywhere else the caret goes where the user clicked, so
        // Paste and Delete land there.
        if !(self.selected_range.start <= index && index <= self.selected_range.end)
            || self.selected_range.is_empty()
        {
            self.move_to(index, window, cx);
        }
        self.open_menu(event.position, cx);
        cx.emit(ContextClicked {
            index,
            position: event.position,
        });
    }
}
