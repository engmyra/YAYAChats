//! A question the user must answer before going on, e.g. confirming a
//! deletion, over the dimmed window.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{AnyElement, App, ClickEvent, FontWeight, SharedString, Window, div, px, rgb};

use crate::components::button::{Button, ButtonVariant};
use crate::components::dialog::{dialog, dialog_over};
use crate::theme::ActiveTheme as _;

type Handler = Rc<dyn Fn(&mut Window, &mut App)>;

/// A modal question with its answers as buttons. Pressing outside it, on
/// the dimmed window, runs `on_dismiss`.
#[derive(IntoElement)]
pub struct AlertDialog {
    title: SharedString,
    description: Option<SharedString>,
    body: Option<AnyElement>,
    actions: Vec<(SharedString, ButtonVariant, Handler)>,
    on_dismiss: Handler,
    /// Draw over another dialog already showing.
    over: bool,
}

impl std::fmt::Debug for AlertDialog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AlertDialog")
            .field("title", &self.title)
            .finish_non_exhaustive()
    }
}

impl AlertDialog {
    /// A dialog asking `title`; `on_dismiss` runs when the user backs out.
    pub fn new(
        title: impl Into<SharedString>,
        on_dismiss: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            title: title.into(),
            description: None,
            body: None,
            actions: Vec::new(),
            on_dismiss: Rc::new(on_dismiss),
            over: false,
        }
    }

    /// Draw over another dialog already showing, for a question
    /// asked from inside one (a settings page, say).
    #[must_use]
    pub fn over(mut self) -> Self {
        self.over = true;
        self
    }

    /// A line explaining what the answers do.
    #[must_use]
    pub fn description(mut self, text: impl Into<SharedString>) -> Self {
        self.description = Some(text.into());
        self
    }

    /// Something of the asker's own under the description, e.g. a field
    /// to type a date into.
    #[must_use]
    pub fn body(mut self, body: impl IntoElement) -> Self {
        self.body = Some(body.into_any_element());
        self
    }

    /// An answer; the last one added sits rightmost.
    #[must_use]
    pub fn action(
        mut self,
        label: impl Into<SharedString>,
        variant: ButtonVariant,
        on_select: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.actions
            .push((label.into(), variant, Rc::new(on_select)));
        self
    }
}

impl RenderOnce for AlertDialog {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = *cx.theme();
        let dismiss = Rc::clone(&self.on_dismiss);
        // Never wider or taller than the window it floats over: in
        // the small floating call window a fixed panel was clipped
        // on both sides, its text and answers unreachable. Past the
        // window's height it scrolls instead.
        let viewport = window.viewport_size();
        let panel = div()
            .id("alert-dialog")
            .w(px(380.0).min(viewport.width - px(24.0)))
            .max_h(viewport.height - px(24.0))
            .overflow_y_scroll()
            .p_5()
            .flex()
            .flex_col()
            .gap_2()
            .rounded_xl()
            .bg(rgb(theme.panel))
            .map(|surface| theme.glass(surface))
            .occlude()
            .child(
                div()
                    .text_size(px(16.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.text))
                    .child(self.title),
            )
            .children(self.body)
            .children(self.description.map(|text| {
                div()
                    .text_size(px(14.0))
                    .text_color(rgb(theme.muted))
                    .child(text)
            }))
            .child(
                div()
                    .pt_3()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap_2()
                    .children(self.actions.into_iter().enumerate().map(
                        |(index, (label, variant, on_select))| {
                            Button::new(("alert-action", index))
                                .label(label)
                                .variant(variant)
                                .on_click(move |_: &ClickEvent, window, cx| on_select(window, cx))
                        },
                    )),
            );
        if self.over {
            dialog_over(window, panel, move |window, cx| dismiss(window, cx), theme)
                .into_any_element()
        } else {
            dialog(window, panel, move |window, cx| dismiss(window, cx), theme).into_any_element()
        }
    }
}
