//! Choosing several chats at once: a swipe left on a row opens the
//! choosing, that chat already checked, and clicks then check and
//! uncheck instead of opening. A swipe right, Escape or the bar's
//! close leaves it. The bar archives or marks read everything
//! checked at once.

use std::collections::HashSet;
use std::time::Instant;

use gpui::prelude::*;
use gpui::{
    Context, Div, FontWeight, Modifiers, MouseButton, MouseMoveEvent, Pixels, Point, Window, div,
    px, rgb,
};
use natizap_protocol::{ChatAction, ChatId};
use natizap_ui::theme::Theme;
use natizap_ui::{Button, ButtonVariant, Icon, Tr as _, fill};

use super::ChatListView;
use super::folders::Folder;
use crate::list::ChatRow;

/// How far left or right a row must be dragged, horizontally and
/// clearly more sideways than up or down, before it counts as a
/// swipe rather than the start of a scroll or a chat drag.
const SWIPE: f32 = 40.0;

/// A row being dragged, watched for a swipe.
#[derive(Debug)]
pub(super) struct Swipe {
    chat: ChatId,
    start: Point<Pixels>,
    /// The swipe already fired, or the drag went up or down and is
    /// a scroll or a chat drag, never a swipe.
    settled: bool,
}

/// Which way a drag has swiped, if it has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Swiped {
    Left,
    Right,
    /// Mostly up or down: a scroll, not a swipe.
    Away,
    NotYet,
}

fn swiped(dx: f32, dy: f32) -> Swiped {
    if dy.abs() > 16.0 && dy.abs() >= dx.abs() {
        Swiped::Away
    } else if dx <= -SWIPE && dx.abs() > dy.abs() * 2.0 {
        Swiped::Left
    } else if dx >= SWIPE && dx.abs() > dy.abs() * 2.0 {
        Swiped::Right
    } else {
        Swiped::NotYet
    }
}

impl ChatListView {
    /// Whether several chats are being chosen.
    pub(super) fn choosing(&self) -> bool {
        self.choosing.is_some()
    }

    /// Whether `chat` is checked, while choosing.
    pub(super) fn chosen(&self, chat: &ChatId) -> Option<bool> {
        self.choosing.as_ref().map(|chosen| chosen.contains(chat))
    }

    /// Leaves the choosing, saying whether it was on: Escape, which
    /// the window answers wherever the keyboard is.
    pub fn cancel_choosing(&mut self, cx: &mut Context<Self>) -> bool {
        if self.choosing.take().is_some() {
            cx.notify();
            true
        } else {
            false
        }
    }

    /// A press on a row starts watching for a swipe.
    pub(super) fn swipe_down(&mut self, chat: ChatId, at: Point<Pixels>) {
        // A new press is its own gesture: a fired swipe before it
        // must not stop this drag or swallow its click.
        self.swipe_fired = None;
        self.swipe = Some(Swipe {
            chat,
            start: at,
            settled: false,
        });
    }

    /// The press let go: the watching ends. A swipe that fired
    /// keeps its moment, so the click the release may still make
    /// is not taken as a press on the row.
    pub(super) fn swipe_up(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A fast flick may release before any move was seen:
        // judge the release position before ending the watch.
        if let Some(swipe) = &self.swipe
            && !swipe.settled
        {
            let chat = swipe.chat.clone();
            let event = MouseMoveEvent {
                position: at,
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::default(),
            };
            self.swipe_move(&chat, &event, window, cx);
        }
        self.swipe = None;
    }

    /// Whether a click now is only the tail of a swipe that fired.
    pub(super) fn swipe_click(&mut self) -> bool {
        match self.swipe_fired.take() {
            Some(at) => at.elapsed().as_millis() < 400,
            None => false,
        }
    }

    /// A drag across a row: left opens the choosing with that chat
    /// checked (or checks it, already choosing), right leaves the
    /// choosing. Either way the chat drag the same movement started
    /// is stopped, so no chip follows the pointer.
    pub(super) fn swipe_move(
        &mut self,
        chat: &ChatId,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !event.dragging() {
            return;
        }
        let locked_shut = self.locked_shut_id(chat, cx);
        let Some(swipe) = &mut self.swipe else {
            return;
        };
        if swipe.chat != *chat {
            return;
        }
        if swipe.settled {
            // The chip may only have started after the swipe fired,
            // on the same movement: keep stopping it.
            if self.swipe_fired.is_some() {
                cx.stop_active_drag(window);
            }
            return;
        }
        let dx = f32::from(event.position.x - swipe.start.x);
        let dy = f32::from(event.position.y - swipe.start.y);
        match swiped(dx, dy) {
            Swiped::NotYet => {}
            Swiped::Away => swipe.settled = true,
            Swiped::Left if locked_shut => {
                // A shut locked chat is not chosen either: the bar
                // could archive it without the password.
                swipe.settled = true;
            }
            Swiped::Left => {
                swipe.settled = true;
                self.swipe_fired = Some(Instant::now());
                cx.stop_active_drag(window);
                self.choosing
                    .get_or_insert_with(HashSet::new)
                    .insert(chat.clone());
                cx.notify();
            }
            Swiped::Right => {
                // Right only cancels: away from the choosing a drag
                // right is a chat dragged to a pane, left alone.
                if self.choosing.is_some() {
                    swipe.settled = true;
                    self.swipe_fired = Some(Instant::now());
                    cx.stop_active_drag(window);
                    self.choosing = None;
                    cx.notify();
                }
            }
        }
    }

    /// A click while choosing checks or unchecks the chat instead
    /// of opening it.
    pub(super) fn toggle_chosen(&mut self, chat: &ChatId, cx: &mut Context<Self>) {
        if self.locked_shut_id(chat, cx) {
            return;
        }
        if let Some(chosen) = &mut self.choosing {
            if !chosen.remove(chat) {
                chosen.insert(chat.clone());
            }
            cx.notify();
        }
    }

    /// The bar over the list while choosing: how many are checked,
    /// checking every chat shown, archiving or marking read the
    /// checked ones, and leaving. `shown` are the rows on screen,
    /// for checking them all.
    pub(super) fn choosing_bar(
        &self,
        shown: &[ChatRow],
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let chosen = self.choosing.as_ref()?;
        let count = chosen.len();
        let shown_ids: Vec<ChatId> = shown
            .iter()
            .filter(|row| !self.locked_shut(row))
            .map(|row| row.id.clone())
            .collect();
        let all_shown = !shown_ids.is_empty() && shown_ids.iter().all(|id| chosen.contains(id));
        let archived = self.folder == Folder::Archive;
        Some(
            div()
                .mx_2()
                .mb_1()
                .px_2()
                .py_1()
                .flex()
                .items_center()
                .gap_1()
                .rounded_xl()
                .bg(rgb(theme.raised))
                .child(
                    Button::new("choosing-close")
                        .icon(Icon::Close)
                        .variant(ButtonVariant::Ghost)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.choosing = None;
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .child(fill(
                            cx.tr("{count} selected"),
                            &[("count", &count.to_string())],
                        )),
                )
                .when(!all_shown, |bar| {
                    bar.child(
                        Button::new("choosing-all")
                            .label(cx.tr("Select all"))
                            .variant(ButtonVariant::Ghost)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(chosen) = &mut this.choosing {
                                    chosen.extend(shown_ids.iter().cloned());
                                }
                                cx.notify();
                            })),
                    )
                })
                .when(count > 0, |bar| {
                    bar.child(
                        Button::new("choosing-archive")
                            .icon(Icon::Archive)
                            .label(cx.tr(if archived {
                                "Unarchive chat"
                            } else {
                                "Archive chat"
                            }))
                            .variant(ButtonVariant::Ghost)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.act_on_chosen(ChatAction::Archive(!archived), cx);
                            })),
                    )
                })
                .when(count > 0, |bar| {
                    bar.child(
                        Button::new("choosing-read")
                            .icon(Icon::Checks)
                            .label(cx.tr("Mark as read"))
                            .variant(ButtonVariant::Ghost)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.act_on_chosen(ChatAction::MarkRead(true), cx);
                            })),
                    )
                }),
        )
    }

    /// Applies `action` to every checked chat at once and leaves
    /// the choosing.
    fn act_on_chosen(&mut self, action: ChatAction, cx: &mut Context<Self>) {
        let Some(chosen) = self.choosing.take() else {
            return;
        };
        let list = self.list.read(cx);
        let rows: Vec<ChatRow> = [list.rows(), list.archived(), list.snoozed(), list.locked()]
            .into_iter()
            .flat_map(|rows| rows.iter())
            .filter(|row| chosen.contains(&row.id))
            .cloned()
            .collect();
        for row in &rows {
            list.act(row, action, cx);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_swipe_is_sideways_and_far_enough() {
        assert_eq!(swiped(-41.0, 0.0), Swiped::Left);
        assert_eq!(swiped(-60.0, 10.0), Swiped::Left);
        assert_eq!(swiped(41.0, -5.0), Swiped::Right);
        // Not far enough, or too much up and down for a swipe.
        assert_eq!(swiped(-39.0, 0.0), Swiped::NotYet);
        assert_eq!(swiped(-41.0, 30.0), Swiped::NotYet);
        // A scroll: mostly up or down, settled away from a swipe.
        assert_eq!(swiped(-10.0, 40.0), Swiped::Away);
        assert_eq!(swiped(5.0, -20.0), Swiped::Away);
    }
}
