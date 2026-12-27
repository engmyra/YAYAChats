//! The favorite stickers to pick one to send, in a grid the conversation
//! shows in its composer's tray, beside the emoji.

use gpui::prelude::*;
use gpui::{
    Context, Div, Entity, EventEmitter, FontWeight, ObjectFit, SharedString, Stateful, Window, div,
    img, px, rgb, svg,
};
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{Icon, Tooltip, Tr as _};
use natizap_ui::{PictureSize, pictures};

use crate::shelf::{Favorite, StickerShelf};

/// Side of a sticker in the grid: five to a row of the tray.
const CELL: f32 = 62.0;
/// Space between stickers.
const GAP: f32 = 6.0;

/// The user picked a favorite sticker to send.
#[derive(Debug, Clone)]
pub struct StickerPicked(pub Favorite);

/// The grid of favorite stickers. Emits [`StickerPicked`].
#[derive(Debug)]
pub struct StickerPicker {
    shelf: Entity<StickerShelf>,
    /// When the shelf was last woken from a render, so waking
    /// (which notifies, which renders) cannot loop.
    woken: Option<std::time::Instant>,
}

impl EventEmitter<StickerPicked> for StickerPicker {}

impl StickerPicker {
    /// Shows `shelf`'s favorites, following their changes.
    pub fn new(shelf: Entity<StickerShelf>, cx: &mut Context<Self>) -> Self {
        cx.observe(&shelf, |_, _, cx| cx.notify()).detach();
        Self { shelf, woken: None }
    }
}

impl Render for StickerPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Being looked at rescans the shelf for blank tiles, at
        // most once a half minute however often this renders.
        // Rested hashes keep their cap: only a file that
        // actually changed earns fresh tries (fix347b).
        if self
            .woken
            .is_none_or(|at| at.elapsed() > std::time::Duration::from_secs(30))
        {
            self.woken = Some(std::time::Instant::now());
            let shelf = self.shelf.clone();
            cx.spawn(async move |_, cx| {
                shelf.update(cx, |shelf, cx| shelf.wake(cx));
            })
            .detach();
        }
        let theme = *cx.theme();
        let favorites: Vec<Favorite> = self.shelf.read(cx).favorites().cloned().collect();
        // Unframed: it fills the tray it is shown in.
        div()
            .id("sticker-picker")
            .size_full()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .child(
                div()
                    .px_3()
                    .pt_3()
                    .pb_2()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("Favorites")),
            )
            .child(if favorites.is_empty() {
                div()
                    .px_3()
                    .pb_4()
                    .text_size(px(13.0))
                    .text_color(rgb(theme.muted))
                    .child(
                        cx.tr("No favorites yet. Click a sticker in a chat and add it \
                         to your favorites."),
                    )
                    .into_any_element()
            } else {
                div()
                    .px_3()
                    .pb_3()
                    .flex()
                    .flex_wrap()
                    .gap(px(GAP))
                    .children(
                        favorites
                            .into_iter()
                            .enumerate()
                            .map(|(index, favorite)| cell(index, favorite, cx)),
                    )
                    .into_any_element()
            })
    }
}

/// A sticker to pick: the sticker itself, lit on hover.
fn cell(index: usize, favorite: Favorite, cx: &mut Context<StickerPicker>) -> Stateful<Div> {
    let theme = *cx.theme();
    let shown = favorite
        .file
        .clone()
        .filter(|file| file.metadata().is_ok_and(|meta| meta.len() > 0))
        .map(|file| {
            pictures(PictureSize::Sticker)
                .size_full()
                .child(
                    img(file)
                        .id(SharedString::from(format!(
                            "favorite-{}",
                            favorite.sticker.hash
                        )))
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                )
                .into_any_element()
        });
    let sendable = favorite.sendable();
    // The badge promises a sound: only where it can still
    // play -- a fresh link, or the sound file beside the
    // sticker file. Metadata alone promised sounds that
    // sent silent (fix336).
    let with_sound = favorite
        .sticker
        .media
        .sound
        .as_deref()
        .is_some_and(|sound| {
            !sound.link_expired()
                || favorite.file.as_ref().is_some_and(|file| {
                    let stem = file
                        .file_stem()
                        .and_then(|stem| stem.to_str())
                        .unwrap_or_default();
                    ["m4a", "ogg", "mp3", "opus", "aac"].iter().any(|ext| {
                        file.with_file_name(format!("{stem}-sound.{ext}"))
                            .metadata()
                            .is_ok_and(|meta| meta.len() > 0)
                    })
                })
        });
    div()
        .id(("favorite-sticker", index))
        .relative()
        .size(px(CELL))
        .flex()
        .items_center()
        .justify_center()
        .p_1()
        .rounded_lg()
        .child(shown.unwrap_or_else(|| {
            // Still downloading, a Lottie sticker natizap cannot draw, or
            // one only the phone still has.
            svg()
                .path(Icon::Sticker.path())
                .size(px(24.0))
                .text_color(rgb(theme.muted))
                .into_any_element()
        }))
        .when(sendable, |cell| {
            cell.cursor_pointer()
                .hover(|cell| cell.bg(rgb(theme.raised)))
                .active(|cell| cell.bg(rgb(theme.deep)))
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(StickerPicked(favorite.clone()));
                }))
        })
        .when(!sendable, |cell| {
            cell.opacity(0.4).tooltip(Tooltip::text(cx.tr(
                "Only your phone still has this one. Send it once from your phone, in any chat, to have it here.",
            )))
        })
        .when(with_sound, |cell| {
            // The speaker badge the phone puts on a sticker with a
            // sound, so it is known before it is sent.
            cell.child(
                div()
                    .id(("sticker-sound", index))
                    .absolute()
                    .bottom(px(2.0))
                    .left(px(2.0))
                    .size(px(18.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(rgb(theme.panel))
                    .tooltip(Tooltip::text(cx.tr("Sticker with sound")))
                    .child(
                        svg()
                            .path(Icon::Volume.path())
                            .size(px(11.0))
                            .text_color(rgb(theme.text)),
                    ),
            )
        })
        .text_color(rgb(theme.text))
}
