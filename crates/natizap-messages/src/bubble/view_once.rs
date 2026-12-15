//! A photo, video or voice message that opens only once, as the phone
//! draws it: never its picture, only what it is and where it stands. A
//! click opens a sealed photo or video, alone, the one time it may.

use gpui::prelude::*;
use gpui::{App, Div, FontWeight, SharedString, WeakEntity, div, px, rgb, svg};
use natizap_protocol::ContentKind;
use natizap_ui::theme::Theme;
use natizap_ui::{Icon, Tr as _};

use crate::items::Bubble;
use crate::message::{Delivery, ViewOnce};
use crate::view::ConversationView;

/// The round badge, what it is, and the line under it.
pub(super) fn view_once_body(
    bubble: &Bubble,
    kind: ContentKind,
    state: ViewOnce,
    view: &WeakEntity<ConversationView>,
    theme: Theme,
    cx: &App,
) -> Div {
    let opened = match state {
        ViewOnce::Opened => true,
        ViewOnce::Sent => bubble.delivery == Delivery::Read,
        ViewOnce::Sealed | ViewOnce::OnPhone => false,
    };
    let title = if opened {
        cx.tr("Opened")
    } else {
        cx.tr(kind.label())
    };
    // A sealed photo or video opens here on a click, downloading
    // first when it is not here yet; a voice message plays in the
    // player drawn under this. Only the placeholder WhatsApp sent
    // without the content itself stays on the phone.
    let opens = bubble
        .sealed
        .clone()
        .filter(|media| matches!(media.fetch.kind, ContentKind::Photo | ContentKind::Video));
    let note = match state {
        ViewOnce::OnPhone => Some(cx.tr("View once · Click to request it here")),
        ViewOnce::Sealed if bubble.sealed.is_none() => {
            Some(cx.tr("It could not be fetched; open it on your phone"))
        }
        ViewOnce::Sealed if opens.is_some() => Some(cx.tr("View once · Click to open")),
        _ => None,
    };
    let lit = matches!(state, ViewOnce::Sealed | ViewOnce::OnPhone);
    let row = div()
        .id(SharedString::from(format!("view-once-{}", bubble.id)))
        .min_w(px(180.0))
        .flex()
        .items_center()
        .gap_3()
        .py_1()
        .child(
            div()
                .size(px(36.0))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(rgb(theme.deep))
                .child(
                    svg()
                        .path(Icon::ViewOnce.path())
                        .size(px(18.0))
                        .text_color(rgb(if lit { theme.accent } else { theme.muted })),
                ),
        )
        .child(
            div()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(if opened { theme.muted } else { theme.text }))
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(rgb(theme.muted))
                        .child(note.unwrap_or_else(|| cx.tr("View once"))),
                ),
        );
    // A stub with no content here asks the phone for it on a click;
    // when the content lands it overwrites the stub and the next
    // click opens it. WhatsApp may still refuse, but the bubble no
    // longer sends the user to their phone without trying.
    let stub = (state == ViewOnce::OnPhone && !bubble.from_me).then(|| {
        (
            bubble.chat.clone(),
            bubble.id.to_string(),
            bubble.participant.clone(),
            bubble.sent_at,
            kind,
        )
    });
    let row = match (opens, stub) {
        (Some(media), _) => {
            let view = view.clone();
            row.cursor_pointer()
                .hover(|row| row.opacity(0.85))
                .on_mouse_down(gpui::MouseButton::Left, |event, _, cx| {
                    // A control's own double click is not the row's reply.
                    if event.click_count >= 2 {
                        cx.stop_propagation();
                    }
                })
                .on_click(move |_, _, cx| {
                    let _ = view.update(cx, |view, cx| view.open_sealed(&media, cx));
                })
        }
        (None, Some((chat, id, sender, sent_at, kind))) => {
            let view = view.clone();
            row.cursor_pointer()
                .hover(|row| row.opacity(0.85))
                .on_mouse_down(gpui::MouseButton::Left, |event, _, cx| {
                    if event.click_count >= 2 {
                        cx.stop_propagation();
                    }
                })
                .on_click(move |_, _, cx| {
                    let _ = view.update(cx, |view, cx| {
                        view.request_sealed(
                            chat.clone(),
                            id.clone(),
                            sender.clone(),
                            sent_at,
                            kind,
                            cx,
                        );
                    });
                })
        }
        (None, None) => row,
    };
    div().child(row)
}
