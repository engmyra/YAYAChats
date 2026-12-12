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
    global: &Option<super::global::Global>,
    browser: &WeakEntity<MediaBrowser>,
    theme: Theme,
    cx: &App,
) -> AnyElement {
    let who = starred
        .author
        .clone()
        .filter(|author| !author.is_empty())
        .unwrap_or_else(|| cx.tr("You").into());
    let mut below = vec![SharedString::from(format!(
        "{who} · {}",
        short_day(starred.sent_at, cx)
    ))];
    if let Some(origin) = global
        .as_ref()
        .and_then(|global| global.origin_line(&starred.origin))
    {
        below.push(origin);
    }
    let (id, sent_at, browser) = (starred.message_id.clone(), starred.sent_at, browser.clone());
    let origin = starred.origin.clone();
    entry(
        SharedString::from(format!("starred-{}", starred.message_id)),
        badge(Icon::Star, STAR, theme),
        starred.summary.read(|text| cx.tr(text)).into(),
        theme.text,
        below,
        theme,
    )
    .on_click(move |_, _, cx| {
        let id = id.clone();
        let origin = origin.clone();
        let _ = browser.update(cx, |browser, cx| {
            if let Some(global) = &browser.global {
                if let (Some(account), Some(chat)) =
                    (global.account_at(origin.account), origin.chat.clone())
                {
                    cx.emit(super::GlobalMediaWanted {
                        account: account.id,
                        chat,
                        message_id: id,
                        sent_at,
                        kind: super::GlobalMediaKind::GoTo,
                        media: None,
                        channel_post: None,
                        forward: None,
                    });
                }
            } else {
                cx.emit(MessageWanted {
                    id,
                    sent_at,
                    chats: browser.chats.clone(),
                });
            }
        });
    })
    .into_any_element()
}
