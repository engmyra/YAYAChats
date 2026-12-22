//! The viewer's stage: what shows, as large as it allows, its strip
//! of small pictures under it, and a photo's zoom.

use gpui::prelude::*;
use gpui::{
    Context, CursorStyle, Div, ImageSource, MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit,
    Pixels, Point, ScrollEvent, SharedString, Window, div, img, point, px, rgb, svg,
};
use natizap_protocol::ContentKind;
use natizap_ui::motion::{fade_in, slide_in};
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{Icon, PictureSize, Tr as _, Vec2, Zoom, pictures};

use super::{Moved, NOTCH_PIXELS, SIDE, SLIDE, STRIP, TILE, TOP_BAR};
use crate::feed::ChannelFeed;
use crate::post_media::media_ratio;
use crate::store::Post;

impl ChannelFeed {
    /// What shows, as large as the stage allows, sliding in from the
    /// side it came from, between the buttons to step to its
    /// neighbours.
    pub(super) fn viewer_stage(&self, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let (Some(viewer), Some(post)) = (self.viewer.as_ref(), self.viewer_post()) else {
            return div().into_any_element();
        };
        let id = SharedString::from(format!("channel-viewer-{}", post.server_id));
        let content = match &viewer.player {
            Some((playing, player)) if *playing == post.server_id => div()
                .size_full()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(player.clone()),
            _ => self.viewer_still(post, window, cx),
        };
        let content = content.id(id.clone()).on_mouse_down(
            MouseButton::Right,
            cx.listener(|feed, event: &MouseDownEvent, _, cx| {
                if let Some(viewer) = feed.viewer.as_mut() {
                    viewer.menu = Some(event.position);
                }
                cx.stop_propagation();
                cx.notify();
            }),
        );
        let content = match viewer.moved {
            Moved::Opened => fade_in(id, content).into_any_element(),
            Moved::Older => slide_in(id, content, -SLIDE).into_any_element(),
            Moved::Newer => slide_in(id, content, SLIDE).into_any_element(),
        };
        div()
            .id("channel-viewer-stage")
            .flex_1()
            .min_h_0()
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .px(px(SIDE))
            .on_click(cx.listener(|feed, _, _, cx| feed.close_viewer(cx)))
            .child(content)
            .child(self.side_button(Moved::Older, cx))
            .child(self.side_button(Moved::Newer, cx))
            .into_any_element()
    }

    /// A photo, zoomable, or a video's still while it downloads or
    /// its player comes.
    fn viewer_still(&self, post: &Post, window: &Window, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        let Some(viewer) = self.viewer.as_ref() else {
            return div();
        };
        let video = post.kind == Some(ContentKind::Video);
        let (file, busy, failed) = {
            let book = self.book.read(cx);
            (
                book.file_of(post.server_id).map(|path| path.to_owned()),
                book.downloading(post.server_id),
                book.download_failed(post.server_id),
            )
        };
        let source: Option<ImageSource> = match file {
            Some(file) if !video => Some(file.into()),
            _ => self.pictures.get(&post.server_id).cloned().map(Into::into),
        };
        let geometry = Geometry::of(post, window.viewport_size());
        if let (Some(source), false) = (&source, video) {
            return zoom_photo(source.clone(), viewer.zoom, geometry, cx);
        }
        let frame = div()
            .relative()
            .w(px(geometry.fit.x))
            .h(px(geometry.fit.y))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .flex()
            .items_center()
            .justify_center();
        let frame = match source {
            Some(source) => frame.child(
                pictures(PictureSize::Full).size_full().child(
                    img(source)
                        .size_full()
                        .rounded(px(8.0))
                        .object_fit(ObjectFit::Contain),
                ),
            ),
            None => frame.child(
                svg()
                    .path(if video { Icon::Video } else { Icon::Camera }.path())
                    .size(px(40.0))
                    .text_color(rgb(theme.muted)),
            ),
        };
        frame.when(video || busy || failed, |frame| {
            frame.child(
                div()
                    .absolute()
                    .bottom_3()
                    .px_3()
                    .py_1()
                    .rounded_full()
                    .bg(rgb(theme.deep))
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr(if failed {
                        "Download failed — tap to retry"
                    } else {
                        "Loading…"
                    })),
            )
        })
    }

    /// The strip of small pictures under the stage: the channel's
    /// downloaded media oldest first, what shows lit and kept in
    /// view. Not-downloaded posts stay off it, as in the chat
    /// carousel — a strip of camera placeholders beside the one
    /// picture that opened — and stepping skips them too; what
    /// shows always keeps its tile, downloaded or not.
    pub(super) fn viewer_strip(&self, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        let Some(viewer) = self.viewer.as_ref() else {
            return div();
        };
        let downloaded: Vec<bool> = viewer
            .ids
            .iter()
            .map(|server_id| self.book.read(cx).file_of(*server_id).is_some())
            .collect();
        let tiles: Vec<_> = viewer
            .ids
            .iter()
            .enumerate()
            .filter(|(index, _)| *index == viewer.at || downloaded[*index])
            .map(|(index, server_id)| {
            let server_id = *server_id;
            let current = viewer.at == index;
            let post = self.shown.iter().find(|post| post.server_id == server_id);
            let video = post.is_some_and(|post| post.kind == Some(ContentKind::Video));
            let source: Option<ImageSource> = match post {
                Some(post) if post.kind == Some(ContentKind::Photo) => self
                    .book
                    .read(cx)
                    .file_of(server_id)
                    .map(|file| file.to_owned().into())
                    .or_else(|| self.pictures.get(&server_id).cloned().map(Into::into)),
                _ => self.pictures.get(&server_id).cloned().map(Into::into),
            };
            let shown = source.is_some();
            div()
                .id(SharedString::from(format!("viewer-strip-{server_id}")))
                .relative()
                .flex_none()
                .size(px(TILE))
                .flex()
                .items_center()
                .justify_center()
                .overflow_hidden()
                .rounded_md()
                .bg(rgb(theme.raised))
                .border_2()
                .border_color(if current {
                    rgb(theme.text)
                } else {
                    gpui::transparent_black().into()
                })
                .opacity(if current { 1.0 } else { 0.55 })
                .cursor_pointer()
                .hover(|tile| tile.opacity(1.0))
                .on_click(cx.listener(move |feed, _, _, cx| {
                    cx.stop_propagation();
                    feed.go_viewer(index, cx);
                }))
                .child(match source {
                    Some(source) => img(source)
                        .size(px(TILE))
                        .flex_none()
                        .object_fit(ObjectFit::Cover)
                        .into_any_element(),
                    None => svg()
                        .path(if video { Icon::Video } else { Icon::Camera }.path())
                        .size(px(18.0))
                        .text_color(rgb(theme.muted))
                        .into_any_element(),
                })
                .when(video && shown, |tile| {
                    tile.child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                svg()
                                    .path(Icon::Play.path())
                                    .size(px(16.0))
                                    .text_color(rgb(theme.text)),
                            ),
                    )
                })
            })
            .collect();
        // One tile alone in the strip band is the black area the
        // chat carousel hides; the stage takes the room instead.
        if tiles.len() <= 1 {
            return div().flex_none();
        }
        div()
            .flex_none()
            .h(px(STRIP))
            .flex()
            .justify_center()
            .child(
                pictures(PictureSize::Tile).size_full().child(
                    div()
                        .id("channel-viewer-strip")
                        .max_w_full()
                        .h_full()
                        .px_4()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .overflow_x_scroll()
                        .track_scroll(&viewer.strip)
                        .children(tiles),
                ),
            )
    }
}

/// Where a photo shows: the room the stage leaves it, centred at
/// `centre` on the window, and the size at which it fits in it.
#[derive(Debug, Clone, Copy)]
pub(super) struct Geometry {
    pub(super) fit: Vec2,
    pub(super) room: Vec2,
    pub(super) centre: Point<Pixels>,
}

impl Geometry {
    pub(super) fn of(post: &Post, viewport: gpui::Size<Pixels>) -> Self {
        let stage_h = f32::from(viewport.height) - TOP_BAR - STRIP;
        let room = Vec2::new(
            (f32::from(viewport.width) - 2.0 * SIDE).max(0.0),
            (stage_h - 32.0).max(0.0),
        );
        let ratio = media_ratio(post).unwrap_or(4.0 / 3.0);
        let fit = if room.x / ratio <= room.y {
            Vec2::new(room.x, room.x / ratio)
        } else {
            Vec2::new(room.y * ratio, room.y)
        };
        Self {
            fit,
            room,
            centre: point(viewport.width / 2.0, px(TOP_BAR + stage_h / 2.0)),
        }
    }

    fn off_centre(&self, position: Point<Pixels>) -> Vec2 {
        Vec2::new(
            f32::from(position.x - self.centre.x),
            f32::from(position.y - self.centre.y),
        )
    }

    fn on_photo(&self, zoom: Zoom, position: Point<Pixels>) -> bool {
        let (origin, size) = zoom.placed(self.fit, self.room);
        let at = self.off_centre(position);
        let (x, y) = (at.x + self.room.x / 2.0, at.y + self.room.y / 2.0);
        (origin.x..origin.x + size.x).contains(&x) && (origin.y..origin.y + size.y).contains(&y)
    }
}

/// The photo from `source`, zoomed as `zoom` says, in its room: the
/// wheel zooms around the pointer, a drag moves it once zoomed, and
/// a double click zooms in or back to fit, as in the chat carousel.
fn zoom_photo(
    source: ImageSource,
    zoom: Zoom,
    geometry: Geometry,
    cx: &mut Context<ChannelFeed>,
) -> Div {
    let (origin, size) = zoom.placed(geometry.fit, geometry.room);
    div()
        .relative()
        .w(px(geometry.room.x))
        .h(px(geometry.room.y))
        .overflow_hidden()
        .when(zoom.zoomed(), |room| room.cursor(CursorStyle::OpenHand))
        .on_scroll(cx.listener(move |feed, event: &ScrollEvent, _, cx| {
            let notches = f32::from(event.delta.pixel_delta(px(NOTCH_PIXELS)).y) / NOTCH_PIXELS;
            let pointer = geometry.off_centre(event.position);
            if let Some(viewer) = feed.viewer.as_mut() {
                viewer.zoom = viewer
                    .zoom
                    .wheel(notches, pointer, geometry.fit, geometry.room);
                cx.notify();
            }
            cx.stop_propagation();
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |feed, event: &MouseDownEvent, _, cx| {
                let Some(viewer) = feed.viewer.as_mut() else {
                    return;
                };
                // Beside the photo at fit size, the click goes on to
                // close the viewer, as in the chat carousel.
                if !viewer.zoom.zoomed() && !geometry.on_photo(viewer.zoom, event.position) {
                    return;
                }
                cx.stop_propagation();
                if event.click_count == 2 {
                    let pointer = geometry.off_centre(event.position);
                    viewer.zoom = viewer.zoom.toggle(pointer, geometry.fit, geometry.room);
                    viewer.dragging = None;
                } else if viewer.zoom.zoomed() {
                    viewer.dragging = Some(event.position);
                }
                cx.notify();
            }),
        )
        .on_mouse_move(cx.listener(move |feed, event: &MouseMoveEvent, _, cx| {
            let Some(viewer) = feed.viewer.as_mut() else {
                return;
            };
            let Some(from) = viewer.dragging else {
                return;
            };
            if event.pressed_button != Some(MouseButton::Left) {
                viewer.dragging = None;
                return;
            }
            let delta = Vec2::new(
                f32::from(event.position.x - from.x),
                f32::from(event.position.y - from.y),
            );
            viewer.dragging = Some(event.position);
            viewer.zoom = viewer.zoom.drag(delta, geometry.fit, geometry.room);
            cx.notify();
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|feed, _, _, _| {
                if let Some(viewer) = feed.viewer.as_mut() {
                    viewer.dragging = None;
                }
            }),
        )
        .child(
            pictures(PictureSize::Full).absolute().size_full().child(
                img(source)
                    .absolute()
                    .left(px(origin.x))
                    .top(px(origin.y))
                    .w(px(size.x))
                    .h(px(size.y))
                    .rounded(px(8.0))
                    .object_fit(ObjectFit::Contain),
            ),
        )
}
