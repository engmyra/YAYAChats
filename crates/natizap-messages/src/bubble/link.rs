//! A link's card in its bubble: the page's picture beside its title,
//! description and site, opening the link on a click.

use gpui::prelude::*;
use gpui::{App, Div, FontWeight, MouseButton, ObjectFit, SharedString, div, img, px, rgb};
use natizap_ui::is_right_to_left;
use natizap_ui::theme::Theme;

use gpui::WeakEntity;

use crate::items::LinkCard;
use crate::rich_text::open_link;
use crate::view::ConversationView;

/// Side of the page's picture on the card.
const PICTURE: f32 = 72.0;

/// `link`'s card, in the bubble of message `id`.
pub(super) fn link_card(
    id: &str,
    link: &LinkCard,
    view: &WeakEntity<ConversationView>,
    theme: Theme,
) -> impl IntoElement {
    let url = link.url.clone();
    let view = view.clone();
    div()
        .id(SharedString::from(format!("link-{id}")))
        .flex()
        .gap(px(10.0))
        .p(px(6.0))
        .mb(px(4.0))
        .max_w(px(340.0))
        .rounded(px(12.0))
        .bg(rgb(theme.deep))
        .cursor_pointer()
        .hover(|card| card.opacity(0.88))
        // The link's own clicks: a double click here opens it, it
        // does not reply to the message.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, _, cx: &mut App| open_link(&url, &view, cx))
        .children(link.picture.clone().map(|picture| {
            img(picture)
                .size(px(PICTURE))
                .flex_none()
                .rounded(px(8.0))
                .object_fit(ObjectFit::Cover)
        }))
        .child(words(link, theme))
}

/// The page's title, description and site.
fn words(link: &LinkCard, theme: Theme) -> Div {
    // A page in Arabic reads right to left, like the message linking
    // to it; its site address stays left to right, as URLs do.
    let rtl = link
        .title
        .as_ref()
        .or(link.description.as_ref())
        .is_some_and(|text| is_right_to_left(text));
    div()
        .flex_1()
        .min_w_0()
        .py(px(2.0))
        .pr(px(4.0))
        .flex()
        .flex_col()
        .gap(px(2.0))
        .children(link.title.clone().map(|title| {
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(13.5))
                .line_clamp(2)
                .when(rtl, Styled::text_right)
                .child(title)
        }))
        .children(link.description.clone().map(|description| {
            div()
                .text_size(px(12.5))
                .text_color(rgb(theme.muted))
                .line_clamp(2)
                .when(rtl, Styled::text_right)
                .child(description)
        }))
        .children(link.site.clone().map(|site| {
            div()
                .truncate()
                .text_size(px(12.0))
                .text_color(rgb(theme.muted))
                .child(site)
        }))
}

/// A YouTube link's card: its thumbnail with a play mark and the
/// duration, its title and channel under it, opening the video on a
/// click. The preview is fetched once and kept on disk (see
/// `crate::youtube`); while it loads, and if it cannot be had, the
/// card keeps the same shape with a plain thumbnail place.
#[derive(IntoElement)]
pub(super) struct YouTubeCard {
    id: SharedString,
    url: String,
    video: String,
    folder: std::sync::Arc<std::path::Path>,
    theme: Theme,
}

pub(super) fn youtube_card(
    id: &str,
    link: &LinkCard,
    maps: &std::sync::Arc<std::path::Path>,
    theme: Theme,
) -> YouTubeCard {
    YouTubeCard {
        id: SharedString::from(format!("youtube-{id}")),
        url: link.url.clone(),
        video: link.youtube.clone().unwrap_or_default(),
        folder: crate::youtube::folder_beside(maps),
        theme,
    }
}

impl gpui::RenderOnce for YouTubeCard {
    fn render(self, window: &mut gpui::Window, cx: &mut App) -> impl IntoElement {
        let Self {
            id,
            url,
            video,
            folder,
            theme,
        } = self;
        let request = crate::youtube::YouTubeRequest { folder, video };
        let preview = window
            .use_asset::<crate::youtube::YouTubeAsset>(&request, cx)
            .flatten();
        let title: SharedString = preview
            .as_ref()
            .map_or_else(|| "YouTube".into(), |found| found.title.clone().into());
        let channel: SharedString = preview.as_ref().map_or_else(
            || "youtube.com".into(),
            |found| {
                if found.channel.is_empty() {
                    "YouTube".into()
                } else {
                    format!("{} · YouTube", found.channel).into()
                }
            },
        );
        let duration = preview
            .as_ref()
            .and_then(|found| found.duration.clone())
            .map(SharedString::from);
        let thumbnail = preview
            .as_ref()
            .and_then(|found| found.thumbnail.clone());
        let rtl = is_right_to_left(&title);
        div()
            .id(id)
            .w(px(300.0))
            .flex()
            .flex_col()
            .mb(px(4.0))
            .rounded(px(12.0))
            .bg(rgb(theme.deep))
            .overflow_hidden()
            .cursor_pointer()
            .hover(|card| card.opacity(0.92))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx: &mut App| { if natizap_protocol::safe_sender_url(&url) { cx.open_url(&url); } })
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(169.0))
                    .bg(rgb(theme.raised))
                    .children(thumbnail.map(|path| {
                        img(path.to_path_buf())
                            .size_full()
                            .object_fit(ObjectFit::Cover)
                    }))
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .w(px(52.0))
                                    .h(px(36.0))
                                    .rounded(px(10.0))
                                    .bg(gpui::rgba(0x000000b3))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(gpui::white())
                                    .text_size(px(16.0))
                                    .child("▶"),
                            ),
                    )
                    .children(duration.map(|duration| {
                        div()
                            .absolute()
                            .bottom(px(6.0))
                            .right(px(6.0))
                            .px(px(5.0))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(gpui::rgba(0x000000cc))
                            .text_color(gpui::white())
                            .text_size(px(11.5))
                            .child(duration)
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .p(px(8.0))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(13.5))
                            .line_clamp(2)
                            .when(rtl, Styled::text_right)
                            .child(title),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.0))
                            .text_color(rgb(theme.muted))
                            .when(rtl, Styled::text_right)
                            .child(channel),
                    ),
            )
    }
}
