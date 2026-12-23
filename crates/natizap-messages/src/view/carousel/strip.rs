//! The strip of small pictures under the carousel's stage: every
//! photo and video on the shelf, oldest on the left, what shows lit
//! and kept in view — all of them, downloaded or not, so the strip
//! count is the viewer's count (23 of 36 shows 36 tiles, fix272;
//! before, only downloaded items were tiled and a Global Media
//! opening showed some images only, the strip ending early with
//! empty room beside it). A not-downloaded tile shows its preview
//! with a download badge; pressing it is the explicit press that
//! downloads it. Stepping with the arrows lands on
//! not-downloaded items too (fix275): each downloads over its
//! preview, and one that fails rests with its banner and Retry
//! press instead of closing the viewer.

use gpui::prelude::*;
use gpui::{Context, Div, ObjectFit, SharedString, Stateful, div, img, px, rgb, svg};
use natizap_protocol::ContentKind;
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{Icon, PictureSize, pictures};

use crate::carousel::Carousel;
use crate::view::ConversationView;

/// Height the strip takes under the stage.
pub(super) const HEIGHT: f32 = 76.0;
/// Side of one small picture.
const TILE: f32 = 52.0;

/// Where shelf item `at` sits in the strip: the strip runs oldest
/// first, the shelf newest first, and every shelf item has a tile,
/// so the place is the mirror of the shelf index.
fn display_pos(at: usize, shelf_len: usize) -> usize {
    shelf_len - 1 - at
}

/// Scrolls the strip so what shows is in view.
pub(super) fn reveal(carousel: &Carousel) {
    if let Some(at) = carousel.at() {
        carousel
            .strip
            .scroll_to_item(display_pos(at, carousel.shelf().len()));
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
/// Either side of what shows: wide enough to cover a whole
/// wide window's worth of tiles (a 1920px window shows ~33)
/// plus stepping room, because on the first frame — and
/// right after reveal scrolls programmatically — the scroll
/// offset/bounds are still last frame's, so the visible
/// stretch below cannot be trusted yet and only this range
/// is built. At 8, Boss's 3688-of-3775 strip showed ~10
/// thumbs then empty placeholders across the rest of the
/// window until a scroll redrew it (fix278). The Tile
/// cache budget (128px/1MB) still caps decoded RAM; tiles
/// built but off-screen are evicted first.
const BUILT_EITHER_SIDE: usize = 40;
/// Extra tiles built past each end of the stretch scrolled
/// into view, so scrolling a screenful lands on pictures,
/// not placeholders that fill in after.
const VISIBLE_MARGIN: usize = 16;
/// Gap between tiles (`gap_1p5`), for the visible-stretch math.
const GAP: f32 = 6.0;

/// Whether the tile at display position `index` is built for
/// real: near what shows (`current`), or in/near the stretch
/// scrolled into view (`visible`, first..=last display
/// positions). Everything else is a placeholder.
fn tile_built(index: usize, current: Option<usize>, visible: Option<(usize, usize)>) -> bool {
    current.is_some_and(|current| index.abs_diff(current) <= BUILT_EITHER_SIDE)
        || visible.is_some_and(|(first, last)| {
            index + VISIBLE_MARGIN >= first && index <= last + VISIBLE_MARGIN
        })
}

/// The strip, empty until the chat's photos and videos are read.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a tile index from a clamped scroll offset, far below usize's range"
)]
pub(super) fn strip(carousel: &Carousel, cx: &mut Context<ConversationView>) -> Stateful<Div> {
    let theme = *cx.theme();
    let shelf = carousel.shelf();
    // Display order: oldest first, every shelf item tiled —
    // downloaded, preview-only, or still to download — so the
    // strip holds as many tiles as the count over the stage.
    let order: Vec<usize> = (0..shelf.len()).rev().collect();
    // One tile or none is no strip: a lone tile stood in a
    // 76px band of the viewer's near-black background — the
    // black area under the picture. The stage takes the
    // height instead; the arrows still step and download.
    if order.len() <= 1 {
        return div().id("carousel-strip-band").flex_none();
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
        // Less the strip's own side padding (`px_4`).
        let scrolled = (-f32::from(carousel.strip.offset().x) - 16.0).max(0.0);
        let first = (scrolled / pitch) as usize;
        let last = ((scrolled + viewport) / pitch) as usize;
        (first.min(order.len() - 1), last.min(order.len() - 1))
    });
    let tiles = order.iter().enumerate().map(|(pos, &index)| {
        if !tile_built(pos, current_pos, visible) {
            // Same size, nothing decoded or stat'ed: the strip
            // keeps its length and reveal index, and scrolling
            // here redraws with this stretch built. Never an
            // empty tile, though: a fast scroll can land here
            // for a frame, so it carries the camera/video mark
            // (and the download badge when not downloaded)
            // until its preview builds in.
            // Only near placeholders carry the mark: thousands
            // of far tiles stay plain same-size divs, so a
            // 3,775-photo shelf does not build thousands of
            // icons a frame for tiles nobody can see.
            let near = current_pos.is_some_and(|c| pos.abs_diff(c) <= BUILT_EITHER_SIDE * 4)
                || visible.is_some_and(|(first, last)| {
                    pos + VISIBLE_MARGIN * 4 >= first && pos <= last + VISIBLE_MARGIN * 4
                });
            if !near {
                return div()
                    .flex_none()
                    .size(px(TILE))
                    .rounded_md()
                    .bg(rgb(theme.raised))
                    .opacity(0.55)
                    .into_any_element();
            }
            let far = &shelf[index];
            let far_video = far.media.fetch.kind == ContentKind::Video;
            return div()
                .relative()
                .flex_none()
                .size(px(TILE))
                .flex()
                .items_center()
                .justify_center()
                .overflow_hidden()
                .rounded_md()
                .bg(rgb(theme.raised))
                .opacity(0.55)
                .child(
                    svg()
                        .path(if far_video { Icon::Video } else { Icon::Camera }.path())
                        .size(px(18.0))
                        .text_color(rgb(theme.muted)),
                )
                .when(!far.downloaded, |tile| {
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
                .into_any_element();
        }
        let item = &shelf[index];
        let current = carousel.at() == Some(index);
        let video = item.media.fetch.kind == ContentKind::Video;
        let picture = item.strip_picture(carousel.made.get(&index));
        let downloaded = item.downloaded;
        // Gone/expired (link dead, no file): alert badge over
        // the preview, not the download badge — pressing it
        // still asks the sender's phone to upload again.
        let gone = !downloaded && item.media.fetch.media.link_expired();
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
                // Clear not-downloaded (or gone) mark over the preview.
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
                                .path(if gone { Icon::Alert } else { Icon::Download }.path())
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
        .id("carousel-strip-band")
        .flex_none()
        .h(px(HEIGHT))
        // A surface of its own, not the viewer's deep
        // background showing through around the tiles. The
        // scroll row takes the full width: centred with a
        // shrink-to-fit width, a strip wider than the window
        // clipped its left tiles out of scroll reach and a
        // narrower one sat as a short row with empty room
        // beside it (the Global Media screenshot, fix272).
        .bg(rgb(theme.panel))
        .border_t_1()
        .border_color(rgb(theme.line))
        // Scrolling redraws, so the stretch scrolled to is
        // built and its placeholders become pictures; without
        // this the grey placeholders stayed until some other
        // change redrew the viewer.
        .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
        .child(
            pictures(PictureSize::Tile).size_full().child(
                div()
                    .id("carousel-strip")
                    .w_full()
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
    use super::{BUILT_EITHER_SIDE, VISIBLE_MARGIN, display_pos, tile_built};

    #[test]
    fn every_shelf_item_has_a_tile_place() {
        // 23 of 36: shelf index 13 (newest first) is strip
        // place 22 (oldest first), and the strip holds all 36.
        assert_eq!(display_pos(13, 36), 22);
        assert_eq!(display_pos(0, 36), 35);
        assert_eq!(display_pos(35, 36), 0);
    }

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
            490 - VISIBLE_MARGIN,
            Some(100),
            Some((490, 520))
        ));
        assert!(!tile_built(
            490 - VISIBLE_MARGIN - 1,
            Some(100),
            Some((490, 520))
        ));
        assert!(!tile_built(300, Some(100), Some((490, 520))));
        // Nothing known yet: nothing built beyond the caller
        // passing what shows.
        assert!(!tile_built(0, None, None));
    }
}
