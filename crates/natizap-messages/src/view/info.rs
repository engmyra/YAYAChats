//! A message's info: who got it and who read it, and when, as the phone
//! shows for messages this account sent.

use chrono::{Local, TimeZone as _};
use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Div, FontWeight, SharedString, Window, div, px, rgb, svg};
use natizap_ui::Tr as _;
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{Icon, dialog};

use super::ConversationView;
use crate::items::Bubble;
use crate::log::Seen;
use crate::message::Delivery;

/// The message whose info shows, and what is known so far.
#[derive(Debug, Clone)]
pub(super) struct MessageInfo {
    id: SharedString,
    /// Its text, to say which message this is.
    text: Option<String>,
    /// `None` while it is read from the store.
    seen: Option<Vec<Seen>>,
    from_me: bool,
    sent_at: i64,
    delivery: Delivery,
    sender: Option<SharedString>,
}

impl ConversationView {
    /// Shows `bubble`'s info, reading who got and read it.
    pub(crate) fn show_info(&mut self, bubble: &Bubble, cx: &mut Context<Self>) {
        let id = bubble.id.clone();
        self.info = Some(MessageInfo {
            id: id.clone(),
            text: bubble.source_text.clone(),
            seen: None,
            from_me: bubble.from_me,
            sent_at: bubble.sent_at,
            delivery: bubble.delivery,
            sender: bubble
                .sender
                .as_ref()
                .or(bubble.author.as_ref())
                .map(|author| author.name.clone()),
        });
        let reading = self.log.read(cx).message_info(self.pane, &id, cx);
        cx.spawn(async move |this, cx| {
            let seen = reading.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(info) = this.info.as_mut().filter(|info| info.id == id) {
                    info.seen = Some(seen);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// The info dialog, while open.
    pub(super) fn info_dialog(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let info = self.info.as_ref()?;
        let theme = *cx.theme();
        let seen = info.seen.clone().unwrap_or_default();
        let (read, delivered): (Vec<Seen>, Vec<Seen>) =
            seen.into_iter().partition(|seen| seen.read_at.is_some());
        let panel = div()
            .w(px(380.0))
            .p_5()
            .flex()
            .flex_col()
            .gap_4()
            .rounded_xl()
            .bg(rgb(theme.panel))
            .map(|surface| theme.glass(surface))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(16.0))
                    .text_color(rgb(theme.text))
                    .child(cx.tr("Message info")),
            )
            .children(info.text.clone().map(|text| {
                div()
                    .px_3()
                    .py_2()
                    .rounded_lg()
                    .bg(rgb(theme.raised))
                    .text_size(px(13.5))
                    .text_color(rgb(theme.text))
                    .line_clamp(3)
                    .child(text)
            }))
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(rgb(theme.muted))
                    .child(status_line(info, cx)),
            )
            .map(|panel| match &info.seen {
                None => panel,
                Some(seen) if seen.is_empty() && !info.from_me => panel,
                Some(seen) if seen.is_empty() => panel.child(
                    div()
                        .text_size(px(13.0))
                        .text_color(rgb(theme.muted))
                        .child(cx.tr("Nothing yet: who gets and reads it shows here as they do.")),
                ),
                Some(_) => panel
                    .child(section(
                        Icon::Checks,
                        theme.link,
                        "Read",
                        &read,
                        |seen| seen.read_at,
                        cx,
                    ))
                    .child(section(
                        Icon::Check,
                        theme.muted,
                        "Delivered",
                        &delivered,
                        |seen| seen.delivered_at,
                        cx,
                    )),
            });
        let view = cx.weak_entity();
        let close = move |_: &mut Window, cx: &mut App| {
            let _ = view.update(cx, |this, cx| {
                this.info = None;
                cx.notify();
            });
        };
        Some(dialog(window, panel, close, theme).into_any_element())
    }
}

/// One kind of receipt, headed `title` beside `icon` in `tint`, each
/// person with `at` their time.
fn section(
    icon: Icon,
    tint: u32,
    title: &'static str,
    seen: &[Seen],
    at: impl Fn(&Seen) -> Option<i64>,
    cx: &App,
) -> Div {
    let theme = *cx.theme();
    div()
        .flex()
        .flex_col()
        .gap_1p5()
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme.muted))
                .child(svg().path(icon.path()).size(px(14.0)).text_color(rgb(tint)))
                .child(cx.tr(title)),
        )
        .when(seen.is_empty(), |list| {
            list.child(
                div()
                    .text_size(px(13.0))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("No one yet")),
            )
        })
        .children(seen.iter().map(|seen| {
            div()
                .flex()
                .justify_between()
                .gap_4()
                .text_size(px(13.5))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(theme.text))
                        .child(seen.name.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .text_color(rgb(theme.muted))
                        .child(at(seen).map_or_default(time)),
                )
        }))
}

/// A receipt's time: today's time alone, else the date too.
fn time(at: i64) -> String {
    let Some(time) = Local.timestamp_opt(at, 0).single() else {
        return String::new();
    };
    if time.date_naive() == Local::now().date_naive() {
        time.format("%H:%M").to_string()
    } else {
        time.format("%d/%m %H:%M").to_string()
    }
}

/// When it was sent or received, and how far a sent one got, so the
/// panel always says something true even before any receipt is kept:
/// receipts are only kept for this account's messages, so a received
/// message used to read "Nothing yet" as if it had no sender or time.
fn status_line(info: &MessageInfo, cx: &App) -> String {
    let at = time(info.sent_at);
    if !info.from_me {
        return match &info.sender {
            Some(sender) => format!("{} {sender} · {at}", cx.tr("Received from")),
            None => format!("{} · {at}", cx.tr("Received")),
        };
    }
    let state = match info.delivery {
        Delivery::Failed => cx.tr("Not sent"),
        Delivery::Sending => cx.tr("Sending"),
        Delivery::Sent => cx.tr("Sent"),
        Delivery::Delivered => cx.tr("Delivered"),
        Delivery::Read => cx.tr("Read"),
    };
    format!("{state} · {at}")
}
