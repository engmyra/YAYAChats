//! A document's card in its bubble, or another file's.

use gpui::prelude::*;
use gpui::{AnyElement, App, Div, FontWeight, ObjectFit, WeakEntity, div, img, px, rgb, svg};
use natizap_protocol::ContentKind;
use natizap_ui::theme::Theme;
use natizap_ui::{Icon, Tr as _};
use natizap_ui::{PictureSize, pictures};

use super::{disc, on_disk, open, pressable};
use crate::items::MediaView;
use crate::view::ConversationView;

/// Width of a document's card.
const DOCUMENT_WIDTH: f32 = 300.0;
/// Height of the first page shown on a document's card, as the sender's
/// phone drew it.
const DOCUMENT_PREVIEW: f32 = 110.0;
/// Height of the top of the first page drawn here: half the card's width,
/// as the still is drawn.
const DOCUMENT_PAGE: f32 = 150.0;
/// How round a document's card is.
const DOCUMENT_CORNER: f32 = 12.0;

/// A document's card, or another file's: its first page when its sender's
/// phone drew one, or the top of it drawn here once downloaded, then a
/// tile with its extension, its name and its pages and size, and what a
/// click does: download it, or open it once here.
pub(super) fn card(
    media: &MediaView,
    view: &WeakEntity<ConversationView>,
    theme: Theme,
    cx: &App,
    press: bool,
) -> AnyElement {
    let kind = media.fetch.kind;
    let name = media
        .name
        .clone()
        .unwrap_or_else(|| cx.tr(kind.label()).into());
    let tile = tile(
        extension(&name).filter(|_| kind == ContentKind::Document),
        theme,
    );
    let action = if on_disk(media) {
        Icon::PopOut
    } else {
        Icon::Download
    };
    let row = div()
        .flex()
        .items_center()
        .gap(px(11.0))
        .px(px(12.0))
        .py(px(10.0))
        .child(tile)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(name),
                )
                .children(media.detail_in(cx).map(|detail| {
                    div()
                        .truncate()
                        .text_size(px(12.0))
                        .text_color(rgb(theme.muted))
                        .child(detail)
                })),
        )
        .child(
            disc(34.0, theme).bg(rgb(theme.raised)).child(
                svg()
                    .path(action.path())
                    .size(px(16.0))
                    .text_color(rgb(theme.text)),
            ),
        );
    div()
        .id("media")
        .w(px(DOCUMENT_WIDTH))
        .max_w_full()
        .flex()
        .flex_col()
        .rounded(px(DOCUMENT_CORNER))
        .overflow_hidden()
        .bg(rgb(theme.deep))
        .when(press, pressable)
        .on_mouse_down(gpui::MouseButton::Left, |event, _, cx| {
            // A control's own double click is not the row's reply.
            if event.click_count >= 2 {
                cx.stop_propagation();
            }
        })
        .when(press, |card| card.on_click(open(media, view)))
        .children(first_page(media, theme))
        .child(row)
        .into_any_element()
}

/// A document's first page: as its sender's phone drew it, else the top
/// of it drawn here, set off from the card by a hairline as paper is.
fn first_page(media: &MediaView, theme: Theme) -> Option<AnyElement> {
    if media.fetch.kind != ContentKind::Document {
        return None;
    }
    if let Some(preview) = media.preview.clone() {
        return Some(
            img(preview)
                .w_full()
                .h(px(DOCUMENT_PREVIEW))
                .rounded_t(px(DOCUMENT_CORNER))
                .object_fit(ObjectFit::Cover)
                .into_any_element(),
        );
    }
    let page = media.poster.clone()?;
    Some(
        div()
            .w_full()
            .h(px(DOCUMENT_PAGE))
            .flex_none()
            .overflow_hidden()
            .rounded_t(px(DOCUMENT_CORNER))
            .border_b_1()
            .border_color(rgb(theme.line))
            .child(
                pictures(PictureSize::Inline)
                    .size_full()
                    .child(img(page).size_full().object_fit(ObjectFit::Contain)),
            )
            .into_any_element(),
    )
}

/// A page folded at its corner, with the file's extension on a label
/// across it, as a file's tile reads at a glance.
fn tile(extension: Option<String>, theme: Theme) -> Div {
    div()
        .relative()
        .w(px(36.0))
        .h(px(44.0))
        .flex_none()
        .child(
            svg()
                .path(Icon::Page.path())
                .size_full()
                .text_color(rgb(theme.muted)),
        )
        .children(extension.map(|extension| {
            div()
                .absolute()
                .left(px(-4.0))
                .bottom(px(6.0))
                .h(px(15.0))
                .px(px(4.0))
                .flex()
                .items_center()
                .rounded(px(4.0))
                .bg(rgb(theme.accent))
                .text_size(px(9.5))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(theme.accent_ink))
                .child(extension)
        }))
}

/// The extension of a file called `name`, as a document's tile shows it:
/// "PDF", "XLSX"; none when it has none or one too long to fit.
fn extension(name: &str) -> Option<String> {
    let extension = std::path::Path::new(name).extension()?.to_str()?;
    (1..=4)
        .contains(&extension.chars().count())
        .then(|| extension.to_uppercase())
}

#[cfg(test)]
mod tests {
    use super::extension;

    #[test]
    fn names_a_documents_type_by_its_extension() {
        assert_eq!(extension("Contrato de aluguel.pdf").as_deref(), Some("PDF"));
        assert_eq!(extension("budget.final.xlsx").as_deref(), Some("XLSX"));
        assert_eq!(extension("README"), None);
        assert_eq!(extension("photo.heicsequence"), None);
    }
}
