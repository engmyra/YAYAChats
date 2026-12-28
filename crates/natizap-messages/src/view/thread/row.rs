//! One message in the replies thread panel: who and when are the
//! panel's, what the message carries is here — a media reply's
//! thumbnail, type and caption, as a quoted message shows them.

use gpui::prelude::*;
use gpui::{AnyElement, ImageSource, ObjectFit, SharedString, div, img, px, rgb, svg};
use natizap_protocol::{ContentKind, Extra, Marked};
use natizap_ui::theme::Theme;
use natizap_ui::{Icon, PictureSize, Tr as _, fill, pictures};

use crate::items::{Body, Bubble, MediaView};

/// What a thread row says under who and when: the caption or text
/// first, what it carries under that. A media reply with no caption
/// used to say nothing at all here, because the attachment itself
/// lives beside the body, not in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RowContent {
    /// What it carries, for its icon and type line; `None` for
    /// plain text.
    kind: Option<ContentKind>,
    /// Caption, text, a poll's question, a contact's or place's
    /// name; `None` when the type line stands as the row's words.
    primary: Option<SharedString>,
    /// A document's name, a recording's length, a file's size:
    /// beside the type, already in the reader's language where it
    /// has words.
    detail: Option<SharedString>,
    /// A word beside the type, translated where drawn.
    note: Option<&'static str>,
    /// Pictures past the first, when it heads an album.
    album: usize,
    deleted: bool,
}

pub(super) fn row_content(bubble: &Bubble, media_detail: Option<SharedString>) -> RowContent {
    let plain = RowContent {
        kind: None,
        primary: None,
        detail: None,
        note: None,
        album: bubble.album.len(),
        deleted: false,
    };
    match &bubble.body {
        Body::Deleted => RowContent {
            deleted: true,
            album: 0,
            ..plain
        },
        Body::ViewOnce { kind, .. } => RowContent {
            kind: Some(*kind),
            note: Some("View once"),
            album: 0,
            ..plain
        },
        Body::Call { video, .. } => RowContent {
            kind: Some(if *video {
                ContentKind::VideoCall
            } else {
                ContentKind::VoiceCall
            }),
            album: 0,
            ..plain
        },
        Body::Content {
            text, media, extra, ..
        } => {
            let caption = text
                .as_ref()
                .map(|text| Marked::parse(&text.text).text)
                .filter(|text| !text.trim().is_empty())
                .map(SharedString::from);
            if let Some(attachment) = &bubble.media {
                let detail = [attachment.name.clone(), media_detail]
                    .into_iter()
                    .flatten()
                    .map(|part| part.to_string())
                    .collect::<Vec<_>>()
                    .join(" · ");
                return RowContent {
                    kind: Some(attachment.fetch.kind),
                    primary: caption,
                    detail: (!detail.is_empty()).then(|| detail.into()),
                    ..plain
                };
            }
            // No attachment here: what it is was named in the body,
            // or a poll, contact or place says it in its extra.
            let (kind, primary) = match extra {
                Some(Extra::Poll(poll)) => (
                    Some(ContentKind::Poll),
                    Some(SharedString::from(poll.question.clone())),
                ),
                Some(Extra::Cards(cards)) => (
                    Some(ContentKind::Contact),
                    cards
                        .first()
                        .map(|card| SharedString::from(card.name.clone())),
                ),
                Some(Extra::ScheduledCall(call)) => (
                    Some(if call.video {
                        ContentKind::VideoCall
                    } else {
                        ContentKind::VoiceCall
                    }),
                    Some(SharedString::from(call.title.clone())),
                ),
                Some(Extra::Place(place)) => (
                    Some(ContentKind::Location),
                    place
                        .name
                        .clone()
                        .or_else(|| place.address.clone())
                        .map(SharedString::from),
                ),
                _ => (media.and_then(ContentKind::from_label), caption.clone()),
            };
            RowContent {
                kind,
                primary: primary.or(caption),
                album: 0,
                ..plain
            }
        }
    }
}

/// A thread row's body: a media reply's thumbnail beside its
/// caption and type, as a quoted message shows; plain text alone.
/// What opens only once never shows its picture here either.
pub(super) fn row_body(bubble: &Bubble, theme: Theme, cx: &gpui::App) -> AnyElement {
    let content = row_content(
        bubble,
        bubble.media.as_ref().and_then(|media| media.detail_in(cx)),
    );
    let primary: SharedString = if content.deleted {
        cx.tr("This message was deleted").into()
    } else if let Some(primary) = &content.primary {
        primary.clone()
    } else if let Some(kind) = content.kind {
        cx.tr(kind.label()).into()
    } else {
        cx.tr("Message").into()
    };
    let mut secondary: Vec<String> = Vec::new();
    if content.primary.is_some()
        && let Some(kind) = content.kind
    {
        secondary.push(cx.tr(kind.label()).to_owned());
    }
    if let Some(note) = content.note {
        secondary.push(cx.tr(note).to_owned());
    }
    if content.album > 0 {
        secondary.push(fill(
            cx.tr("{count} photos and videos"),
            &[("count", &(content.album + 1).to_string())],
        ));
    }
    if let Some(detail) = &content.detail {
        secondary.push(detail.to_string());
    }
    let icon = content.kind.and_then(kind_icon);
    div()
        .flex()
        .items_center()
        .gap_2()
        .children(bubble.media.as_ref().and_then(|media| thumb(media, theme)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .text_size(px(13.0))
                        .text_color(rgb(theme.text))
                        .children(icon.map(|icon| {
                            svg()
                                .path(icon.path())
                                .size(px(14.0))
                                .flex_none()
                                .text_color(rgb(theme.muted))
                        }))
                        .child(div().min_w_0().truncate().child(primary)),
                )
                .when(!secondary.is_empty(), |column| {
                    column.child(
                        div()
                            .truncate()
                            .text_size(px(12.0))
                            .text_color(rgb(theme.muted))
                            .child(secondary.join(" · ")),
                    )
                }),
        )
        .into_any_element()
}

/// The icon naming what a row carries, as in a quoted block.
fn kind_icon(kind: ContentKind) -> Option<Icon> {
    match kind {
        ContentKind::Photo | ContentKind::Sticker => Some(Icon::Camera),
        ContentKind::Video | ContentKind::VideoCall => Some(Icon::Video),
        ContentKind::VoiceMessage => Some(Icon::Mic),
        ContentKind::Audio => Some(Icon::Waveform),
        ContentKind::Document => Some(Icon::File),
        ContentKind::MissedVoiceCall | ContentKind::MissedVideoCall => Some(Icon::CallMissed),
        ContentKind::VoiceCall => Some(Icon::Call),
        ContentKind::Location => Some(Icon::Pin),
        ContentKind::Contact => Some(Icon::Contact),
        ContentKind::Poll => Some(Icon::Poll),
        ContentKind::Text => None,
    }
}

/// A media reply's thumbnail: the downloaded picture, else a
/// video's still, else the preview it came with, as in its bubble;
/// nothing when none of those is here yet.
fn thumb(media: &MediaView, theme: Theme) -> Option<AnyElement> {
    if !matches!(
        media.fetch.kind,
        ContentKind::Photo | ContentKind::Video | ContentKind::Sticker
    ) {
        return None;
    }
    let is_image = matches!(media.fetch.kind, ContentKind::Photo | ContentKind::Sticker);
    let source: Option<ImageSource> = match (&media.file, &media.preview) {
        (Some(file), _) if is_image && file.exists() => Some(file.clone().into()),
        _ if media.poster.is_some() => media.poster.clone().map(Into::into),
        (_, Some(preview)) => Some(preview.clone().into()),
        _ => None,
    };
    let source = source?;
    Some(
        div()
            .size(px(48.0))
            .flex_none()
            .rounded(px(8.0))
            .overflow_hidden()
            .bg(rgb(theme.deep))
            .child(
                pictures(PictureSize::Inline).size_full().child(
                    img(source)
                        .id(SharedString::from(format!(
                            "thread-thumb-{}",
                            media.fetch.message_id
                        )))
                        .size_full()
                        .rounded(px(8.0))
                        .object_fit(ObjectFit::Cover),
                ),
            )
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use natizap_protocol::{ContentKind, Media, Quote};

    use super::super::collect;
    use super::*;
    use crate::message::Message;
    use crate::testing::{chat_items, text_message};

    fn media_message(
        id: &str,
        sent_at: i64,
        kind: ContentKind,
        caption: Option<&str>,
        quoted: Option<&str>,
    ) -> Message {
        Message {
            kind,
            text: caption.map(str::to_owned),
            quote: quoted.map(|quoted| Quote {
                id: quoted.to_owned(),
                sender: None,
                summary: None,
            }),
            media: Some(Media {
                direct_path: "/v/media".into(),
                file_name: (kind == ContentKind::Document).then(|| "report.pdf".into()),
                seconds: (kind == ContentKind::Video).then_some(65),
                ..Media::default()
            }),
            ..text_message(id, sent_at, false, "")
        }
    }

    #[test]
    fn a_media_root_and_reply_say_what_they_carry() {
        let items = chat_items(&[
            media_message("1", 1_000, ContentKind::Photo, None, None),
            media_message(
                "2",
                1_060,
                ContentKind::Video,
                Some("watch this"),
                Some("1"),
            ),
            media_message("3", 1_120, ContentKind::Document, None, Some("1")),
        ]);
        let rows: Vec<RowContent> = collect(&items, "1")
            .iter()
            .map(|bubble| {
                row_content(
                    bubble,
                    bubble.media.as_ref().and_then(|media| media.detail.clone()),
                )
            })
            .collect();
        // No caption: the type line stands as the row's words.
        assert_eq!(rows[0].kind, Some(ContentKind::Photo));
        assert_eq!(rows[0].primary, None);
        // Caption first, type and length under it.
        assert_eq!(rows[1].kind, Some(ContentKind::Video));
        assert_eq!(rows[1].primary.as_deref(), Some("watch this"));
        assert_eq!(rows[1].detail.as_deref(), Some("1:05"));
        // A document names its file.
        assert_eq!(rows[2].kind, Some(ContentKind::Document));
        assert_eq!(rows[2].primary, None);
        assert!(
            rows[2]
                .detail
                .as_deref()
                .is_some_and(|detail| detail.contains("report.pdf")),
            "{:?}",
            rows[2].detail
        );
    }
}
