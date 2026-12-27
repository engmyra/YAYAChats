//! How attachments look inside a bubble.

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Corners, Div, FontWeight, ImageSource, ObjectFit, Pixels, SharedString,
    Stateful, WeakEntity, div, img, px, rgb, svg,
};
use natizap_protocol::ContentKind;
use natizap_ui::theme::Theme;
use natizap_ui::{Icon, Tr as _, fill, progress};
use natizap_ui::{PictureSize, pictures};

use crate::gifs::InlineGif;
use crate::items::{MediaView, file_size};
use crate::log::Download;
use crate::round_video::{ring, video_note};
use crate::view::ConversationView;

mod document;

/// How round a picture's corners are when nothing else decides.
pub(crate) const PICTURE_CORNER: f32 = 11.0;

/// The attachment of a bubble: an image for photos and stickers, a preview
/// with a play button for videos, and a row for documents. Videos play over
/// the window and documents open in the system's app for them; voice notes
/// get their own player (`voice_view`). A picture is rounded by `corners`,
/// so it can fit the bubble it fills.
pub(crate) fn render_media(
    media: &MediaView,
    view: &WeakEntity<ConversationView>,
    downloading: Option<Download>,
    gone: bool,
    corners: Corners<Pixels>,
    theme: Theme,
    cx: &App,
) -> AnyElement {
    render_media_badge(
        media,
        view,
        downloading,
        gone,
        true,
        corners,
        theme,
        cx,
        false,
    )
}

pub(crate) fn render_media_animate(
    media: &MediaView,
    view: &WeakEntity<ConversationView>,
    downloading: Option<Download>,
    gone: bool,
    corners: Corners<Pixels>,
    theme: Theme,
    cx: &App,
    animate: bool,
) -> AnyElement {
    render_media_badge(
        media,
        view,
        downloading,
        gone,
        true,
        corners,
        theme,
        cx,
        animate,
    )
}

/// One tile of an album: as [`render_media`], but a gone tile carries
/// no badge of its own. Album tiles sit in a fixed-height mosaic, so
/// the in-flow badge under a tile spilled out of the mosaic and over
/// the caption below it; the album shows one badge under the whole
/// mosaic instead (see `album_bubble`).
pub(crate) fn render_album_media(
    media: &MediaView,
    view: &WeakEntity<ConversationView>,
    downloading: Option<Download>,
    gone: bool,
    corners: Corners<Pixels>,
    theme: Theme,
    cx: &App,
) -> AnyElement {
    render_media_badge(
        media,
        view,
        downloading,
        gone,
        false,
        corners,
        theme,
        cx,
        false,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "the attachment, its state, and whether it badges itself"
)]
fn render_media_badge(
    media: &MediaView,
    view: &WeakEntity<ConversationView>,
    downloading: Option<Download>,
    gone: bool,
    badge: bool,
    corners: Corners<Pixels>,
    theme: Theme,
    cx: &App,
    animate: bool,
) -> AnyElement {
    let shown = attachment(media, view, corners, theme, cx, !gone, animate);
    // A gone file offers no press at all: its media is gone from
    // WhatsApp's servers, so the badge says so instead of a download
    // that would fail the same way again.
    if gone && badge {
        // Under the attachment, never over it: centred on a document
        // card the badge hid the file's name and size.
        return div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(6.0))
            .child(shown)
            .child(gone_badge(1, theme, cx))
            .into_any_element();
    }
    let picture = matches!(
        media.fetch.kind,
        ContentKind::Photo | ContentKind::Video | ContentKind::Sticker
    ) && !media.fetch.media.round;
    match downloading {
        Some(download) if picture => div()
            .relative()
            .child(shown)
            .child(download_ring(media, download, view, theme, cx))
            .into_any_element(),
        // How far the download is, along the attachment's foot.
        Some(download) => div()
            .relative()
            .child(shown)
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .p_1p5()
                    .child(progress(download.fraction(), theme)),
            )
            .into_any_element(),
        None => shown,
    }
}

fn attachment(
    media: &MediaView,
    view: &WeakEntity<ConversationView>,
    corners: Corners<Pixels>,
    theme: Theme,
    cx: &App,
    press: bool,
    animate: bool,
) -> AnyElement {
    match media.fetch.kind {
        ContentKind::Photo => picture(media, corners, theme, animate)
            .id("media")
            .when(press, pressable)
            .when(press, |photo| photo.on_hover(hover_preload(media, view)))
            .when(press, |photo| {
                photo.on_click({
                    let (media, view) = (media.clone(), view.clone());
                    move |_, _, cx| {
                        let _ = view.update(cx, |view, cx| view.open_thumbnail(&media, cx));
                    }
                })
            })
            .into_any_element(),
        ContentKind::Sticker => sticker(media, view, theme, press, animate),
        // A round video note keeps its press: its own player draws it and
        // reads the file itself.
        ContentKind::Video if media.fetch.media.round => video_note(media, view, theme, cx),
        ContentKind::Video if media.fetch.media.gif => gif(media, view, corners, theme, cx, press),
        ContentKind::Video => video(media, view, corners, theme, press),
        _ => document::card(media, view, theme, cx, press),
    }
}

/// A video: its still with a play button and its length; a click opens
/// it large.
fn video(
    media: &MediaView,
    view: &WeakEntity<ConversationView>,
    corners: Corners<Pixels>,
    theme: Theme,
    press: bool,
) -> AnyElement {
    picture(media, corners, theme, false)
        .relative()
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(round_icon(Icon::Play, PLAY_DISC, theme)),
        )
        .children(media.detail.clone().map(|duration| {
            capsule(theme)
                .absolute()
                .bottom(px(CAPSULE_INSET))
                .left(px(CAPSULE_INSET))
                .child(
                    svg()
                        .path(Icon::Video.path())
                        .size(px(12.0))
                        .text_color(rgb(theme.text)),
                )
                .child(duration)
        }))
        .id("media")
        .when(press, pressable)
        .when(press, |still| still.on_hover(hover_preload(media, view)))
        .when(press, |still| still.on_click(open_thumbnail(media, view)))
        .into_any_element()
}

/// A GIF: playing once downloaded, silent and looping, as on the phone;
/// its still with a GIF button before. A click opens it large.
fn gif(
    media: &MediaView,
    view: &WeakEntity<ConversationView>,
    corners: Corners<Pixels>,
    theme: Theme,
    cx: &App,
    press: bool,
) -> AnyElement {
    let playing = media
        .file
        .clone()
        .filter(|file| file.exists())
        .zip(view.upgrade().map(|view| view.read(cx).gif_retired()));
    let waiting = playing.is_none();
    picture(media, corners, theme, false)
        .relative()
        .children(playing.map(|(file, retired)| {
            div().absolute().inset_0().child(
                InlineGif::new(
                    SharedString::from(format!("gif-{}", media.fetch.message_id)),
                    file,
                    retired,
                )
                .rounded(corners),
            )
        }))
        .when(waiting, |frame| {
            frame.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        disc(PLAY_DISC, theme)
                            .text_size(px(13.0))
                            .font_weight(FontWeight::BOLD)
                            .child("GIF"),
                    ),
            )
        })
        .when(!waiting, |frame| frame.child(gif_badge(theme)))
        .id("media")
        .when(press, pressable)
        .when(press, |frame| frame.on_hover(hover_preload(media, view)))
        .when(press, |frame| frame.on_click(open_thumbnail(media, view)))
        .into_any_element()
}

/// The small "GIF" label in a corner of a GIF.
pub(crate) fn gif_badge(theme: Theme) -> Div {
    capsule(theme)
        .absolute()
        .left(px(CAPSULE_INSET))
        .bottom(px(CAPSULE_INSET))
        .font_weight(FontWeight::BOLD)
        .child("GIF")
}

/// Side of the disc a download's ring goes round.
const RING_DISC: f32 = 58.0;
/// How tall a picture must be to say, under its ring, how much arrived.
const ROOM_FOR_AMOUNT: f32 = 150.0;

/// What a picture downloading shows over itself: a ring filling round a
/// button that stops it, and how much arrived of how much.
fn download_ring(
    media: &MediaView,
    download: Download,
    view: &WeakEntity<ConversationView>,
    theme: Theme,
    cx: &App,
) -> Div {
    let stop = {
        let (media, view) = (media.clone(), view.clone());
        move |_: &gpui::ClickEvent, _: &mut gpui::Window, cx: &mut App| {
            // The picture under it would open on the same click.
            cx.stop_propagation();
            let _ = view.update(cx, |view, cx| view.stop_download(&media, cx));
        }
    };
    let arrived = fill(
        cx.tr("{received} of {size}"),
        &[
            ("received", &file_size(download.received)),
            ("size", &file_size(download.size)),
        ],
    );
    div()
        .absolute()
        .inset_0()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2()
        .child(
            // Opaque, so the play button under it does not show through.
            disc(RING_DISC, theme)
                .id("stop-download")
                .relative()
                .bg(rgb(theme.deep))
                .cursor_pointer()
                .hover(|disc| disc.bg(rgb(theme.raised)))
                .on_mouse_down(gpui::MouseButton::Left, |event, _, cx| {
                    if event.click_count >= 2 {
                        cx.stop_propagation();
                    }
                })
                .on_click(stop)
                .child(ring(1.0, RING_DISC, theme.line))
                .child(ring(download.fraction(), RING_DISC, theme.accent))
                .child(
                    svg()
                        .path(Icon::Close.path())
                        .size(px(18.0))
                        .text_color(rgb(theme.text)),
                ),
        )
        // A small tile of an album has room for the ring alone.
        .when(media.size.1 >= ROOM_FOR_AMOUNT, |shown| {
            shown.child(capsule(theme).child(arrived))
        })
}

/// Side of the disc a video's or GIF's play button sits on.
const PLAY_DISC: f32 = 54.0;
/// How far a capsule sits from a picture's corner.
pub(crate) const CAPSULE_INSET: f32 = 8.0;

/// A small capsule of dark glass laid over a picture: its time, a video's
/// length, the GIF label.
pub(crate) fn capsule(theme: Theme) -> Div {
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

/// A disc of dark glass `side` wide, readable on any picture.
fn disc(side: f32, theme: Theme) -> Div {
    div()
        .size(px(side))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(theme.scrim)
        .map(|disc| theme.glass(disc))
        .text_color(rgb(theme.text))
}

/// The downloaded image, else a video's still, else the inline preview,
/// else an empty frame. A video's file is not an image, so it never shows.
fn picture(media: &MediaView, corners: Corners<Pixels>, theme: Theme, animate: bool) -> Div {
    let (width, height) = media.size;
    let is_image = matches!(media.fetch.kind, ContentKind::Photo | ContentKind::Sticker);
    let source: Option<ImageSource> = match (&media.file, &media.preview) {
        (Some(file), _) if is_image && file.exists() => Some(file.clone().into()),
        _ if media.poster.is_some() => media.poster.clone().map(Into::into),
        (_, Some(preview)) => Some(preview.clone().into()),
        _ => None,
    };
    // Its own size when the chat has room, narrower in a narrow window,
    // keeping its shape either way.
    div()
        .w(px(width))
        .max_w_full()
        .aspect_ratio(width / height)
        .map(|frame| round(frame, corners))
        .overflow_hidden()
        .relative()
        .when(
            media.fetch.kind != ContentKind::Sticker || source.is_none(),
            |frame| frame.bg(rgb(theme.deep)),
        )
        // Nothing to show yet, such as a photo still downloading that came
        // without a preview: what it is, rather than an empty frame. Videos
        // show their play button there already.
        .when(
            source.is_none() && media.fetch.kind == ContentKind::Photo,
            |frame| {
                frame.flex().items_center().justify_center().child(
                    svg()
                        .path(Icon::Camera.path())
                        .size(px(32.0))
                        .text_color(rgb(theme.muted)),
                )
            },
        )
        .children(
            (is_image && !on_disk(media) && media.fetch.media.link_expired())
                .then(|| download_badge(media, theme)),
        )
        .children(source.map(|source| {
            let (fit, size) = if media.fetch.kind == ContentKind::Sticker {
                (ObjectFit::Contain, PictureSize::Sticker)
            } else {
                (ObjectFit::Cover, PictureSize::Inline)
            };
            // Rounded on the image itself: the frame's overflow clips to
            // its rectangle, not its rounded corners.
            // The frame's shape, given outright: left to itself, an image
            // sized in relative units takes the picture's own shape.
            // Named, so an animated sticker or GIF remembers which frame it
            // is on from one draw to the next and plays.
            let image = img(source)
                .size_full()
                .aspect_ratio(width / height)
                .map(|image| round(image, corners))
                .object_fit(fit);
            // Named only while it may play: an unnamed image holds its
            // first frame, which is how a sticker stays still until its
            // sound runs. The name makes it a Stateful, so the two arms
            // meet as AnyElement.
            let image: AnyElement = if animate || media.fetch.kind != ContentKind::Sticker {
                image
                    .id(SharedString::from(format!(
                        "picture-{}",
                        media.fetch.message_id
                    )))
                    .into_any_element()
            } else {
                image.into_any_element()
            };
            pictures(size).size_full().child(image)
        }))
}

/// `element` rounded by `corners`, one by one.
fn round<E: Styled>(element: E, corners: Corners<Pixels>) -> E {
    element
        .rounded_tl(corners.top_left)
        .rounded_tr(corners.top_right)
        .rounded_bl(corners.bottom_left)
        .rounded_br(corners.bottom_right)
}

fn round_icon(icon: Icon, size: f32, theme: Theme) -> Div {
    disc(size, theme).child(
        svg()
            .path(icon.path())
            .size(px(size * 0.45))
            .text_color(rgb(theme.text)),
    )
}

/// Hovering a thumbnail decodes what its click would open, so
/// the viewer shows it sharp at once instead of after a decode
/// wait. Leaving does nothing: the cache keeps only the last
/// two undrawn preloads and lets them go when idle.
fn hover_preload(
    media: &MediaView,
    view: &WeakEntity<ConversationView>,
) -> impl Fn(&bool, &mut gpui::Window, &mut App) + 'static {
    let (media, view) = (media.clone(), view.clone());
    move |hovered, _, cx| {
        if *hovered {
            let _ = view.update(cx, |view, cx| view.preload_thumbnail(&media, cx));
        }
    }
}

fn open(
    media: &MediaView,
    view: &WeakEntity<ConversationView>,
) -> impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut App) + 'static {
    let (media, view) = (media.clone(), view.clone());
    move |_, _, cx| {
        // The view is gone only while the window closes.
        let _ = view.update(cx, |view, cx| view.open_media(&media, cx));
    }
}

/// A video or GIF thumbnail's click: opens it, unless a second click
/// makes it a double-click reply.
fn open_thumbnail(
    media: &MediaView,
    view: &WeakEntity<ConversationView>,
) -> impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut App) + 'static {
    let (media, view) = (media.clone(), view.clone());
    move |_, _, cx| {
        let _ = view.update(cx, |view, cx| view.open_thumbnail(&media, cx));
    }
}

/// `media` showing it can be clicked: the hand, lit on hover, dimmed while
/// pressed.
fn pressable(media: Stateful<Div>) -> Stateful<Div> {
    media
        .cursor_pointer()
        .hover(|media| media.opacity(0.88))
        .active(|media| media.opacity(0.75))
}

/// A sticker: a click shows it large, downloading it first if it is not
/// here yet, as on the phone.
fn sticker(
    media: &MediaView,
    view: &WeakEntity<ConversationView>,
    theme: Theme,
    press: bool,
    animate: bool,
) -> AnyElement {
    let (media, view) = (media.clone(), view.clone());
    picture(&media, Corners::all(px(PICTURE_CORNER)), theme, animate)
        .id("media")
        .when(press, pressable)
        .when(press, |shown| shown.on_hover(hover_preload(&media, &view)))
        .when(press, move |shown| {
            shown.on_click(move |_, _, cx| {
                let _ = view.update(cx, |view, cx| view.open_thumbnail(&media, cx));
            })
        })
        .into_any_element()
}

/// What a gone attachment shows under itself: its media is gone from
/// WhatsApp's servers and nothing will fetch it again, so it says so
/// rather than offering a download that cannot work. Below, in the
/// flow, so it never covers the file's name, size or play button.
pub(crate) fn gone_badge(count: usize, theme: Theme, cx: &App) -> Div {
    div()
        .flex()
        .items_center()
        .px_3()
        .py_1p5()
        .rounded_full()
        .bg(rgb(theme.deep))
        .text_size(px(12.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(theme.muted))
        .child(if count > 1 {
            format!("{} ({count})", cx.tr("Media no longer available"))
        } else {
            cx.tr("Media no longer available").to_string()
        })
}

/// Whether `media`'s file is downloaded.
fn on_disk(media: &MediaView) -> bool {
    media.file.as_deref().is_some_and(std::path::Path::exists)
}

/// What a photo or sticker whose link expired shows over itself: the
/// download its click starts, with the file's size, as on the phone.
fn download_badge(media: &MediaView, theme: Theme) -> Div {
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .px_3()
                .py_1p5()
                .rounded_full()
                .bg(theme.scrim)
                .text_size(px(13.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme.text))
                .child(
                    svg()
                        .path(Icon::Download.path())
                        .size(px(16.0))
                        .text_color(rgb(theme.text)),
                )
                .children(media.fetch.media.size.map(file_size)),
        )
}
