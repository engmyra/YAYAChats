//! What the window shows beside the side column with no chat open: what
//! to do in the place the rail shows, and the shortcuts that do it.

use gpui::prelude::*;
use gpui::{App, Div, div, px, rgb, svg};
use natizap_ui::theme::Theme;
use natizap_ui::{Icon, Tr as _, empty_state};

use super::Place;

/// The empty pane for `place`.
pub(super) fn home(place: Place, theme: Theme, cx: &App) -> Div {
    match place {
        Place::Chats => empty_state(
            Icon::Chats,
            cx.tr("Pick a chat to read it here"),
            &[
                (natizap_chats::GO_TO_CHAT, cx.tr("Go to a chat")),
                (natizap_chats::NEW_CHAT, cx.tr("Start a new chat")),
            ],
            theme,
        )
        .child(encrypted(theme, cx)),
        Place::Status => empty_state(
            Icon::Status,
            cx.tr("Pick someone's status to watch it"),
            &[],
            theme,
        ),
        Place::Calls => empty_state(
            Icon::Call,
            cx.tr("Pick a call to open its chat"),
            &[],
            theme,
        ),
        Place::Communities => empty_state(
            Icon::Community,
            cx.tr("Pick a group to open its chat"),
            &[],
            theme,
        ),
        Place::Channels => empty_state(
            Icon::Channel,
            cx.tr("Pick a channel to read it here"),
            &[],
            theme,
        ),
        Place::Tasks => empty_state(
            Icon::Tasks,
            cx.tr("Select a task to see its checklist and details"),
            &[],
            theme,
        ),
        Place::Topics => empty_state(
            Icon::Summary,
            cx.tr("Pick a wallet to see its saved messages"),
            &[],
            theme,
        ),
        Place::Football => empty_state(Icon::Football, cx.tr("Pick a match"), &[], theme),
        Place::Prayer => empty_state(Icon::Prayer, cx.tr("Prayer times"), &[], theme),
        Place::Calendar => empty_state(
            Icon::Calendar,
            cx.tr("Pick an event to open its chat"),
            &[],
            theme,
        ),
    }
}

fn encrypted(theme: Theme, cx: &App) -> Div {
    div()
        .pt_4()
        .flex()
        .items_center()
        .gap_1p5()
        .text_size(px(12.5))
        .text_color(rgb(theme.muted))
        .child(
            svg()
                .path(Icon::Lock.path())
                .size(px(13.0))
                .text_color(rgb(theme.muted)),
        )
        .child(cx.tr("End-to-end encrypted"))
}
