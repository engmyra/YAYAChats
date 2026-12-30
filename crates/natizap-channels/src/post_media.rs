//! A channel post's attachment in the feed, drawn as a social feed
//! draws its media: the picture fills the card's width at its natural
//! aspect, its height capped and the overflow cropped, and a press
//! opens it full-size. What is not downloaded yet waits behind a
//! download badge in a frame of the same size. Nothing downloads on
//! sight unless the channel's rule says so (see `media`).

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    Context, Entity, Image, ImageSource, MouseButton, ObjectFit, SharedString, div, img, px, rgb,
    svg,
};
use natizap_protocol::ContentKind;
use natizap_ui::theme::Theme;
use natizap_ui::{Icon, PictureSize, Tooltip, Tr as _, pictures};

use crate::book::ChannelBook;
use crate::feed::ChannelFeed;
use crate::media::{Then, length, size};
use crate::store::Post;

/// The tallest a post's picture draws in the feed, however tall it
/// is: past this it crop-fills the frame, as in a social feed, and a
/// press opens it whole in the viewer.
const MAX_HEIGHT: f32 = 520.0;
/// The widest shape a post's picture draws at: a panorama crop-fills
/// a frame this shape instead of a thin strip across the card.
const WIDEST_RATIO: f32 = 2.5;

/// Whether `post` carries a picture (a photo or a video), and the
/// shape it draws at in the feed, width over height from the media's
/// own dimensions. A post whose dimensions WhatsApp did not send
/// draws at the usual landscape shape.
pub(crate) fn picture_ratio(post: &Post) -> Option<f32> {
    media_ratio(post).map(|ratio| ratio.min(WIDEST_RATIO))
}

/// A picture post's true shape, width over height, for the viewer,
/// where the whole picture shows at its own aspect.
pub(crate) fn media_ratio(post: &Post) -> Option<f32> {
    if !matches!(post.kind, Some(ContentKind::Photo | ContentKind::Video)) {
        return None;
    }
    let media = post.media.as_ref()?;
    #[expect(
        clippy::cast_precision_loss,
        reason = "image sides are far below f32's exact range"
    )]
    let ratio = match (media.width, media.height) {
        (Some(width), Some(height)) if width > 0 && height > 0 => width as f32 / height as f32,
        _ => 4.0 / 3.0,
    };
    Some(ratio)
}

/// A post's attachment: a picture filling its frame for a photo or
/// video, a compact row for anything else. A press opens it,
/// downloading it first when it is not here yet.
pub(crate) fn tile(
    book: &Entity<ChannelBook>,
    post: &Post,
    picture: Option<Arc<Image>>,
    theme: Theme,
    cx: &mut Context<ChannelFeed>,
) -> gpui::AnyElement {
    let server_id = post.server_id;
    let kind = post.kind.unwrap_or(ContentKind::Document);
    let media = post.media.clone().unwrap_or_default();
    let (here, busy, failed, file) = {
        let book = book.read(cx);
        (
            book.file_of(server_id).is_some(),
            book.downloading(server_id),
            book.download_failed(server_id),
            book.file_of(server_id).map(|path| path.to_owned()),
        )
    };
    let name = media
        .file_name
        .clone()
        .unwrap_or_else(|| cx.tr(kind.label()).to_string());
    let detail = [
        media.size.map(size),
        media.seconds.map(length),
        media
            .pages
            .map(|pages| format!("{pages} {}", cx.tr("pages"))),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");
    let icon = match kind {
        ContentKind::Photo => Icon::Camera,
        ContentKind::Video => Icon::Video,
        ContentKind::VoiceMessage | ContentKind::Audio => Icon::Mic,
        _ => Icon::File,
    };
    let state = State { here, busy, failed };
    match picture_ratio(post) {
        Some(ratio) => {
            // A downloaded photo shows itself, not its tiny preview; a
            // video shows its preview still, as in a chat bubble.
            let source: Option<ImageSource> = match (kind, &file) {
                (ContentKind::Photo, Some(file)) => Some(file.clone().into()),
                _ => picture.map(Into::into),
            };
            picture_tile(
                server_id, kind, ratio, source, icon, &detail, state, theme, cx,
            )
        }
        None => file_row(server_id, icon, &name, &detail, state, theme, cx),
    }
}

/// Where a post's file stands.
#[derive(Clone, Copy)]
struct State {
    here: bool,
    busy: bool,
    failed: bool,
}

/// A photo or video filling the card's width at its natural aspect,
/// height capped and crop-filled past the cap, as in a social feed:
/// a play or download disc over its middle, its length or size in a
/// capsule at its foot, and a small download or save disc in its top
/// corner while the pointer is over the post. No pill floats over it
/// the rest of the time.
#[expect(
    clippy::too_many_arguments,
    reason = "each is its own input to the tile's draw"
)]
fn picture_tile(
    server_id: u64,
    kind: ContentKind,
    ratio: f32,
    source: Option<ImageSource>,
    icon: Icon,
    detail: &str,
    state: State,
    theme: Theme,
    cx: &mut Context<ChannelFeed>,
) -> gpui::AnyElement {
    let video = kind == ContentKind::Video;
    let frame = div()
        .id(("post-media", server_id))
        .relative()
        .w_full()
        .aspect_ratio(ratio)
        .max_h(px(MAX_HEIGHT))
        .rounded_lg()
        .overflow_hidden()
        .bg(rgb(theme.deep))
        .cursor_pointer()
        .hover(|frame| frame.opacity(0.92))
        .active(|frame| frame.opacity(0.8))
        .on_click(cx.listener(move |feed, _, _, cx| {
            feed.open_viewer(server_id, cx);
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |feed, event: &gpui::MouseDownEvent, _, cx| {
                cx.stop_propagation();
                feed.open_post_menu(server_id, event.position, cx);
            }),
        );
    let frame = match source {
        Some(source) => frame.child(
            // The frame's shape given outright, from the media's
            // dimensions, and the image crop-filling it: left to
            // itself, an image sized in relative units takes the
            // thumbnail's own shape and the frame collapses around
            // it, which is the thin strip at the bottom of a tall
            // empty post this replaces.
            pictures(PictureSize::Inline).size_full().child(
                img(source)
                    .id(SharedString::from(format!("post-picture-{server_id}")))
                    .size_full()
                    .rounded_lg()
                    .object_fit(ObjectFit::Cover),
            ),
        ),
        // No preview came with it: what it is, in a frame the size the
        // picture will take, rather than an empty hole.
        None => frame.child(
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    svg()
                        .path(icon.path())
                        .size(px(36.0))
                        .text_color(rgb(theme.muted)),
                ),
        ),
    };
    frame
        .children(centre(video, detail, state, theme, cx))
        .when(!detail.is_empty() && (video || !state.here), |frame| {
            frame.child(
                capsule(theme)
                    .absolute()
                    .left(px(8.0))
                    .bottom(px(8.0))
                    .child(detail.to_owned()),
            )
        })
        .children(corner_disc(server_id, state, theme, cx))
        .into_any_element()
}

/// What sits over a picture's middle: a play disc for a video that is
/// here, a download badge for one that is not, and the download's
/// standing while it runs or after it failed.
fn centre(
    video: bool,
    detail: &str,
    state: State,
    theme: Theme,
    cx: &mut Context<ChannelFeed>,
) -> Option<gpui::Div> {
    let badge = if state.busy {
        capsule(theme).h(px(28.0)).child(cx.tr("Loading…"))
    } else if state.failed {
        capsule(theme)
            .h(px(28.0))
            .child(cx.tr("Download failed — tap to retry"))
    } else if !state.here {
        // The download a press starts, with the file's size, as on a
        // chat photo whose link expired.
        capsule(theme)
            .h(px(32.0))
            .px_3()
            .gap_1p5()
            .text_size(px(13.0))
            .child(
                svg()
                    .path(Icon::Download.path())
                    .size(px(16.0))
                    .text_color(rgb(theme.text)),
            )
            .when(!detail.is_empty(), |badge| badge.child(detail.to_owned()))
    } else if video {
        div()
            .size(px(54.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(theme.scrim)
            .map(|disc| theme.glass(disc))
            .text_color(rgb(theme.text))
            .child(svg().path(Icon::Play.path()).size(px(24.0)))
    } else {
        return None;
    };
    Some(
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .child(badge),
    )
}

/// A small capsule of dark glass over a picture's foot: its length or
/// size, readable on any picture, as in a chat bubble.
fn capsule(theme: Theme) -> gpui::Div {
    div()
        .h(px(22.0))
        .px(px(8.0))
        .flex()
        .items_center()
        .gap_1()
        .rounded_full()
        .bg(theme.scrim)
        .map(|capsule| theme.glass_low(capsule))
        .text_size(px(11.5))
        .text_color(rgb(theme.text))
}

/// The small disc in a picture's top corner, shown while the pointer
/// is over the post: Download while the file is not here, Save as
/// once it is, as in a chat bubble. Nothing while it downloads; the
/// badge over the middle says so.
fn corner_disc(
    server_id: u64,
    state: State,
    theme: Theme,
    cx: &mut Context<ChannelFeed>,
) -> Option<gpui::Stateful<gpui::Div>> {
    if state.busy {
        return None;
    }
    let here = state.here;
    Some(
        div()
            .id(("post-media-download", server_id))
            .absolute()
            .right(px(8.0))
            .top(px(8.0))
            .size(px(28.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(theme.scrim)
            .map(|disc| theme.glass_low(disc))
            .cursor_pointer()
            .invisible()
            .group_hover("post", Styled::visible)
            .hover(|disc| disc.bg(rgb(theme.raised)))
            .tooltip(Tooltip::text(cx.tr(if here {
                "Save as…"
            } else {
                "Download"
            })))
            .on_click(cx.listener(move |feed, _, _, cx| {
                // The tile under it would open on the same click.
                cx.stop_propagation();
                if here {
                    feed.save_media_as(server_id, cx);
                } else {
                    feed.book.update(cx, |book, cx| {
                        book.download(server_id, Then::Keep, cx);
                    });
                }
            }))
            .child(
                svg()
                    .path(if here { Icon::Archive } else { Icon::Download }.path())
                    .size(px(15.0))
                    .text_color(rgb(theme.text)),
            ),
    )
}

/// An attachment that is not a picture: one compact row saying what
/// it is, with its download or save disc at its end.
fn file_row(
    server_id: u64,
    icon: Icon,
    name: &str,
    detail: &str,
    state: State,
    theme: Theme,
    cx: &mut Context<ChannelFeed>,
) -> gpui::AnyElement {
    let standing = if state.busy {
        cx.tr("Loading…").to_string()
    } else if state.failed {
        cx.tr("Download failed — tap to retry").to_string()
    } else {
        detail.to_owned()
    };
    div()
        .id(("post-media", server_id))
        .w_full()
        .h(px(64.0))
        .flex()
        .items_center()
        .gap_3()
        .px_3()
        .rounded_lg()
        .bg(rgb(theme.deep))
        .cursor_pointer()
        .hover(|row| row.opacity(0.92))
        .on_click(cx.listener(move |feed, _, _, cx| {
            feed.book
                .update(cx, |book, cx| book.download(server_id, Then::Open, cx));
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |feed, event: &gpui::MouseDownEvent, _, cx| {
                cx.stop_propagation();
                feed.open_post_menu(server_id, event.position, cx);
            }),
        )
        .child(
            div()
                .size(px(40.0))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(rgb(theme.raised))
                .child(
                    svg()
                        .path(icon.path())
                        .size(px(19.0))
                        .text_color(rgb(theme.muted)),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(div().truncate().text_size(px(13.5)).child(name.to_owned()))
                .when(!standing.is_empty(), |column| {
                    column.child(
                        div()
                            .truncate()
                            .text_size(px(12.0))
                            .text_color(rgb(theme.muted))
                            .child(standing),
                    )
                }),
        )
        .when(!state.busy, |row| {
            let here = state.here;
            row.child(
                div()
                    .id(("post-media-download", server_id))
                    .size(px(32.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(rgb(theme.raised))
                    .cursor_pointer()
                    .hover(|disc| disc.bg(theme.hover))
                    .tooltip(Tooltip::text(cx.tr(if here {
                        "Save as…"
                    } else {
                        "Download"
                    })))
                    .on_click(cx.listener(move |feed, _, _, cx| {
                        cx.stop_propagation();
                        if here {
                            feed.save_media_as(server_id, cx);
                        } else {
                            feed.book.update(cx, |book, cx| {
                                book.download(server_id, Then::Keep, cx);
                            });
                        }
                    }))
                    .child(
                        svg()
                            .path(if here { Icon::Archive } else { Icon::Download }.path())
                            .size(px(16.0))
                            .text_color(rgb(theme.text)),
                    ),
            )
        })
        .into_any_element()
}

/// An album's pictures as one grid (fix461), as the phone shows
/// them: two side by side, three with the first large, four or
/// more in two rows of two, the fourth tile counting the rest
/// (`+16` over 19 pictures). A press on a tile opens that picture
/// in the viewer, which walks the album from there; the pill over
/// the grid downloads every picture not here yet, saying how many
/// and how much they weigh, and once all are here it says the
/// album's whole count and size instead.
pub(crate) fn album_tile(
    book: &Entity<ChannelBook>,
    members: &[&Post],
    total: usize,
    pictures: &std::collections::HashMap<u64, Arc<Image>>,
    theme: Theme,
    cx: &mut Context<ChannelFeed>,
) -> gpui::AnyElement {
    if members.is_empty() {
        // The parent is here, its pictures in an earlier page:
        // say how many the album holds, never "deleted".
        return div()
            .w_full()
            .aspect_ratio(4.0 / 3.0)
            .max_h(px(MAX_HEIGHT))
            .rounded_lg()
            .bg(rgb(theme.deep))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_1()
            .child(
                svg()
                    .path(Icon::Camera.path())
                    .size(px(36.0))
                    .text_color(rgb(theme.muted)),
            )
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(rgb(theme.muted))
                    .child(natizap_ui::fill(
                        cx.tr("{count} photos"),
                        &[("count", &total.to_string())],
                    )),
            )
            .into_any_element();
    }
    if members.len() == 1 && total <= 1 {
        let post = members[0];
        return tile(
            book,
            post,
            pictures.get(&post.server_id).cloned(),
            theme,
            cx,
        );
    }
    let shown = members.len().min(4);
    let tiles: Vec<gpui::AnyElement> = members[..shown]
        .iter()
        .enumerate()
        .map(|(place, post)| {
            album_picture(
                book,
                post,
                pictures.get(&post.server_id).cloned(),
                (place == 3).then(|| crate::album::overlay(total)).flatten(),
                theme,
                cx,
            )
        })
        .collect();
    let mut tiles = tiles.into_iter();
    let grid = match shown {
        1 => div()
            .w_full()
            .aspect_ratio(4.0 / 3.0)
            .flex()
            .children(tiles),
        2 => div()
            .w_full()
            .aspect_ratio(2.0)
            .flex()
            .gap_0p5()
            .children(tiles),
        3 => {
            let first = tiles.next();
            div()
                .w_full()
                .aspect_ratio(4.0 / 3.0)
                .flex()
                .gap_0p5()
                .children(first.map(|tile| div().w(gpui::relative(0.666)).h_full().flex().child(tile)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .children(tiles),
                )
        }
        _ => {
            let (mut top, mut bottom) = (Vec::new(), Vec::new());
            for (place, tile) in tiles.enumerate() {
                if place < 2 {
                    top.push(tile);
                } else {
                    bottom.push(tile);
                }
            }
            div()
                .w_full()
                .aspect_ratio(4.0 / 3.0)
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .gap_0p5()
                        .children(top),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .gap_0p5()
                        .children(bottom),
                )
        }
    };
    div()
        .relative()
        .w_full()
        .rounded_lg()
        .overflow_hidden()
        .bg(rgb(theme.deep))
        .child(grid)
        .child(album_pill(book, members, total, theme, cx))
        .into_any_element()
}

/// One picture of an album grid: crop-filled, a play disc on a
/// video, the `+N` count over the fourth tile when the album
/// holds more than the grid shows.
fn album_picture(
    book: &Entity<ChannelBook>,
    post: &Post,
    picture: Option<Arc<Image>>,
    more: Option<usize>,
    theme: Theme,
    cx: &mut Context<ChannelFeed>,
) -> gpui::AnyElement {
    let server_id = post.server_id;
    let kind = post.kind.unwrap_or(ContentKind::Photo);
    let file = book
        .read(cx)
        .file_of(server_id)
        .map(|path| path.to_owned());
    let source: Option<ImageSource> = match (kind, &file) {
        (ContentKind::Photo, Some(file)) => Some(file.clone().into()),
        _ => picture.map(Into::into),
    };
    let icon = if kind == ContentKind::Video {
        Icon::Video
    } else {
        Icon::Camera
    };
    div()
        .id(("album-tile", server_id))
        .relative()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .h_full()
        .overflow_hidden()
        .bg(rgb(theme.deep))
        .cursor_pointer()
        .hover(|tile| tile.opacity(0.92))
        .active(|tile| tile.opacity(0.8))
        .on_click(cx.listener(move |feed, _, _, cx| {
            feed.open_viewer(server_id, cx);
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |feed, event: &gpui::MouseDownEvent, _, cx| {
                cx.stop_propagation();
                feed.open_post_menu(server_id, event.position, cx);
            }),
        )
        .child(match source {
            Some(source) => pictures(PictureSize::Inline)
                .size_full()
                .child(
                    img(source)
                        .id(SharedString::from(format!("album-picture-{server_id}")))
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                )
                .into_any_element(),
            None => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    svg()
                        .path(icon.path())
                        .size(px(28.0))
                        .text_color(rgb(theme.muted)),
                )
                .into_any_element(),
        })
        .when(kind == ContentKind::Video && more.is_none(), |tile| {
            tile.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .size(px(40.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(theme.scrim)
                            .map(|disc| theme.glass(disc))
                            .text_color(rgb(theme.text))
                            .child(svg().path(Icon::Play.path()).size(px(18.0))),
                    ),
            )
        })
        .children(more.map(|more| {
            div()
                .absolute()
                .inset_0()
                .bg(theme.scrim)
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(26.0))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(rgb(theme.text))
                .child(format!("+{more}"))
        }))
        .into_any_element()
}

/// The pill over an album grid: while pictures are missing, the
/// download for all of them, with the remaining count and their
/// total size; while they download, that they are loading; once
/// every picture here is downloaded, the album's count and size
/// in a capsule at its foot, as a single picture's size sits.
fn album_pill(
    book: &Entity<ChannelBook>,
    members: &[&Post],
    total: usize,
    theme: Theme,
    cx: &mut Context<ChannelFeed>,
) -> gpui::AnyElement {
    let (missing, busy, failed, missing_size, whole_size) = {
        let book = book.read(cx);
        let mut missing: Vec<u64> = Vec::new();
        let (mut busy, mut failed) = (false, false);
        let (mut missing_size, mut whole_size) = (Some(0u64), Some(0u64));
        for post in members {
            let bytes = post.media.as_ref().and_then(|media| media.size);
            whole_size = match (whole_size, bytes) {
                (Some(sum), Some(bytes)) => Some(sum + bytes),
                _ => None,
            };
            if book.file_of(post.server_id).is_none() {
                missing.push(post.server_id);
                busy |= book.downloading(post.server_id);
                failed |= book.download_failed(post.server_id);
                missing_size = match (missing_size, bytes) {
                    (Some(sum), Some(bytes)) => Some(sum + bytes),
                    _ => None,
                };
            }
        }
        (missing, busy, failed, missing_size, whole_size)
    };
    if missing.is_empty() {
        let detail = match whole_size {
            Some(bytes) => format!("{total} · {}", size(bytes)),
            None => total.to_string(),
        };
        return capsule(theme)
            .absolute()
            .left(px(8.0))
            .bottom(px(8.0))
            .child(detail)
            .into_any_element();
    }
    let label = if busy {
        cx.tr("Loading…").to_string()
    } else if failed {
        cx.tr("Download failed — tap to retry").to_string()
    } else {
        match missing_size {
            Some(bytes) => format!("{} · {}", missing.len(), size(bytes)),
            None => missing.len().to_string(),
        }
    };
    let tooltip = natizap_ui::fill(
        cx.tr("Download all ({count} remaining) to download folder"),
        &[("count", &missing.len().to_string())],
    );
    // A strip at the grid's foot, not a sheet over it: the tiles
    // above it still take their presses.
    div()
        .absolute()
        .left_0()
        .right_0()
        .bottom(px(12.0))
        .flex()
        .justify_center()
        .child(
            capsule(theme)
                .id(("album-download", members[0].server_id))
                .h(px(32.0))
                .px_3()
                .gap_1p5()
                .text_size(px(13.0))
                .cursor_pointer()
                .hover(|pill| pill.opacity(0.9))
                .tooltip(Tooltip::text(tooltip))
                .on_click(cx.listener(move |feed, _, _, cx| {
                    // The tile under it would open on the same click.
                    cx.stop_propagation();
                    let missing = missing.clone();
                    feed.book.update(cx, |book, cx| {
                        for server_id in missing {
                            book.download(server_id, Then::Keep, cx);
                        }
                    });
                }))
                .child(
                    svg()
                        .path(Icon::Download.path())
                        .size(px(16.0))
                        .text_color(rgb(theme.text)),
                )
                .child(label),
        )
        .into_any_element()
}
