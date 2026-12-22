//! The strip of small pictures under the carousel's stage: the chat's
//! downloaded photos and videos, oldest on the left, what shows lit and
//! kept in view. Not-downloaded items whose preview is gone used to sit
//! here as camera placeholders with a download badge — a strip of blanks
//! beside the one picture that opened — so they stay off the strip, and
//! stepping skips them too, landing on the next downloaded item instead
//! of their refusal banner; what shows always keeps its tile,
//! downloaded or not.

use gpui::prelude::*;
use gpui::{Context, Div, ObjectFit, SharedString, div, img, px, rgb, svg};
use natizap_protocol::ContentKind;
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{Icon, PictureSize, pictures};

use crate::carousel::Carousel;
use crate::view::ConversationView;

/// Height the strip takes under the stage.
pub(super) const HEIGHT: f32 = 76.0;
/// Side of one small picture.
const TILE: f32 = 52.0;

/// Whether shelf item `index` gets a strip tile: downloaded, or what
/// shows now (opened from a not-downloaded bubble, it may still be
/// landing).
fn tiled(carousel: &Carousel, index: usize) -> bool {
    carousel.at() == Some(index)
        || carousel
            .shelf()
            .get(index)
            .is_some_and(|item| item.downloaded)
}

/// Scrolls the strip so what shows is in view.
pub(super) fn reveal(carousel: &Carousel) {
    if let Some(at) = carousel.at() {
        // The strip runs oldest first; the shelf, newest first.
        // What shows sits after every tiled item older than it.
        let older_tiled = (at + 1..carousel.shelf().len())
            .filter(|index| tiled(carousel, *index))
            .count();
        carousel.strip.scroll_to_item(older_tiled);
    }
}

/// The strip, empty until the chat's photos and videos are read.
pub(super) fn strip(carousel: &Carousel, cx: &mut Context<ConversationView>) -> Div {
    let theme = *cx.theme();
    let shelf = carousel.shelf();
    // One tile or none is no strip: since not-downloaded
    // placeholders left the strip, a lone tile stood in a
    // 76px band of the viewer's near-black background — the
    // black area under the picture. The stage takes the
    // height instead; the arrows still step and download.
    if (0..shelf.len())
        .filter(|index| tiled(carousel, *index))
        .count()
        <= 1
    {
        return div().flex_none();
    }
    let tiles = shelf
        .iter()
        .enumerate()
        .rev()
        .filter(|(index, _)| tiled(carousel, *index))
        .map(|(index, item)| {
            let current = carousel.at() == Some(index);
            let video = item.media.fetch.kind == ContentKind::Video;
            let picture = item.strip_picture(carousel.made.get(&index));
            let downloaded = item.downloaded;
            let shown = picture.is_some();
            div()
                .id(SharedString::from(format!(
                    "strip-{}",
                    item.media.fetch.message_id
                )))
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
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.jump_carousel(index, cx);
                }))
                .child(match picture {
                    Some(picture) => img(picture)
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
                .when(!downloaded, |tile| {
                    // Clear not-downloaded mark over the preview.
                    tile.child(
                        div()
                            .absolute()
                            .bottom_0()
                            .right_0()
                            .size(px(18.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_tl_md()
                            .bg(rgb(theme.accent))
                            .child(
                                svg()
                                    .path(Icon::Download.path())
                                    .size(px(11.0))
                                    .text_color(rgb(theme.accent_ink)),
                            ),
                    )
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
        });
    div()
        .flex_none()
        .h(px(HEIGHT))
        .flex()
        .justify_center()
        // A surface of its own, not the viewer's deep
        // background showing through around the tiles.
        .bg(rgb(theme.panel))
        .border_t_1()
        .border_color(rgb(theme.line))
        .child(
            pictures(PictureSize::Tile).size_full().child(
                div()
                    .id("carousel-strip")
                    .max_w_full()
                    .h_full()
                    .px_4()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .overflow_x_scroll()
                    .track_scroll(&carousel.strip)
                    .children(tiles),
            ),
        )
}
