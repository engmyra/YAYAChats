//! The Starred tab's rows: each starred message, who wrote it and when;
//! a click goes to it in the chat.

use gpui::prelude::*;
use gpui::{AnyElement, App, SharedString, WeakEntity};
use natizap_ui::theme::Theme;
use natizap_ui::{Icon, Tr as _};

use super::render::{badge, entry};
use super::{MediaBrowser, MessageWanted};
use crate::day::short_day;
use crate::library::Starred;

/// How big the star beside each message is.
const STAR: f32 = 40.0;

pub(super) fn row(
    starred: &Starred,
    browser: &WeakEntity<MediaBrowser>,
    theme: Theme,
    cx: &App,
) -> AnyElement {
    let who = starred
        .author
        .clone()
        .filter(|author| !author.is_empty())
        .unwrap_or_else(|| cx.tr("You").into());
    let place = if starred.chat_title.is_empty() {
        format!("{who} · {}", short_day(starred.sent_at, cx))
    } else {
        format!(
            "{who} · {} · {}",
            starred.chat_title,
            short_day(starred.sent_at, cx)
        )
    };
    let below = vec![SharedString::from(place)];
    let (id, sent_at, chat, browser) = (
        starred.message_id.clone(),
        starred.sent_at,
        starred.chat.clone(),
        browser.clone(),
    );
    entry(
        SharedString::from(format!("starred-{}", starred.message_id)),
        badge(Icon::Star, STAR, theme),
        starred.summary.read(|text| cx.tr(text)).into(),
        theme.text,
        below,
        None,
        theme,
    )
    .on_click(move |_, _, cx| {
        let id = id.clone();
        let chat = chat.clone();
        let _ = browser.update(cx, |browser, cx| {
            cx.emit(MessageWanted {
                id,
                sent_at,
                chats: if browser.global {
                    vec![chat]
                } else {
                    browser.chats.clone()
                },
            });
        });
    })
    .into_any_element()
}
