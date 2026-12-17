//! A voice note or audio file in its bubble.

use gpui::prelude::*;
use gpui::{App, Div, WeakEntity};
use natizap_protocol::ContentKind;

use super::{Attachments, body, padded};
use crate::items::Bubble;
use crate::rich_text::TextFocus;
use crate::view::ConversationView;
use crate::voice_view::render_voice;

/// A voice note or audio file's bubble: its time and ticks sit inside the
/// player, as on the phone, since it carries no text. Hands `meta` back
/// for any other bubble.
pub(super) fn voice_shape(
    bubble: &Bubble,
    view: &WeakEntity<ConversationView>,
    shown: &Attachments,
    focus: &TextFocus,
    meta: Div,
    cx: &App,
) -> Result<Div, Div> {
    let theme = shown.theme;
    // A voice message that opens only once plays in its player, under
    // what it is, and is neither transcribed nor kept.
    if let Some(media) = bubble
        .sealed
        .as_ref()
        .filter(|media| media.fetch.kind == ContentKind::VoiceMessage)
    {
        return Ok(padded(bubble, view, theme, cx)
            .child(body(bubble, view, shown, focus, cx))
            .child(render_voice(
                media,
                &shown.voice,
                shown.progress(media),
                meta,
                None,
                view,
                theme,
            )));
    }
    let Some(media) = bubble.media.as_ref().filter(|media| {
        matches!(
            media.fetch.kind,
            ContentKind::VoiceMessage | ContentKind::Audio
        )
    }) else {
        return Err(meta);
    };
    let downloading = shown.progress(media);
    // No transcribe button in the player: removed at the owner's
    // request; dictation in the composer is a different thing.
    Ok(padded(bubble, view, theme, cx).child(render_voice(
        media,
        &shown.voice,
        downloading,
        meta,
        None,
        view,
        theme,
    )))
}
