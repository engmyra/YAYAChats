//! Bubbles that are mostly a picture: photos and videos filling their
//! bubble, albums of them in a grid, and stickers with no bubble at all.

use gpui::prelude::*;
use gpui::{App, Corners, Div, Edges, FontWeight, Pixels, Stateful, WeakEntity, div, px, rgb, svg};
use natizap_ui::theme::{ActiveTheme as _, DISPLAY_FONT, Theme};
use natizap_ui::{Icon, Tooltip, Tr as _};

use super::mosaic::{self, Tile};
use super::{
    Attachments, BUBBLE_CORNER, SHARP_CORNER, author, forwarded, frame, is_rtl, jump_to_quoted,
};
use crate::items::{Body, Bubble, MediaView, Text};
use crate::log::Download;
use crate::media_view::{
    CAPSULE_INSET, PICTURE_CORNER, capsule, gone_badge, render_album_media, render_media,
    render_media_animate,
};
use crate::rich_text::{TextFocus, rich_text};
use crate::selection::selectable;
use crate::view::ConversationView;
use crate::voice::VoiceState;

/// A sticker, as the phone shows it: no bubble, just the sticker, with
/// its author's name above it in groups and its time on a capsule over
/// its corner.
pub(super) fn sticker_bubble(
    bubble: &Bubble,
    media: &MediaView,
    meta: Div,
    view: &WeakEntity<ConversationView>,
    downloading: Option<Download>,
    gone: bool,
    sound: Option<&VoiceState>,
    theme: Theme,
    cx: &App,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .when(bubble.from_me, Styled::items_end)
        .children(author(bubble, view, theme, cx).map(Styled::px_1))
        .children(forwarded(bubble, theme, cx).map(Styled::px_1))
        .children(
            bubble
                .quote
                .as_ref()
                .map(|quote| jump_to_quoted(quote, view, theme, cx)),
        )
        .child(
            div()
                .relative()
                .child(render_media_animate(
                    media,
                    view,
                    downloading,
                    gone,
                    Corners::all(px(PICTURE_CORNER)),
                    theme,
                    cx,
                    // Still until its sound runs, then animation
                    // and sound together (fix328, now wired).
                    sound.is_some_and(|sound| sound.playing || sound.loading),
                ))
                .children(sound_badge(media, view, sound, theme, cx))
                .child(
                    time_capsule(meta, theme)
                        .bottom(px(CAPSULE_INSET))
                        .right(px(CAPSULE_INSET)),
                ),
        )
}

/// A sticker's speaker badge, over its corner away from the time, when
/// the sticker carries a sound: a click plays or pauses it, and while
/// it plays the badge fills with the accent and shows pause. Nothing
/// for a sticker without a sound, or a video note sharing this shape.
fn sound_badge(
    media: &MediaView,
    view: &WeakEntity<ConversationView>,
    sound: Option<&VoiceState>,
    theme: Theme,
    cx: &App,
) -> Option<Stateful<Div>> {
    let carried = media.fetch.media.sound.as_deref();
    if carried.is_none() && media.sound_file.is_none() {
        return None;
    }
    let playing = sound.is_some_and(|sound| sound.playing);
    let loading = sound.is_some_and(|sound| sound.loading);
    let icon = if loading {
        Icon::Clock
    } else if playing {
        Icon::Pause
    } else if sound.is_some() {
        Icon::Play
    } else {
        Icon::Volume
    };
    let (view, media) = (view.clone(), media.clone());
    Some(
        capsule(theme)
            .id("sticker-sound")
            .absolute()
            .top(px(CAPSULE_INSET))
            .left(px(CAPSULE_INSET))
            .h(px(28.0))
            .px(px(9.0))
            .cursor_pointer()
            .when(playing, |badge| {
                badge
                    .bg(rgb(theme.accent))
                    .text_color(rgb(theme.accent_ink))
            })
            .hover(|badge| badge.opacity(0.88))
            .tooltip(Tooltip::text(cx.tr(if playing {
                "Pause sticker sound"
            } else {
                "Play sticker sound"
            })))
            .on_click(move |_, _, cx| {
                // The sticker under it would play or open on the same
                // click, toggling twice.
                cx.stop_propagation();
                let _ = view.update(cx, |view, cx| view.toggle_sticker_sound(&media, cx));
            })
            .child(
                svg()
                    .path(icon.path())
                    .size(px(15.0))
                    .text_color(rgb(if playing {
                        theme.accent_ink
                    } else {
                        theme.text
                    })),
            )
            .children(
                carried
                    .and_then(|carried| carried.seconds)
                    .filter(|seconds| *seconds > 0)
                    .map(|seconds| format!("{}:{:02}", seconds / 60, seconds % 60)),
            ),
    )
}

/// The time over a picture: a small capsule of dark glass, readable on
/// any picture.
fn time_capsule(meta: Div, theme: Theme) -> Div {
    capsule(theme)
        .absolute()
        .child(meta.text_color(rgb(theme.text)))
}

/// How round a bubble's corners are inside its rim, where a picture
/// filling it meets them.
const INNER_CORNER: f32 = BUBBLE_CORNER - 1.0;

/// A photo or video filling its bubble to the rim: the time sits on the
/// picture, or beside the caption if any.
pub(super) fn picture_bubble(
    bubble: &Bubble,
    media: &MediaView,
    meta: Div,
    view: &WeakEntity<ConversationView>,
    focus: &TextFocus,
    downloading: Option<Download>,
    gone: bool,
    cx: &App,
) -> Div {
    let theme = *cx.theme();
    let fill = Fill::of(bubble);
    // A small button in the corner away from the time, shown while
    // the pointer is over the bubble: Download while the picture is
    // not here, Save as once it is, copying the file already on
    // disk (in the download folder or natizap's own) without
    // fetching it again. While it downloads the ring over the
    // picture shows the progress and stops it instead.
    // A gone file has nothing to offer: no download button and no save
    // one, only the badge over it saying its media is gone.
    let button = (downloading.is_none() && !gone && !media.fetch.view_once).then(|| {
        let (view, media) = (view.clone(), media.clone());
        let here = on_disk(&media);
        download_disc(theme, if here { Icon::Archive } else { Icon::Download })
            .id(if here { "media-save" } else { "media-download" })
            .tooltip(Tooltip::text(cx.tr(if here {
                "Save as…"
            } else {
                "Download"
            })))
            .on_mouse_down(gpui::MouseButton::Left, |event, _, cx| {
                if event.click_count >= 2 {
                    cx.stop_propagation();
                }
            })
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                let _ = view.update(cx, |view, cx| {
                    if here {
                        ConversationView::save_media_as(&media, cx);
                    } else {
                        view.download_media(&media, cx);
                    }
                });
            })
    });
    let picture = div()
        .relative()
        .child(render_media(
            media,
            view,
            downloading,
            gone,
            fill.corners(Edges::all(true)),
            theme,
            cx,
        ))
        .children(button);
    framed(bubble, picture, media.size.0, meta, view, focus, cx)
}

/// Photos and videos sent together, as the phone shows them: a mosaic
/// shaped by how many there are, the last picture saying how many more
/// there are. Each opens its own picture in the carousel, which goes on to
/// the others.
pub(super) fn album_bubble(
    bubble: &Bubble,
    first: &MediaView,
    meta: Div,
    view: &WeakEntity<ConversationView>,
    focus: &TextFocus,
    shown: &Attachments,
    cx: &App,
) -> Div {
    let theme = shown.theme;
    let fill = Fill::of(bubble);
    let pictures: Vec<&MediaView> = std::iter::once(first).chain(&bubble.album).collect();
    let more = pictures.len().saturating_sub(mosaic::SHOWN);
    let (height, tiles) = mosaic::mosaic(pictures.len());
    let last = tiles.len() - 1;
    let tile = |index: usize, place: Tile, media: &MediaView| {
        let cut = MediaView {
            size: (place.width, place.height),
            ..media.clone()
        };
        // Only the album's own corners follow the bubble's.
        let corners = fill.corners(Edges {
            top: place.top(),
            right: place.right(),
            bottom: place.bottom(height),
            left: place.left(),
        });
        div()
            .id(("album-tile", index))
            .absolute()
            .left(px(place.x))
            .top(px(place.y))
            .w(px(place.width))
            .h(px(place.height))
            .child(render_album_media(
                &cut,
                view,
                shown.download(media),
                shown.is_gone(media),
                corners,
                theme,
                cx,
            ))
            .when(index == last && more > 0, |tile| {
                // Over the picture, which still takes the click.
                tile.child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded_tl(corners.top_left)
                        .rounded_tr(corners.top_right)
                        .rounded_bl(corners.bottom_left)
                        .rounded_br(corners.bottom_right)
                        .bg(theme.scrim)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(26.0))
                        .font_family(DISPLAY_FONT)
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme.text))
                        .child(format!("+{more}")),
                )
            })
    };
    // What is not here yet, and how far what is downloading got:
    // compact glass pills in the corner away from the time, shown
    // while the pointer is over the bubble (and while a download
    // runs, for its progress). Download all shows only while a
    // picture is missing, saying how many remain, and fetches them
    // into the download folder; Save all to… shows only for the
    // pictures already downloaded, copying those into a folder the
    // user picks. Once every picture is here, only Save all to…
    // remains.
    // Gone pictures count for neither pill: Download all cannot
    // fetch them again, and Save all has no file of theirs to copy.
    // Save all shows only while at least one picture is downloaded
    // (`here`), so an album with nothing saveable shows no save
    // icon at all; a partly downloaded album keeps it for the
    // pictures that did arrive.
    let gone = pictures.iter().filter(|media| shown.is_gone(media)).count();
    let remaining = pictures
        .iter()
        .filter(|media| !on_disk(media) && !shown.is_gone(media))
        .count();
    let here = pictures.iter().filter(|media| on_disk(media)).count();
    // Percent only while every downloading picture's size is known;
    // an unknown size falls back to the remaining count rather than
    // inflating the percent with bytes against no size.
    let downloading: Vec<Download> = pictures
        .iter()
        .filter_map(|media| shown.download(media))
        .collect();
    let percent = Download::album_percent(downloading.iter().copied());
    let pills = div()
        .absolute()
        .top(px(CAPSULE_INSET))
        .right(px(CAPSULE_INSET))
        .flex()
        .gap_1()
        .when(remaining > 0, |pills| {
            pills.child(album_pill(
                "album-download-all",
                Icon::Download,
                match percent {
                    Some(percent) => format!("{percent}%"),
                    None => remaining.to_string(),
                },
                natizap_ui::fill(
                    cx.tr("Download all ({count} remaining) to download folder"),
                    &[("count", &remaining.to_string())],
                ),
                !downloading.is_empty(),
                true,
                bubble,
                view,
                theme,
            ))
        })
        .when(here > 0, |pills| {
            pills.child(album_pill(
                "album-save-all",
                Icon::Archive,
                here.to_string(),
                natizap_ui::fill(
                    cx.tr("Save all ({count} downloaded) to…"),
                    &[("count", &here.to_string())],
                ),
                false,
                false,
                bubble,
                view,
                theme,
            ))
        });
    let mosaic_div = div()
        .relative()
        .w(px(mosaic::WIDTH))
        .max_w_full()
        .h(px(height))
        .children(
            tiles
                .iter()
                .zip(&pictures)
                .enumerate()
                .map(|(index, (place, media))| tile(index, *place, media)),
        )
        .child(pills);
    // One gone badge for the whole album, in the flow under the
    // mosaic and above the caption `framed` adds, so the three
    // never overlap: per-tile badges spilled out of the
    // fixed-height mosaic onto the caption text.
    let album = div()
        .relative()
        .flex()
        .flex_col()
        .w(px(mosaic::WIDTH))
        .max_w_full()
        .child(mosaic_div)
        .when(gone > 0, |album| {
            album.child(
                div()
                    .flex()
                    .px(px(12.0))
                    .pt(px(6.0))
                    .child(gone_badge(gone, theme, cx)),
            )
        });
    framed(bubble, album, mosaic::WIDTH, meta, view, focus, cx)
}

/// One of an album's corner pills: Download all for what remains,
/// or Save all to… for what is already downloaded. Shown on hover,
/// or always while a download runs and it carries the progress.
#[expect(
    clippy::too_many_arguments,
    reason = "a pill is its id, icon, label, tooltip and action"
)]
fn album_pill(
    id: &'static str,
    icon: Icon,
    label: String,
    tooltip: String,
    always: bool,
    download: bool,
    bubble: &Bubble,
    view: &WeakEntity<ConversationView>,
    theme: Theme,
) -> Stateful<Div> {
    let (view, bubble) = (view.clone(), bubble.clone());
    div()
        .id(id)
        .h(px(DOWNLOAD_DISC))
        .px(px(9.0))
        .flex()
        .items_center()
        .gap_1()
        .rounded_full()
        .bg(theme.scrim)
        .map(|pill| theme.glass_low(pill))
        .cursor_pointer()
        .when(!always, |pill| {
            pill.invisible().group_hover("bubble", Styled::visible)
        })
        .hover(|pill| pill.bg(rgb(theme.raised)))
        .tooltip(Tooltip::text(tooltip))
        .on_mouse_down(gpui::MouseButton::Left, |event, _, cx| {
            if event.click_count >= 2 {
                cx.stop_propagation();
            }
        })
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            let _ = view.update(cx, |view, cx| {
                if download {
                    view.download_album(&bubble, cx);
                } else {
                    view.save_downloaded_album(&bubble, cx);
                }
            });
        })
        .child(
            svg()
                .path(icon.path())
                .size(px(15.0))
                .text_color(rgb(theme.text)),
        )
        .child(
            div()
                .text_size(px(12.5))
                .text_color(rgb(theme.text))
                .child(label),
        )
}

/// Which of a bubble's edges a picture filling it touches, and so which
/// of its corners follow the bubble's round ones.
#[derive(Clone, Copy)]
struct Fill {
    /// Nothing above the picture: no name, forward line or quote.
    top: bool,
    /// Nothing under it: no caption.
    bottom: bool,
    /// The corner pointing at the sender, sharp on a burst's first bubble.
    sharp: Option<Side>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Left,
    Right,
}

impl Fill {
    fn of(bubble: &Bubble) -> Self {
        let above =
            bubble.author.is_some() || bubble.forwarding.is_some() || bubble.quote.is_some();
        Self {
            top: !above,
            bottom: caption(bubble).is_none(),
            sharp: bubble.starts_burst.then_some(if bubble.from_me {
                Side::Right
            } else {
                Side::Left
            }),
        }
    }

    /// The corners of a picture reaching the bubble's sides `reach` names;
    /// a corner follows the bubble's only where both its sides reach it.
    fn corners(self, reach: Edges<bool>) -> Corners<Pixels> {
        let Edges {
            top,
            right,
            bottom,
            left,
        } = reach;
        let corner = |reaches: bool, side: Side, top: bool| {
            if !reaches {
                px(0.0)
            } else if top && self.sharp == Some(side) {
                px((SHARP_CORNER - 1.0).max(0.0))
            } else {
                px(INNER_CORNER)
            }
        };
        Corners {
            top_left: corner(self.top && top && left, Side::Left, true),
            top_right: corner(self.top && top && right, Side::Right, true),
            bottom_left: corner(self.bottom && bottom && left, Side::Left, false),
            bottom_right: corner(self.bottom && bottom && right, Side::Right, false),
        }
    }
}

/// The caption under a picture, if it has one.
fn caption(bubble: &Bubble) -> Option<&Text> {
    match &bubble.body {
        Body::Content {
            text: Some(text), ..
        } => Some(text),
        _ => None,
    }
}

/// `picture`, `width` wide, filling its bubble with the author, the quote
/// and the caption around it; the time sits on the picture, or beside the
/// caption.
fn framed(
    bubble: &Bubble,
    picture: Div,
    width: f32,
    meta: Div,
    view: &WeakEntity<ConversationView>,
    focus: &TextFocus,
    cx: &App,
) -> Div {
    let theme = *cx.theme();
    let (picture, caption) = match caption(bubble) {
        Some(text) => {
            let (shown, hits) = rich_text(&bubble.id, text, view, focus, theme);
            // As wide as the bubble, which is as wide as the picture, so
            // long captions wrap under it instead of spilling past it.
            let caption = div()
                .w_full()
                .px(px(10.0))
                .pt(px(6.0))
                .pb(px(5.0))
                .flex()
                .flex_wrap()
                .items_end()
                .gap_x_2()
                // A right-to-left caption runs right to left, with its
                // time on the left of the last line, as in a text bubble.
                .when(is_rtl(bubble), Styled::flex_row_reverse)
                // Text measures itself at its longest line; held to the
                // caption's width, it wraps there instead of running past
                // the bubble, and a short caption still leaves the time room
                // beside it.
                .child(div().max_w_full().min_w_0().child(shown))
                .child(
                    if is_rtl(bubble) {
                        meta.mr_auto()
                    } else {
                        meta.ml_auto()
                    }
                    .pb(px(1.0)),
                );
            let caption = if focus.choosing {
                caption
            } else {
                selectable(caption, hits, view)
            };
            (picture, Some(caption))
        }
        None => (
            picture.child(
                time_capsule(meta, theme)
                    .bottom(px(CAPSULE_INSET))
                    .right(px(CAPSULE_INSET)),
            ),
            None,
        ),
    };
    let above = div()
        .flex()
        .flex_col()
        .gap_1()
        .px(px(4.0))
        .pt(px(4.0))
        .pb(px(4.0))
        .children(author(bubble, view, theme, cx).map(|name| name.px(px(8.0)).pt(px(2.0))))
        .children(forwarded(bubble, theme, cx).map(|line| line.px(px(8.0))))
        .children(
            bubble
                .quote
                .as_ref()
                .map(|quote| jump_to_quoted(quote, view, theme, cx)),
        );
    // A width of its own, the picture's and the rim's, narrowing with the
    // window: a caption measured against anything wider wraps into more
    // lines than were laid out and spills out of the bubble.
    frame(bubble, theme)
        .w(px(width + 2.0))
        .max_w_full()
        .when(!Fill::of(bubble).top, |frame| frame.child(above))
        .child(picture)
        .children(caption)
}

/// Side of a picture's download button.
const DOWNLOAD_DISC: f32 = 28.0;

/// A small circular glass button for a picture's top corner, away
/// from its time and caption, shown while the pointer is over the
/// bubble: `icon` says whether it downloads or saves.
fn download_disc(theme: Theme, icon: Icon) -> Div {
    div()
        .absolute()
        .top(px(CAPSULE_INSET))
        .right(px(CAPSULE_INSET))
        .size(px(DOWNLOAD_DISC))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(theme.scrim)
        .map(|disc| theme.glass_low(disc))
        .cursor_pointer()
        .invisible()
        .group_hover("bubble", Styled::visible)
        .hover(|disc| disc.bg(rgb(theme.raised)))
        .child(
            svg()
                .path(icon.path())
                .size(px(15.0))
                .text_color(rgb(theme.text)),
        )
}

/// Whether `media`'s file is downloaded.
fn on_disk(media: &MediaView) -> bool {
    media.file.as_deref().is_some_and(std::path::Path::exists)
}
