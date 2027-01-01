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

/// Pages of 50 a manual recovery pages back: deep enough to
/// reach a gap from earlier in a busy chat's day.
const MANUAL_RECOVERY_PAGES: u32 = 10;

/// Pages of 50 a today-only sync (fix563) may page back before
/// it stops anyway: 1,000 messages of one chat in one day is
/// past any real gap, and the floor normally stops it first.
const TODAY_SYNC_PAGES: u32 = 20;

/// Pages of 50 an entire-chat recovery (fix565) may page back:
/// a safety cap of a million messages, far past any real chat;
/// the phone running out of older messages stops it first.
const ENTIRE_RECOVERY_PAGES: u32 = 20_000;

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

impl MessageLog {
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

    /// Word on the last history ask for `pane`'s blank chat.
    pub(crate) fn ask_diag(&self, pane: Pane) -> Option<SharedString> {
        self.threads.get(&pane).and_then(|t| t.ask_diag.clone())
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
                        // few times, instead of standing blank
                        // forever. The phone may have been busy
                        // with the initial sync when first asked.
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
                            thread.ask_diag = None;
                            thread.auto_asked = 0;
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

    /// Recovers `chat`'s missing messages, wherever it is open:
    /// lost media bubbles rebuild from the index on disk, and
    /// the phone is asked for the recent page, paging back
    /// deeper than the automatic ask on opening. Nothing is
    /// resent; what already stands dedupes on filing.
    pub fn recover_missing(&mut self, chat: &ChatId, cx: &mut Context<Self>) {
        let pane = self
            .threads
            .iter()
            .find(|(_, thread)| thread.open.id == *chat || thread.open.addresses.contains(chat))
            .map(|(pane, _)| *pane);
        if pane.is_none() {
            // Never silent: a recover that finds no open thread
            // did nothing, and the log must say so.
            natizap_ui::log_note(&format!(
                "history recovery: manual recover found no open chat for {}",
                chat.as_str()
            ));
        }
        if let Some(pane) = pane {
            if let Some(thread) = self.threads.get(&pane) {
                let open = thread.open.clone();
                self.rebuild_indexed_forced(&open, true);
            }
            natizap_ui::log_note(&format!(
                "history recovery: manual recover chat={}",
                chat.as_str()
            ));
            self.send_input(Input::Recover(pane, MANUAL_RECOVERY_PAGES, 0));
            cx.notify();
        }
    }

    /// Recovers the entire history of `chat`, wherever it is
    /// open (fix565): the phone is asked for this chat only,
    /// paging back to its first message. Every page is
    /// compared against the store as it files — a message
    /// already here stands as it is (filing never overwrites
    /// its text or deleted flag), only new ones are added,
    /// and delete/edit changes in the pages are not applied,
    /// so nothing current is lost. No other chat is asked
    /// for, and other chats carried in a page are not filed.
    pub fn recover_entire(&mut self, chat: &ChatId, cx: &mut Context<Self>) {
        let pane = self
            .threads
            .iter()
            .find(|(_, thread)| thread.open.id == *chat || thread.open.addresses.contains(chat))
            .map(|(pane, _)| *pane);
        if pane.is_none() {
            natizap_ui::log_note(&format!(
                "history recovery: entire recover found no open chat for {}",
                chat.as_str()
            ));
        }
        if let Some(pane) = pane {
            if let Some(thread) = self.threads.get(&pane) {
                let open = thread.open.clone();
                self.rebuild_indexed_forced(&open, true);
            }
            natizap_ui::log_note(&format!(
                "history recovery: entire recover chat={} (this chat only, add new only)",
                chat.as_str()
            ));
            self.send_input(Input::Recover(pane, ENTIRE_RECOVERY_PAGES, -1));
            cx.notify();
        }
    }

    /// Syncs only today's messages of `chat`, wherever it is
    /// open (fix563): like a fresh link's recent sync, but for
    /// this one chat and this one day — the phone is asked for
    /// the recent page and paged back until a page reaches
    /// before local midnight, then the chain stops by itself.
    /// Messages before today in that last page are not filed,
    /// and no other chat is asked for. What already stands
    /// dedupes on filing; nothing is resent.
    pub fn sync_today(&mut self, chat: &ChatId, cx: &mut Context<Self>) {
        let pane = self
            .threads
            .iter()
            .find(|(_, thread)| thread.open.id == *chat || thread.open.addresses.contains(chat))
            .map(|(pane, _)| *pane);
        if pane.is_none() {
            natizap_ui::log_note(&format!(
                "history recovery: today sync found no open chat for {}",
                chat.as_str()
            ));
        }
        if let Some(pane) = pane {
            let floor = today_floor();
            natizap_ui::log_note(&format!(
                "history recovery: today sync chat={} floor={floor}",
                chat.as_str()
            ));
            self.send_input(Input::Recover(pane, TODAY_SYNC_PAGES, floor));
            cx.notify();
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
                    "The history request could not be sent. Check the connection, \
                     then press Load earlier history."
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
        Item::Day(_) | Item::PinnedNotice(_) | Item::Note(_) => None,
    })
}

/// Local midnight at the start of today, as a Unix second:
/// the floor a today-only sync (fix563) stops at.
fn today_floor() -> i64 {
    use chrono::TimeZone as _;
    let now = chrono::Local::now();
    now.date_naive()
        .and_hms_opt(0, 0, 0)
        .and_then(|midnight| chrono::Local.from_local_datetime(&midnight).earliest())
        .map_or(now.timestamp() - 86_400, |midnight| midnight.timestamp())
}
