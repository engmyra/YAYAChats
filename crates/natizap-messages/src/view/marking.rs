//! Choosing several messages to act on together, as the phone's "Select":
//! each click marks or unmarks one, and a bar in place of the composer
//! copies, stars, downloads, forwards, exports or deletes them all.
//! What opens only once is never downloaded, forwarded or exported from
//! here: its bubble carries no ordinary attachment, and the export
//! leaves it out again on its side.

use std::collections::HashSet;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClipboardItem, Context, Div, MouseButton, SharedString, WeakEntity, Window,
    div, px, rgb, svg,
};
use natizap_ui::Tr as _;
use natizap_ui::theme::{ActiveTheme as _, Theme};
use natizap_ui::{AlertDialog, Button, ButtonVariant, Icon, fill};

use super::{ConversationView, author_name};
use crate::items::{Body, Bubble, Item};
use crate::log::{Forwarded, MessageLog};
use crate::message::Delivery;
use crate::selection::{text_of, transcript};

/// The messages marked, while choosing.
#[derive(Debug, Clone, Default)]
pub(super) struct Marking {
    ids: HashSet<SharedString>,
    /// Asking how to delete them.
    pub(super) deleting: bool,
}

impl Marking {
    /// Whether message `id` is marked.
    pub(super) fn holds(&self, id: &str) -> bool {
        self.ids.contains(id)
    }
}

impl ConversationView {
    /// Starts choosing messages, with `id` marked.
    pub(crate) fn start_marking(&mut self, id: SharedString, cx: &mut Context<Self>) {
        self.selection = None;
        self.marking = Some(Marking {
            ids: HashSet::from([id]),
            deleting: false,
        });
        cx.notify();
    }

    /// Starts choosing messages with none marked yet, as the chat's
    /// menu asks; the bar's Select all takes the loaded view at once.
    pub(super) fn start_marking_none(&mut self, cx: &mut Context<Self>) {
        self.selection = None;
        self.marking = Some(Marking::default());
        cx.notify();
    }

    /// Marks every message in the loaded view, or none of them. The
    /// choosing itself stays until Escape or the bar's close button.
    fn mark_all(&mut self, all: bool, cx: &mut Context<Self>) {
        let ids = if all {
            self.log
                .read(cx)
                .items(self.pane)
                .iter()
                .filter_map(|item| match item {
                    Item::Bubble(bubble) => Some(bubble.id.clone()),
                    Item::Day(_) | Item::PinnedNotice(_) | Item::Note(_) => None,
                })
                .collect()
        } else {
            HashSet::new()
        };
        if let Some(marking) = self.marking.as_mut() {
            marking.ids = ids;
            cx.notify();
        }
    }

    /// Stops choosing. Returns whether messages were being chosen.
    pub(super) fn end_marking(&mut self, cx: &mut Context<Self>) -> bool {
        let was = self.marking.take().is_some();
        if was {
            cx.notify();
        }
        was
    }

    /// Marks message `id`, or unmarks it. Unmarking the last one
    /// leaves the choosing open with none marked, as Select none does;
    /// Escape or the bar's close button ends it.
    fn toggle_mark(&mut self, id: &SharedString, cx: &mut Context<Self>) {
        let Some(marking) = self.marking.as_mut() else {
            return;
        };
        if !marking.ids.remove(id) {
            marking.ids.insert(id.clone());
        }
        cx.notify();
    }

    /// The marked messages, top to bottom.
    fn marked(&self, cx: &App) -> Vec<Bubble> {
        let Some(marking) = &self.marking else {
            return Vec::new();
        };
        self.log
            .read(cx)
            .items(self.pane)
            .iter()
            .filter_map(|item| match item {
                Item::Bubble(bubble) if marking.holds(&bubble.id) => Some(bubble.as_ref().clone()),
                _ => None,
            })
            .collect()
    }

    /// The marked messages' text, ready to paste.
    pub(super) fn copy_marked(&mut self, cx: &mut Context<Self>) {
        let marked = self.marked(cx);
        let chat = self
            .log
            .read(cx)
            .open_chat(self.pane)
            .map_or_default(|chat| chat.title.clone());
        let parts: Vec<(&Bubble, &str)> = marked
            .iter()
            .filter_map(|bubble| Some((bubble, text_of(bubble)?)))
            .collect();
        if let Some(text) = transcript(&parts, |bubble| author_name(bubble, &chat, cx)) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        self.end_marking(cx);
    }

    /// Stars them all, or unstars them when all are starred already.
    fn star_marked(&mut self, cx: &mut Context<Self>) {
        let marked = self.marked(cx);
        let star = !marked.iter().all(|bubble| bubble.starred);
        self.log.update(cx, |log, cx| {
            for bubble in marked.iter().filter(|bubble| bubble.starred != star) {
                let sender = bubble.participant.clone();
                log.set_starred(
                    self.pane,
                    bubble.id.to_string(),
                    bubble.from_me,
                    sender.as_ref(),
                    star,
                    cx,
                );
            }
        });
        self.end_marking(cx);
    }

    /// Forwards the marked messages in the order they show, an album
    /// as each of its pictures and videos in turn. What cannot be
    /// sent on (deleted, a call, what opens only once) is left out.
    fn forward_marked(&mut self, cx: &mut Context<Self>) {
        let mut forwarded = Vec::new();
        for bubble in self.marked(cx).iter().filter(|b| b.forwardable()) {
            forwarded.push(bubble.forwarded());
            forwarded.extend(bubble.album.iter().map(|media| Forwarded {
                forward: natizap_protocol::Forward {
                    kind: media.fetch.kind,
                    text: None,
                    media: Some(media.fetch.media.clone()),
                    extra: None,
                },
                file: media.file.clone(),
                view_once: media.fetch.view_once,
            }));
        }
        MessageLog::request_forward(&self.log, forwarded, cx);
        self.end_marking(cx);
    }

    /// Downloads every marked attachment not on disk yet, albums
    /// included, as a press on each would: whatever the automatic
    /// rules say. What opens only once has no attachment here and is
    /// never fetched this way.
    fn download_marked(&mut self, cx: &mut Context<Self>) {
        let fetches: Vec<_> = self
            .marked(cx)
            .iter()
            .flat_map(|bubble| bubble.media.iter().chain(&bubble.album))
            .filter(|media| !media.fetch.view_once)
            .filter(|media| media.file.as_deref().is_none_or(|file| !file.exists()))
            .map(|media| media.fetch.clone())
            .collect();
        self.log.update(cx, |log, cx| {
            for fetch in fetches {
                log.download_press(fetch, cx);
            }
        });
        self.end_marking(cx);
    }

    /// Opens the export dialog for just the marked messages, an
    /// album's pictures and videos with their head. A locked chat's
    /// dialog refuses, as exporting the whole chat does.
    fn export_marked(&mut self, cx: &mut Context<Self>) {
        let ids: HashSet<String> = self
            .marked(cx)
            .iter()
            .flat_map(|bubble| {
                std::iter::once(bubble.id.to_string())
                    .chain(bubble.album.iter().map(|m| m.fetch.message_id.clone()))
            })
            .collect();
        self.end_marking(cx);
        self.export_selected(ids, cx);
    }

    /// Deletes the marked messages: for everyone where that is
    /// allowed (this account's own, not deleted, WhatsApp took them)
    /// when `for_everyone` was chosen, and for this account alone
    /// for the rest either way.
    fn delete_marked(&mut self, for_everyone: bool, cx: &mut Context<Self>) {
        let marked = self.marked(cx);
        let admin = self.own_admin(cx);
        self.log.update(cx, |log, cx| {
            for bubble in marked {
                let id = bubble.id.to_string();
                if for_everyone && can_delete_for_everyone(&bubble, admin) {
                    log.delete_for_everyone(
                        self.pane,
                        id,
                        bubble.from_me,
                        bubble.participant.as_ref(),
                        cx,
                    );
                } else {
                    log.delete_for_me(
                        self.pane,
                        id,
                        bubble.from_me,
                        bubble.participant.as_ref(),
                        cx,
                    );
                }
            }
        });
        self.end_marking(cx);
    }

    /// `row`, the message `id` as the list draws it, with a round check
    /// before it while choosing; a click anywhere on it marks or unmarks
    /// it instead of doing what it would.
    pub(super) fn markable(
        row: AnyElement,
        id: &SharedString,
        marked: bool,
        view: &WeakEntity<Self>,
        theme: Theme,
    ) -> AnyElement {
        let (view, id) = (view.clone(), id.clone());
        div()
            .w_full()
            .flex()
            .items_center()
            .gap_3()
            .pl_2()
            .rounded_lg()
            .cursor_pointer()
            .when(marked, |row| row.bg(theme.selection))
            // Caught on the way down, so links, media and menus inside the
            // message do not take the click.
            .capture_any_mouse_down(move |event, _, cx| {
                cx.stop_propagation();
                if event.button == MouseButton::Left {
                    let _ = view.update(cx, |view, cx| view.toggle_mark(&id, cx));
                }
            })
            .child(check(marked, theme))
            .child(div().flex_1().min_w_0().child(row))
            .into_any_element()
    }

    /// The bar in place of the composer while choosing.
    pub(super) fn marking_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        let marking = self.marking.as_ref()?;
        let theme = *cx.theme();
        let marked = self.marked(cx);
        let any_text = marked.iter().any(|bubble| text_of(bubble).is_some());
        let remaining = marked
            .iter()
            .flat_map(|bubble| bubble.media.iter().chain(&bubble.album))
            .filter(|media| {
                !media.fetch.view_once && media.file.as_deref().is_none_or(|file| !file.exists())
            })
            .count();
        let loaded = self
            .log
            .read(cx)
            .items(self.pane)
            .iter()
            .filter(|item| matches!(item, Item::Bubble(_)))
            .count();
        let action = |id: &'static str, icon: Icon, tip: SharedString| {
            Button::new(id)
                .icon(icon)
                .variant(ButtonVariant::Ghost)
                .round()
                .tooltip(tip)
        };
        Some(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap_2()
                .px_4()
                .py_3()
                .bg(rgb(theme.panel))
                .border_t_1()
                .border_color(rgb(theme.line))
                .child(
                    action("marking-close", Icon::Close, cx.tr("Cancel").into()).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.end_marking(cx);
                        }),
                    ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(14.0))
                        .text_color(rgb(theme.text))
                        .child(match marking.ids.len() {
                            1 => cx.tr("1 selected").to_owned(),
                            count => {
                                fill(cx.tr("{count} selected"), &[("count", &count.to_string())])
                            }
                        }),
                )
                .when(marking.ids.len() < loaded, |bar| {
                    bar.child(
                        Button::new("marking-all")
                            .label(cx.tr("Select all"))
                            .variant(ButtonVariant::Ghost)
                            .on_click(cx.listener(|this, _, _, cx| this.mark_all(true, cx))),
                    )
                })
                .when(!marking.ids.is_empty(), |bar| {
                    bar.child(
                        Button::new("marking-none")
                            .label(cx.tr("Select none"))
                            .variant(ButtonVariant::Ghost)
                            .on_click(cx.listener(|this, _, _, cx| this.mark_all(false, cx))),
                    )
                })
                .when(any_text, |bar| {
                    bar.child(
                        action("marking-copy", Icon::Copy, cx.tr("Copy").into())
                            .on_click(cx.listener(|this, _, _, cx| this.copy_marked(cx))),
                    )
                })
                .when(!marked.is_empty(), |bar| {
                    bar.child(
                        action("marking-star", Icon::Star, cx.tr("Star").into())
                            .on_click(cx.listener(|this, _, _, cx| this.star_marked(cx))),
                    )
                })
                .when(remaining > 0, |bar| {
                    bar.child(
                        action(
                            "marking-download",
                            Icon::Download,
                            fill(
                                cx.tr("Download all ({count} remaining) to download folder"),
                                &[("count", &remaining.to_string())],
                            )
                            .into(),
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.download_marked(cx))),
                    )
                })
                .when(!marked.is_empty(), |bar| {
                    bar.child(
                        action(
                            "marking-topic",
                            Icon::Summary,
                            cx.tr("Save to wallet").into(),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            let marked = this.marked(cx);
                            if let Some(first) = marked.first() {
                                let chat = first.chat.clone();
                                // Each marked bubble is one
                                // group: an album saves as one
                                // wallet item (fix508).
                                let ids: Vec<Vec<String>> = marked
                                    .iter()
                                    .map(|bubble| {
                                        std::iter::once(bubble.id.to_string())
                                            .chain(
                                                bubble
                                                    .album
                                                    .iter()
                                                    .map(|media| {
                                                        media.fetch.message_id.clone()
                                                    }),
                                            )
                                            .collect()
                                    })
                                    .collect();
                                this.marking = None;
                                this.open_topic_picker(chat, ids, cx);
                            }
                        })),
                    )
                    .child(
                        action("marking-forward", Icon::Forward, cx.tr("Forward").into())
                            .on_click(cx.listener(|this, _, _, cx| this.forward_marked(cx))),
                    )
                    .child(
                        action(
                            "marking-export",
                            Icon::Archive,
                            cx.tr("Export selected").into(),
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.export_marked(cx))),
                    )
                    .child(
                        action("marking-delete", Icon::Trash, cx.tr("Delete").into()).on_click(
                            cx.listener(|this, _, _, cx| {
                                if let Some(marking) = this.marking.as_mut() {
                                    marking.deleting = true;
                                    cx.notify();
                                }
                            }),
                        ),
                    )
                }),
        )
    }

    /// Asks how to delete the marked messages: for everyone is
    /// offered when any of them may go that way, and then only those
    /// do; the rest are deleted for this account alone.
    pub(super) fn marking_dialog(&self, cx: &mut Context<Self>) -> Option<AlertDialog> {
        if !self.marking.as_ref()?.deleting {
            return None;
        }
        let marked = self.marked(cx);
        let admin = self.own_admin(cx);
        let view = cx.weak_entity();
        let close = {
            let view = view.clone();
            move |_: &mut Window, cx: &mut App| {
                let _ = view.update(cx, |view, cx| {
                    if let Some(marking) = view.marking.as_mut() {
                        marking.deleting = false;
                        cx.notify();
                    }
                });
            }
        };
        let all_mine = !marked.is_empty()
            && marked
                .iter()
                .all(|bubble| can_delete_for_everyone(bubble, admin));
        let any_mine = marked
            .iter()
            .any(|bubble| can_delete_for_everyone(bubble, admin));
        let title = match marked.len() {
            1 => cx.tr("Delete message?").to_owned(),
            count => fill(
                cx.tr("Delete {count} messages?"),
                &[("count", &count.to_string())],
            ),
        };
        let mut dialog = AlertDialog::new(title, close.clone())
            .description(cx.tr(if all_mine {
                "Delete them for everyone in this chat, or only from your devices."
            } else if any_mine {
                "Yours can be deleted for everyone; the rest are deleted only from your devices."
            } else {
                "They are deleted from your devices; others still see them."
            }))
            .action(cx.tr("Cancel"), ButtonVariant::Ghost, close);
        {
            let view = view.clone();
            dialog = dialog.action(
                cx.tr("Delete for me"),
                ButtonVariant::Secondary,
                move |_, cx| {
                    let _ = view.update(cx, |view, cx| view.delete_marked(false, cx));
                },
            );
        }
        if any_mine {
            dialog = dialog.action(
                cx.tr("Delete for everyone"),
                ButtonVariant::Danger,
                move |_, cx| {
                    let _ = view.update(cx, |view, cx| view.delete_marked(true, cx));
                },
            );
        }
        Some(dialog)
    }
}

/// A round check: filled in the accent when marked.
fn check(marked: bool, theme: Theme) -> Div {
    div()
        .size(px(20.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .border_2()
        .border_color(rgb(if marked { theme.accent } else { theme.muted }))
        .when(marked, |check| {
            check.bg(rgb(theme.accent)).child(
                svg()
                    .path(Icon::Check.path())
                    .size(px(12.0))
                    .text_color(rgb(theme.accent_ink)),
            )
        })
}

/// Whether `bubble` may be deleted for everyone: this account's own, or
/// another member's where this account is a group admin (fix353b), not
/// deleted already, and WhatsApp took it.
fn can_delete_for_everyone(bubble: &Bubble, admin: bool) -> bool {
    (bubble.from_me || admin)
        && !matches!(bubble.body, Body::Deleted)
        && bubble.delivery != Delivery::Failed
}

impl ConversationView {
    /// Whether this account is an admin of the open chat, where it is a
    /// group: what lets it delete another member's message for everyone
    /// (fix353b).
    pub(super) fn own_admin(&self, cx: &Context<Self>) -> bool {
        self.log
            .read(cx)
            .group(self.pane)
            .is_some_and(|group| group.own_admin)
    }
}
