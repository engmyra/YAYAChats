//! A modal layer: content centered over the dimmed window, rising into
//! place as the window dims.

use gpui::prelude::*;
use gpui::{App, KeyDownEvent, Window, anchored, deferred, div, point, px};

use crate::motion::{fade_in, rise_in};
use crate::theme::Theme;

/// `content` centered over the whole window, dimmed behind it. Pressing the
/// dimmed part or Escape runs `on_dismiss`; `content` should occlude itself
/// so presses on it do not count. Escape dismisses it on the key's way
/// back up, after anything inside the dialog that answers Escape first
/// (a search being cleared, a field's menu) and before what lies under
/// the dialog, whenever the keyboard is inside it; owners whose
/// keyboard may be elsewhere answer Escape themselves too.
pub fn dialog(
    window: &Window,
    content: impl IntoElement,
    on_dismiss: impl Fn(&mut Window, &mut App) + 'static,
    theme: Theme,
) -> impl IntoElement {
    dialog_at(window, content, on_dismiss, theme, 2)
}

/// Like [`dialog`], but for a viewer opened from another dialog
/// (the media, links and docs window, say): priority 3, the photo
/// viewer's level, so it draws in front of that window instead of
/// behind it, and closing it leaves that window showing again.
pub fn dialog_viewer(
    window: &Window,
    content: impl IntoElement,
    on_dismiss: impl Fn(&mut Window, &mut App) + 'static,
    theme: Theme,
) -> impl IntoElement {
    dialog_at(window, content, on_dismiss, theme, 3)
}

/// Like [`dialog`], but over another dialog already showing (the
/// settings window, say): a question asked from inside it must not
/// be drawn under it.
pub fn dialog_over(
    window: &Window,
    content: impl IntoElement,
    on_dismiss: impl Fn(&mut Window, &mut App) + 'static,
    theme: Theme,
) -> impl IntoElement {
    dialog_at(window, content, on_dismiss, theme, 5)
}

fn dialog_at(
    window: &Window,
    content: impl IntoElement,
    on_dismiss: impl Fn(&mut Window, &mut App) + 'static,
    theme: Theme,
    priority: usize,
) -> impl IntoElement {
    let viewport = window.viewport_size();
    let on_dismiss = std::rc::Rc::new(on_dismiss);
    deferred(
        anchored().position(point(px(0.0), px(0.0))).child(fade_in(
            "dialog-scrim-in",
            div()
                .id("dialog-scrim")
                .w(viewport.width)
                .h(viewport.height)
                .flex()
                .items_center()
                .justify_center()
                .bg(theme.scrim)
                .occlude()
                .on_key_down({
                    let on_dismiss = std::rc::Rc::clone(&on_dismiss);
                    move |event: &KeyDownEvent, window, cx| {
                        if event.keystroke.key == "escape" {
                            cx.stop_propagation();
                            on_dismiss(window, cx);
                        }
                    }
                })
                .on_click(move |_, window, cx| on_dismiss(window, cx))
                .child(rise_in("dialog-in", div().child(content), 14.0)),
        )),
    )
    .with_priority(priority)
}
