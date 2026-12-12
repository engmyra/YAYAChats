//! Going back past the messages a chat shows: the next ones kept on this
//! computer as the list reaches its top, then, once there are no more,
//! those the phone still has, asked for with a click.

use std::time::Duration;

use gpui::{Context, SharedString};
use natizap_protocol::ChatId;

use super::pane::Thread;
use super::{Input, MessageLog, Pane};
use crate::items::Item;

/// Where a chat's messages before those it shows are.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Older {
    /// Kept on this computer: shown on the way back.
    #[default]
    Stored,
    /// Not here: only the phone may still have them.
    OnPhone,
}

/// What going further back in a chat would do now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Earlier {
    /// Show more of the messages kept here.
    Stored,
    /// Ask the phone for more.
    OnPhone,
    /// The phone was asked and has not answered yet.
    Asking,
}

/// How long the phone has to answer before it can be asked again: it may
/// be off, or have nothing older to send, and then it never answers.
const PHONE_WAIT: Duration = Duration::from_secs(20);

/// What was asked for, and the oldest message shown when it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct GoingBack {
    asked: Older,
    oldest: Option<SharedString>,
}

impl Thread {
    /// Settles a request for older messages once the rows read again show
    /// them: the store's at once, the phone's only once a message older
    /// than the oldest shown arrived.
    pub(super) fn settle_going_back(&mut self) {
        let done = self.going_back.as_ref().is_some_and(|going| {
            going.asked == Older::Stored || going.oldest != oldest_shown(&self.items)
        });
        if done {
            self.going_back = None;
        }
    }
}

/// A chat showing no messages: still reading, or read and empty,
/// with what asking for its history would do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Blank {
    Loading,
    /// Reading took too long: offer a retry, never load forever,
    /// and say what the store and queues look like.
    Stuck(Option<SharedString>),
    Empty(Earlier, Option<SharedString>),
}

impl MessageLog {
    /// `pane`'s chat when it shows nothing, so the pane says why
    /// instead of standing blank.
    pub(crate) fn blank(&self, pane: Pane) -> Option<Blank> {
        let thread = self.threads.get(&pane)?;
        if !thread.items.is_empty() {
            return None;
        }
        Some(if thread.loaded {
            Blank::Empty(
                self.earlier(pane).unwrap_or(Earlier::OnPhone),
                thread.ask_diag.clone(),
            )
        } else if thread.load_stuck {
            Blank::Stuck(thread.load_diag.clone())
        } else {
            Blank::Loading
        })
    }

    /// The connection is back: chats standing empty ask the phone
    /// for their history again, the first ask having gone nowhere.
    pub(super) fn retry_blank(&mut self, cx: &mut Context<Self>) {
        let panes: Vec<Pane> = self
            .threads
            .iter()
            .filter(|(_, thread)| {
                thread.loaded && thread.items.is_empty() && thread.going_back.is_none()
            })
            .map(|(pane, _)| *pane)
            .collect();
        for pane in panes {
            self.go_back(pane, cx);
        }
    }

    /// What going further back in `pane`'s chat would do now.
    pub(crate) fn earlier(&self, pane: Pane) -> Option<Earlier> {
        let thread = self.threads.get(&pane)?;
        Some(match (&thread.going_back, thread.older) {
            (
                Some(GoingBack {
                    asked: Older::OnPhone,
                    ..
                }),
                _,
            ) => Earlier::Asking,
            (_, Older::Stored) => Earlier::Stored,
            (_, Older::OnPhone) => Earlier::OnPhone,
        })
    }

    /// Shows `pane`'s chat further back: the next messages kept here, or
    /// else those the phone sends when asked. Asking again while the last
    /// request is under way does nothing.
    pub(crate) fn go_back(&mut self, pane: Pane, cx: &mut Context<Self>) {
        let Some(thread) = self.threads.get_mut(&pane) else {
            return;
        };
        if thread.going_back.is_some() {
            return;
        }
        let going = GoingBack {
            asked: thread.older,
            oldest: oldest_shown(&thread.items),
        };
        thread.going_back = Some(going.clone());
        if going.asked == Older::OnPhone && thread.items.is_empty() {
            thread.ask_diag = Some(
                format!(
                    "History request {} sent to your phone; waiting for its answer.",
                    thread.auto_asked.max(1)
                )
                .into(),
            );
        }
        self.send_input(Input::Older(pane));
        if going.asked == Older::OnPhone {
            cx.spawn(async move |log, cx| {
                cx.background_executor().timer(PHONE_WAIT).await;
                let _ = log.update(cx, |log, cx| {
                    let Some(thread) = log.threads.get_mut(&pane) else {
                        return;
                    };
                    if thread.going_back.as_ref() == Some(&going) {
                        thread.going_back = None;
                        // Still empty and unanswered: ask again, a
                        // few times, instead of standing on the card
                        // forever. The phone may have been busy with
                        // the initial sync when first asked.
                        if thread.items.is_empty() && thread.auto_asked < 3 {
                            thread.auto_asked += 1;
                            thread.ask_diag = Some(
                                format!(
                                    "No answer yet; asking again (attempt {}).",
                                    thread.auto_asked
                                )
                                .into(),
                            );
                            log.go_back(pane, cx);
                        } else if thread.items.is_empty() {
                            thread.ask_diag = Some(
                                "Your phone has not sent this chat's history. \
                                 Keep WhatsApp open on the phone, then press \
                                 Load earlier history."
                                    .into(),
                            );
                            cx.notify();
                        } else {
                            cx.notify();
                        }
                    }
                });
            })
            .detach();
        }
        cx.notify();
    }

    /// Goes back in `chat`'s conversation, wherever it is open: the next
    /// messages kept here, or else those the phone sends when asked.
    pub fn load_earlier(&mut self, chat: &ChatId, cx: &mut Context<Self>) {
        let pane = self
            .threads
            .iter()
            .find(|(_, thread)| thread.open.id == *chat)
            .map(|(pane, _)| *pane);
        if let Some(pane) = pane {
            self.go_back(pane, cx);
        }
    }

    /// The phone could not be asked for `chat`'s older messages: the user
    /// may ask again at once rather than wait for an answer never coming.
    pub(super) fn phone_refused(&mut self, chat: &ChatId, cx: &mut Context<Self>) {
        for thread in self.threads.values_mut() {
            let asked_phone = thread
                .going_back
                .as_ref()
                .is_some_and(|going| going.asked == Older::OnPhone);
            if asked_phone && thread.open.addresses.contains(chat) {
                thread.going_back = None;
                thread.ask_diag = Some(
                    "The history request could not be sent. Check the \
                     connection, then press Load earlier history."
                        .into(),
                );
                cx.notify();
            }
        }
    }
}

fn oldest_shown(items: &[Item]) -> Option<SharedString> {
    items.iter().find_map(|item| match item {
        Item::Bubble(bubble) => Some(bubble.id.clone()),
        Item::Day(_) => None,
    })
}
