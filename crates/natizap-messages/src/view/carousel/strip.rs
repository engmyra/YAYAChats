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

/// Tiles built either side of what shows and of the visible
/// stretch: enough to step and scroll without a blank, few
/// enough that opening a chat of thousands of photos does not
/// build (and decode) every tile before the first frame. The
/// strip still holds every image: the count and the full
/// scroll range are the whole shelf, and off-screen tiles are
/// same-size placeholders preserving the scroll width, so
/// scrolling reaches all of them (15 of 15, or 1,500 of
/// 1,500). Only the visible tiles and these near neighbours
/// decode; scrolling redraws and builds the stretch scrolled
/// to, and tiles left far behind stop being drawn, so the
/// Tile cache's budget/idle trim releases them (128px/1MB,
/// as before) instead of RAM growing with the chat's total.
const BUILT_EITHER_SIDE: usize = 8;
/// Gap between tiles (`gap_1p5`), for the visible-stretch math.
const GAP: f32 = 6.0;

/// Whether the tile at display position `index` is built for
/// real: near what shows (`current`), or in/near the stretch
/// scrolled into view (`visible`, first..=last display
/// positions). Everything else is a placeholder.
fn tile_built(index: usize, current: Option<usize>, visible: Option<(usize, usize)>) -> bool {
    current.is_some_and(|current| index.abs_diff(current) <= BUILT_EITHER_SIDE)
        || visible.is_some_and(|(first, last)| {
            index + BUILT_EITHER_SIDE >= first && index <= last + BUILT_EITHER_SIDE
        })
}

/// The strip, empty until the chat's photos and videos are read.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a tile index from a clamped scroll offset, far below usize's range"
)]
pub(super) fn strip(carousel: &Carousel, cx: &mut Context<ConversationView>) -> Div {
    let theme = *cx.theme();
    let shelf = carousel.shelf();
    // Display order: oldest first, downloaded (or showing) only.
    let order: Vec<usize> = (0..shelf.len())
        .rev()
        .filter(|index| tiled(carousel, *index))
        .collect();
    // One tile or none is no strip: since not-downloaded
    // placeholders left the strip, a lone tile stood in a
    // 76px band of the viewer's near-black background — the
    // black area under the picture. The stage takes the
    // height instead; the arrows still step and download.
    if order.len() <= 1 {
        return div().flex_none();
    }
    let current_pos = carousel
        .at()
        .and_then(|at| order.iter().position(|index| *index == at));
    // The stretch scrolled into view, from the last frame's
    // scroll offset and width; before the first frame there is
    // none and the stretch around what shows is built.
    let viewport = f32::from(carousel.strip.bounds().size.width);
    let visible = (viewport > 0.0).then(|| {
        let pitch = TILE + GAP;
        let scrolled = (-f32::from(carousel.strip.offset().x)).max(0.0);
        let first = (scrolled / pitch) as usize;
        let last = ((scrolled + viewport) / pitch) as usize;
        (first.min(order.len() - 1), last.min(order.len() - 1))
    });
    let tiles = order.iter().enumerate().map(|(pos, &index)| {
        if !tile_built(pos, current_pos, visible) {
            // Same size, nothing decoded or stat'ed: the strip
            // keeps its length and reveal index, and scrolling
            // here redraws with this stretch built.
            return div()
                .flex_none()
                .size(px(TILE))
                .rounded_md()
                .bg(rgb(theme.raised))
                .opacity(0.55)
                .into_any_element();
        }
        let item = &shelf[index];
        let current = carousel.at() == Some(index);
        let video = item.media.fetch.kind == ContentKind::Video;
        let picture = item.strip_picture(carousel.made.get(&index));
        let downloaded = item.downloaded;
        let shown = picture.is_some();
        let hovered_media = item.media.clone();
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
            // Hovering a tile decodes it at viewer size, so
            // clicking it shows it sharp at once.
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered {
                    this.preload_thumbnail(&hovered_media, cx);
                }
            }))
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
            .into_any_element()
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

#[cfg(test)]
mod tests {
    use super::{BUILT_EITHER_SIDE, tile_built};

    #[test]
    fn only_tiles_near_showing_or_visible_are_built() {
        // Around what shows, before any scroll is known.
        assert!(tile_built(100, Some(100), None));
        assert!(tile_built(100 + BUILT_EITHER_SIDE, Some(100), None));
        assert!(!tile_built(100 + BUILT_EITHER_SIDE + 1, Some(100), None));
        assert!(!tile_built(0, Some(100), None));
        // Scrolled far from what shows: that stretch builds too,
        // the middle stays placeholders.
        assert!(tile_built(500, Some(100), Some((490, 520))));
        assert!(tile_built(
            490 - BUILT_EITHER_SIDE,
            Some(100),
            Some((490, 520))
        ));
        assert!(!tile_built(300, Some(100), Some((490, 520))));
        // Nothing known yet: nothing built beyond the caller
        // passing what shows.
        assert!(!tile_built(0, None, None));
    }
}
