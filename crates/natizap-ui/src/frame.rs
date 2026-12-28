use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, CursorStyle, Decorations, Hitbox, HitboxBehavior, Hsla, MouseButton,
    Pixels, Point, ResizeEdge, SharedString, Size, Tiling, TitlebarOptions, Window,
    WindowControlArea, canvas, div, point, px, rgb, svg, transparent_black,
};

use crate::Icon;
use crate::components::tooltip::Tooltip;
use crate::i18n::Tr as _;
use crate::pictures::{PictureSize, pictures};
use crate::theme::Theme;

/// Width of the invisible band around the window that resizes it, also used
/// for the shadow.
const EDGE: Pixels = px(10.0);
const CORNER_RADIUS: Pixels = px(10.0);
/// Height of a [`title_strip`]: the window buttons are 28 high and
/// a space tab row 30, so 32 holds both with the dead band over
/// the panes' tabs kept small.
pub const TITLE_STRIP_HEIGHT: Pixels = px(32.0);
/// macOS's close, minimize and zoom buttons: 12 points high, with their
/// first one this far in from the window's left edge.
const TRAFFIC_LIGHTS_INSET: Pixels = px(14.0);
const TRAFFIC_LIGHT_SIDE: Pixels = px(12.0);
/// Room a title bar at the window's left edge leaves for macOS's buttons,
/// beside its own padding.
const TRAFFIC_LIGHTS_ROOM: Pixels = px(64.0);

/// The title bar a natizap window asks the system for. On macOS none but
/// its window buttons, which sit over [`window_frame`]'s title bar, centred
/// in it; on Windows none at all, so natizap's own strip, in the theme's
/// colour, is the title bar instead of the system's black one; Linux
/// leaves it to natizap anyway.
#[must_use]
pub fn titlebar_options(title: impl Into<SharedString>) -> TitlebarOptions {
    TitlebarOptions {
        title: Some(title.into()),
        appears_transparent: cfg!(any(target_os = "macos", target_os = "windows")),
        traffic_light_position: Some(point(
            TRAFFIC_LIGHTS_INSET,
            (TITLE_STRIP_HEIGHT - TRAFFIC_LIGHT_SIDE) / 2.0,
        )),
    }
}

/// How much of the window's top left macOS's window buttons cover, which
/// content reaching the window's top must leave clear; nothing elsewhere.
#[must_use]
pub fn window_buttons_clearance() -> Pixels {
    if cfg!(target_os = "macos") {
        TITLE_STRIP_HEIGHT
    } else {
        px(0.0)
    }
}

/// How much of the window's left, along its top, macOS's window buttons
/// cover, which a title strip at the window's left edge leaves clear;
/// nothing elsewhere.
#[must_use]
pub fn window_buttons_room() -> Pixels {
    if cfg!(target_os = "macos") {
        TRAFFIC_LIGHTS_ROOM
    } else {
        px(0.0)
    }
}

/// Frames the window's content under natizap's title bar.
///
/// `title` goes on the left of the title bar, which also moves the window
/// when dragged. See [`bare_window_frame`] for the rest of the frame.
pub fn window_frame(
    window: &mut Window,
    cx: &mut App,
    title: impl IntoElement,
    content: impl IntoElement,
    theme: Theme,
) -> impl IntoElement {
    let bar = title_strip(window, cx, title, theme);
    bare_window_frame(
        window,
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(div().flex_none().pl(window_buttons_room()).child(bar))
            .child(div().flex_1().min_h_0().child(content)),
        theme,
    )
}

/// Frames the window's content with no title bar: the content puts a
/// [`title_strip`] where it wants one, and leaves macOS's window buttons
/// clear ([`window_buttons_clearance`]).
///
/// When the compositor leaves decorations to the app (GNOME on Wayland does),
/// it also draws the rounded corners, shadow and resize edges; otherwise the
/// compositor's own are used.
pub fn bare_window_frame(
    window: &mut Window,
    content: impl IntoElement,
    theme: Theme,
) -> impl IntoElement {
    let decorations = window.window_decorations();
    // Pictures nothing sizes otherwise are decoded as a chat's photos are.
    let body = pictures(PictureSize::Inline).size_full().child(
        div()
            .size_full()
            .overflow_hidden()
            .bg(rgb(theme.pane))
            .cursor(CursorStyle::Arrow)
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .child(content),
    );

    let Decorations::Client { tiling } = decorations else {
        window.set_client_inset(px(0.0));
        return div().size_full().child(body).into_any_element();
    };

    window.set_client_inset(EDGE);
    let body = body
        .border_color(rgb(theme.line))
        .when(!tiling.top, Styled::border_t_1)
        .when(!tiling.bottom, Styled::border_b_1)
        .when(!tiling.left, Styled::border_l_1)
        .when(!tiling.right, Styled::border_r_1)
        .when(!(tiling.top || tiling.left), |body| {
            body.rounded_tl(CORNER_RADIUS)
        })
        .when(!(tiling.top || tiling.right), |body| {
            body.rounded_tr(CORNER_RADIUS)
        })
        .when(!(tiling.bottom || tiling.left), |body| {
            body.rounded_bl(CORNER_RADIUS)
        })
        .when(!(tiling.bottom || tiling.right), |body| {
            body.rounded_br(CORNER_RADIUS)
        })
        .when(!tiling.is_tiled(), |body| {
            body.shadow(vec![
                gpui::BoxShadow::new(px(0.0), px(2.0), Hsla::black().opacity(0.45))
                    .blur_radius(EDGE / 2.0),
            ])
        });

    div()
        .id("window-edges")
        .size_full()
        .bg(transparent_black())
        .when(!tiling.top, |edges| edges.pt(EDGE))
        .when(!tiling.bottom, |edges| edges.pb(EDGE))
        .when(!tiling.left, |edges| edges.pl(EDGE))
        .when(!tiling.right, |edges| edges.pr(EDGE))
        .child(
            canvas(resize_hitbox, move |_, hitbox, window, _| {
                set_resize_cursor(&hitbox, tiling, window);
            })
            .size_full()
            .absolute(),
        )
        .on_mouse_move(|_, window, _| window.refresh())
        .on_mouse_down(MouseButton::Left, move |event, window, _| {
            if let Some(edge) = resize_edge(event.position, window.viewport_size(), tiling) {
                window.start_window_resize(edge);
            }
        })
        .child(body)
        .into_any_element()
}

/// A strip that moves the window when dragged, with `title` on its left
/// and, when the compositor leaves them to natizap, the window's buttons on
/// its right: a title bar, wherever the window puts it.
pub fn title_strip(
    window: &mut Window,
    cx: &mut App,
    title: impl IntoElement,
    theme: Theme,
) -> AnyElement {
    title_strip_closing(window, cx, title, theme, None)
}

/// A [`title_strip`] whose close button asks `on_close` instead of
/// closing the window itself: the main window, whose close button
/// exits natizap, as the tray's Exit does.
pub fn title_strip_closing(
    window: &mut Window,
    cx: &mut App,
    title: impl IntoElement,
    theme: Theme,
    on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
) -> AnyElement {
    let decorations = window.window_decorations();
    let maximized = window.is_maximized();
    // A press only arms the move; the drag that follows starts it. Starting
    // it on the press hands the pointer to the compositor, so a button in the
    // title (the updater's, the call bar's) would never see its click.
    let armed = window.use_keyed_state("title-bar-move", cx, |_, _| false);
    div()
        .id("title-bar")
        .h(TITLE_STRIP_HEIGHT)
        .flex_none()
        .flex()
        .items_center()
        // The window's own colour, so the strip reads as one part of
        // the window in a light theme as in a dark one.
        .bg(rgb(theme.pane))
        .pl_4()
        .pr_1()
        .on_mouse_down(MouseButton::Left, {
            let armed = armed.clone();
            move |event, window, cx| {
                if event.click_count != 2 {
                    armed.write(cx, true);
                } else {
                    // The drag area below hit-tests as the caption on
                    // Windows, where letting this press through would
                    // have the system toggle the size a second time,
                    // undoing the zoom here.
                    cx.stop_propagation();
                    if cfg!(target_os = "macos") {
                        // Zooms or minimizes, as the user set in System Settings.
                        window.titlebar_double_click();
                    } else {
                        window.zoom_window();
                    }
                }
            }
        })
        .on_mouse_up(MouseButton::Left, {
            let armed = armed.clone();
            move |_, _, cx| armed.write(cx, false)
        })
        .on_mouse_up_out(MouseButton::Left, {
            let armed = armed.clone();
            move |_, _, cx| armed.write(cx, false)
        })
        .on_mouse_move(move |event, window, cx| {
            if *armed.read(cx) && event.dragging() {
                armed.write(cx, false);
                window.start_window_move();
            }
        })
        .on_mouse_down(MouseButton::Right, |event, window, _| {
            window.show_window_menu(event.position);
        })
        .child(div().min_w_0().child(title))
        // The strip's empty room, which is what a drag takes hold of.
        // On Windows this hit-tests as the caption, which is what drags
        // the window there: `start_window_move` above does nothing on
        // Windows, and the drag area does nothing elsewhere. It is its
        // own element, beside the title and the buttons rather than
        // under them, so a press on either of those stays theirs: a
        // caption press would start the system's move loop instead of
        // reaching a button in the title, and would shadow the window
        // buttons' own hit-testing.
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .window_control_area(WindowControlArea::Drag),
        )
        // Windows hides its own title bar for natizap's strip (see
        // `titlebar_options`), so the strip carries the buttons there
        // too, as it does where the compositor leaves them to natizap.
        .when(
            matches!(decorations, Decorations::Client { .. }) || cfg!(target_os = "windows"),
            |bar| {
                bar.child(
                    div()
                        .flex()
                        .gap_0p5()
                        .child(window_button(
                            "minimize",
                            cx.tr("Minimize"),
                            Icon::Minimize,
                            WindowControlArea::Min,
                            theme.raised,
                            |window, _| {
                                window.minimize_window();
                            },
                            theme,
                        ))
                        .child(window_button(
                            "maximize",
                            cx.tr(if maximized { "Restore" } else { "Maximize" }),
                            if maximized {
                                Icon::Restore
                            } else {
                                Icon::Maximize
                            },
                            WindowControlArea::Max,
                            theme.raised,
                            |window, _| window.zoom_window(),
                            theme,
                        ))
                        .child(window_button(
                            "close",
                            cx.tr("Close"),
                            Icon::Close,
                            WindowControlArea::Close,
                            theme.alert,
                            move |window, cx| match &on_close {
                                Some(on_close) => on_close(window, cx),
                                None => window.remove_window(),
                            },
                            theme,
                        )),
                )
            },
        )
        .into_any_element()
}

fn window_button(
    id: &'static str,
    name: &'static str,
    icon: Icon,
    area: WindowControlArea,
    hover: u32,
    action: impl Fn(&mut Window, &mut App) + 'static,
    theme: Theme,
) -> impl IntoElement {
    div()
        .id(id)
        // Windows hit-tests the button as its own, for snap layouts.
        .window_control_area(area)
        .w(px(36.0))
        .h(px(28.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .text_color(rgb(theme.muted))
        .hover(move |style| style.bg(rgb(hover)).text_color(rgb(theme.text)))
        // Keep the title bar from starting a window move under the button.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, window, cx| action(window, cx))
        .tooltip(Tooltip::text(name))
        .child(
            svg()
                .path(icon.path())
                .size(px(16.0))
                .text_color(rgb(theme.muted)),
        )
}

fn resize_hitbox(_: Bounds<Pixels>, window: &mut Window, _: &mut App) -> Hitbox {
    let size = window.viewport_size();
    window.insert_hitbox(
        Bounds::new(point(px(0.0), px(0.0)), size),
        HitboxBehavior::Normal,
    )
}

fn set_resize_cursor(hitbox: &Hitbox, tiling: Tiling, window: &mut Window) {
    let Some(edge) = resize_edge(window.mouse_position(), window.viewport_size(), tiling) else {
        return;
    };
    let cursor = match edge {
        ResizeEdge::Top | ResizeEdge::Bottom => CursorStyle::ResizeUpDown,
        ResizeEdge::Left | ResizeEdge::Right => CursorStyle::ResizeLeftRight,
        ResizeEdge::TopLeft | ResizeEdge::BottomRight => CursorStyle::ResizeUpLeftDownRight,
        ResizeEdge::TopRight | ResizeEdge::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
    };
    window.set_cursor_style(cursor, hitbox);
}

/// Which window edge or corner `position` is on, if any. `size` must be the
/// window's current size: `window_bounds()` reports the restored size of a
/// maximized window, which once turned most of a maximized window into a
/// resize handle that swallowed clicks. Edges against the screen (tiled) do
/// not resize.
fn resize_edge(position: Point<Pixels>, size: Size<Pixels>, tiling: Tiling) -> Option<ResizeEdge> {
    let top = !tiling.top && position.y < EDGE;
    let bottom = !tiling.bottom && position.y > size.height - EDGE;
    let left = !tiling.left && position.x < EDGE;
    let right = !tiling.right && position.x > size.width - EDGE;
    Some(match (top, bottom, left, right) {
        (true, _, true, _) => ResizeEdge::TopLeft,
        (true, _, _, true) => ResizeEdge::TopRight,
        (_, true, true, _) => ResizeEdge::BottomLeft,
        (_, true, _, true) => ResizeEdge::BottomRight,
        (true, ..) => ResizeEdge::Top,
        (_, true, ..) => ResizeEdge::Bottom,
        (_, _, true, _) => ResizeEdge::Left,
        (_, _, _, true) => ResizeEdge::Right,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: Size<Pixels> = Size {
        width: px(1920.0),
        height: px(1048.0),
    };

    #[test]
    fn only_the_outer_band_of_a_floating_window_resizes() {
        let floating = Tiling::default();
        assert_eq!(
            resize_edge(point(px(5.0), px(500.0)), WINDOW, floating),
            Some(ResizeEdge::Left)
        );
        assert_eq!(
            resize_edge(point(px(1915.0), px(1045.0)), WINDOW, floating),
            Some(ResizeEdge::BottomRight)
        );
        assert_eq!(
            resize_edge(point(px(430.0), px(1016.0)), WINDOW, floating),
            None
        );
    }

    #[test]
    fn a_maximized_window_has_no_resize_edges() {
        let maximized = Tiling {
            top: true,
            left: true,
            right: true,
            bottom: true,
        };
        assert_eq!(
            resize_edge(point(px(5.0), px(1045.0)), WINDOW, maximized),
            None
        );
    }
}
