//! A message's replies as a thread, as in Telegram: the message and
//! every loaded message that quotes it, directly or through another
//! reply, gathered in a panel beside the conversation. It is a local
//! view only: replying from the panel quotes the thread's message as
//! WhatsApp replies always do, so the phone sees an ordinary reply.

use std::collections::{HashMap, HashSet};

use gpui::prelude::*;
use gpui::{AnyElement, Context, FontWeight, Hsla, MouseButton, SharedString, div, px, rgb, svg};
use natizap_ui::theme::{ActiveTheme as _, Theme};
use natizap_ui::{BadgeTone, Button, ButtonVariant, Icon, Tr as _, badge, fill};

use super::ConversationView;
use super::text::author_name;
use crate::items::{Bubble, Item};

mod row;

use row::row_body;

/// The thread panel, while it shows: the message it gathers replies to.
#[derive(Debug, Clone)]
pub(super) struct Thread {
    root: SharedString,
}

impl ConversationView {
    /// Opens the replies thread of message `root`.
    pub(crate) fn open_thread(&mut self, root: SharedString, cx: &mut Context<Self>) {
        self.close_message_popup(cx);
        self.thread = Some(Thread { root });
        cx.notify();
    }

    /// The thread panel, while open: the root message, its replies in
    /// the order they were sent, and a reply button that quotes the
    /// root in the composer. A row clicked goes to that message.
    pub(super) fn thread_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let thread = self.thread.as_ref()?;
        let theme = *cx.theme();
        let chat = self
            .log
            .read(cx)
            .open_chat(self.pane)
            .map(|chat| chat.title.clone())
            .unwrap_or_default();
        let bubbles = collect(self.log.read(cx).items(self.pane), &thread.root);
        let replies = bubbles.len().saturating_sub(1);
        let rows: Vec<AnyElement> = bubbles
            .iter()
            .map(|bubble| self.thread_row(bubble, bubble.id == thread.root, &chat, theme, cx))
            .collect();
        let root = bubbles.first().cloned();
        Some(
            div()
                .absolute()
                .top_0()
                .right_0()
                .bottom_0()
                .w(px(340.0))
                .flex()
                .flex_col()
                .bg(rgb(theme.pane))
                .border_l_1()
                .border_color(rgb(theme.line))
                // Presses on the panel are the panel's: without
                // this they fell through to bubble icons behind.
                .occlude()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_2()
                        .border_b_1()
                        .border_color(rgb(theme.line))
                        .child(
                            svg()
                                .path(Icon::Reply.path())
                                .size(px(16.0))
                                .flex_none()
                                .text_color(rgb(theme.accent)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme.text))
                                        .child(cx.tr("Replies").to_owned()),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(rgb(theme.muted))
                                        .child(replies_label(replies, cx)),
                                ),
                        )
                        .child(
                            Button::new("close-thread")
                                .icon(Icon::Close)
                                .variant(ButtonVariant::Ghost)
                                .round()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.thread = None;
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    div()
                        .id("thread-replies")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .children(rows),
                )
                .children(root.map(|root| {
                    div()
                        .p_3()
                        .border_t_1()
                        .border_color(rgb(theme.line))
                        .child(
                            Button::new("reply-in-thread")
                                .label(cx.tr("Reply in thread").to_owned())
                                .icon(Icon::Reply)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    // An ordinary WhatsApp quote of the
                                    // root: the phone sees a normal reply.
                                    this.reply_to(&root, window, cx);
                                })),
                        )
                }))
                .into_any_element(),
        )
    }

    /// One message in the thread panel: who and when over what it says;
    /// a click goes to the message. The root — the message every reply
    /// here answers — stands apart from its replies: an accent bar down
    /// its left, the accent's faint tint behind it, and a Root badge
    /// beside who wrote it, so it cannot be read as just the first reply.
    fn thread_row(
        &self,
        bubble: &Bubble,
        root: bool,
        chat: &SharedString,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = bubble.id.clone();
        div()
            .id(SharedString::from(format!("thread-{id}")))
            .flex()
            .flex_col()
            .gap_1()
            .px_3()
            .py_2()
            .cursor_pointer()
            // Every row carries the bar's width, replies in nothing, so
            // the root's accent bar does not shift its words sideways
            // from the replies under it.
            .border_l_4()
            .border_color(if root {
                Hsla::from(rgb(theme.accent))
            } else {
                Hsla::from(rgb(theme.accent)).opacity(0.0)
            })
            .when(root, |row| row.bg(theme.selection))
            .when(!root, |row| row.hover(|row| row.bg(rgb(theme.raised))))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.go_to_message(&id, cx);
                }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(13.0))
                            .text_color(rgb(theme.text))
                            .child(author_name(bubble, chat, cx)),
                    )
                    .when(root, |header| {
                        header.child(badge(cx.tr("Root"), BadgeTone::Accent, theme))
                    })
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(11.0))
                            .text_color(rgb(theme.muted))
                            .child(bubble.time.clone()),
                    ),
            )
            .child(row_body(bubble, theme, cx))
            .into_any_element()
    }
}

/// "{count} replies", or "1 reply".
pub(super) fn replies_label(count: usize, cx: &gpui::App) -> String {
    match count {
        1 => cx.tr("1 reply").to_owned(),
        count => fill(cx.tr("{count} replies"), &[("count", &count.to_string())]),
    }
}

/// The root message and every loaded message quoting it, directly or
/// through another reply, in the order they stand. Only loaded
/// messages gather: an older reply shows once history brings it in.
fn collect(items: &[Item], root: &str) -> Vec<Bubble> {
    let mut wanted: HashSet<&str> = HashSet::from([root]);
    // A reply to a reply joins too, so grow the set until it settles.
    loop {
        let before = wanted.len();
        for item in items {
            if let Item::Bubble(bubble) = item
                && let Some(quote) = &bubble.quote
                && wanted.contains(quote.id.as_str())
            {
                wanted.insert(bubble.id.as_str());
            }
        }
        if wanted.len() == before {
            break;
        }
    }
    items
        .iter()
        .filter_map(|item| match item {
            Item::Bubble(bubble) if wanted.contains(bubble.id.as_str()) => {
                Some(bubble.as_ref().clone())
            }
            _ => None,
        })
        .collect()
}

/// How many loaded messages quote `id`, directly or through a reply.
pub(super) fn reply_count(items: &[Item], id: &str) -> usize {
    collect(items, id).len().saturating_sub(1)
}

/// Every loaded message's reply count, for the chips under bubbles:
/// only messages with replies appear.
pub(super) fn reply_counts(items: &[Item]) -> HashMap<SharedString, usize> {
    let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
    for item in items {
        if let Item::Bubble(bubble) = item
            && let Some(quote) = &bubble.quote
        {
            children
                .entry(quote.id.as_str())
                .or_default()
                .push(bubble.id.as_str());
        }
    }
    fn count<'a>(
        id: &'a str,
        children: &HashMap<&'a str, Vec<&'a str>>,
        seen: &mut HashSet<&'a str>,
    ) -> usize {
        let mut total = 0;
        if let Some(direct) = children.get(id) {
            for &child in direct {
                if seen.insert(child) {
                    total += 1 + count(child, children, seen);
                }
            }
        }
        total
    }
    children
        .keys()
        .filter_map(|id| {
            let replies = count(id, &children, &mut HashSet::from([*id]));
            (replies > 0).then(|| (SharedString::from(id.to_owned()), replies))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{chat_items, quoted_message, text_message};

    #[test]
    fn collects_direct_and_nested_replies_in_order() {
        let items = chat_items(&[
            text_message("1", 1_000, false, "root"),
            text_message("2", 1_060, false, "unrelated"),
            quoted_message("3", 1_120, true, "first", "1"),
            quoted_message("4", 1_180, false, "nested", "3"),
            quoted_message("5", 1_240, false, "second", "1"),
            quoted_message("6", 1_300, false, "elsewhere", "2"),
        ]);
        let ids: Vec<String> = collect(&items, "1")
            .iter()
            .map(|bubble| bubble.id.to_string())
            .collect();
        assert_eq!(ids, ["1", "3", "4", "5"]);
        assert_eq!(reply_count(&items, "1"), 3);
        assert_eq!(reply_count(&items, "2"), 1);
        assert_eq!(reply_count(&items, "5"), 0);
    }
}
