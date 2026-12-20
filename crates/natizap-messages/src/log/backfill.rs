//! Background download of old media: after linking, a restore or a
//! history sync, the attachments already filed in the store start
//! downloading on their own, newest first, a page at a time, under
//! the same automatic-download rules as a live arrival — account
//! switch and kind, per-chat Always/Never, archived hold, age
//! window and size limit. No chat needs opening for its old media
//! to arrive; a chat the rules say no to still waits for a press.
//!
//! The scan feeds the ordinary background queue (two at once, a
//! rest when WhatsApp says Busy) and never queues more than a
//! handful ahead, so thousands of old files neither flood the
//! Downloads page nor sit in memory as fetches. It is restart
//! safe by construction: a file that landed is recorded in the
//! store, the scan's query skips recorded files, and a fresh run
//! simply scans again and queues what is still missing.

use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

use gpui::{AppContext as _, Context};

use super::{MessageLog, Then};
use crate::media::{Fetch, fetch_on_sight};
use crate::store::MessageStore;

/// Rows read from the store per page. Each row carries its
/// thumbnail, so a page stays small; the feeder asks for the next
/// only once this one is dealt with.
const PAGE: usize = 50;
/// How far ahead of the background queue the scan queues: the two
/// running plus a few waiting, so the queue never starves between
/// pages and never holds a history's worth of jobs.
const AHEAD: usize = 8;
/// How long the feeder waits while the queue is full, or while
/// history is still filing before a rescan.
const WAIT: Duration = Duration::from_secs(2);
/// A history sync files chunk after chunk; a rescan waits for a
/// quiet spell this long so it runs once over the settled store,
/// not once per chunk.
const QUIET: Duration = Duration::from_secs(30);

/// The old-media scan's state, kept with the log.
#[derive(Debug, Default)]
pub(super) struct Backfill {
    /// A scan is wanted (connected, history filed, settings
    /// loosened) but may still be waiting for the chat rules.
    wanted: bool,
    /// The chat list has handed over its download rules at least
    /// once: scanning before that would judge every chat by the
    /// account setting alone and queue a Never chat's media.
    rules_ready: bool,
    /// The feeder task is running.
    active: bool,
    /// History filed since the scan last reached the oldest row:
    /// one more pass is owed once it settles.
    dirty: bool,
    /// When history last filed, for the quiet spell.
    filed_at: Option<Instant>,
    /// Where the scan stands: the last row read, newest first.
    cursor: Option<(i64, String)>,
    /// Every row is read; only a dirty rescan remains.
    exhausted: bool,
    /// This page's candidates not yet offered to the queue.
    pending: VecDeque<Fetch>,
    /// Message ids this run has already judged, so a rescan (a
    /// reconnect, a settled history sync) queues nothing twice and
    /// a file the rules refused is not re-judged every pass. A
    /// settings change clears it: what was refused may now go.
    pub(super) seen: HashSet<String>,
    /// Counts for the log: rows read, queued to download, and
    /// passed over (on disk, indexed, stopped, gone, failed, or
    /// the rules said no).
    scanned: usize,
    queued: usize,
    skipped: usize,
    /// Pages read this pass, for a progress line now and then.
    pages: usize,
}

/// What the feeder does next.
enum Step {
    /// Read the next page after this cursor.
    Read(Option<(i64, String)>),
    /// Wait a moment: queue full, or history still filing.
    Wait,
    /// Nothing left to do; the feeder ends.
    Done,
}

impl MessageLog {
    /// The connection is up (a fresh link, a reconnect, a start):
    /// old media still missing starts downloading in the
    /// background, under the automatic-download rules.
    pub(super) fn backfill_wanted(&mut self, cx: &mut Context<Self>) {
        self.backfill.wanted = true;
        self.start_backfill(cx);
    }

    /// A history chunk was filed: rows the scan already passed may
    /// hold media it never saw, so one more pass is owed once the
    /// sync settles.
    pub(super) fn backfill_history_filed(&mut self, cx: &mut Context<Self>) {
        self.backfill.wanted = true;
        self.backfill.dirty = true;
        self.backfill.filed_at = Some(Instant::now());
        self.start_backfill(cx);
    }

    /// The chat rules are in: a scan waiting on them may start.
    pub(super) fn backfill_rules_ready(&mut self, cx: &mut Context<Self>) {
        self.backfill.rules_ready = true;
        self.start_backfill(cx);
    }

    /// The automatic-download settings changed: what the rules
    /// refused before may go now, so the next pass judges afresh.
    pub(super) fn backfill_settings_changed(&mut self, cx: &mut Context<Self>) {
        self.backfill.seen.clear();
        self.backfill.wanted = true;
        self.backfill.dirty = true;
        self.backfill.filed_at = None;
        self.start_backfill(cx);
    }

    fn start_backfill(&mut self, cx: &mut Context<Self>) {
        if self.backfill.active || !self.backfill.wanted || !self.backfill.rules_ready {
            return;
        }
        self.backfill.active = true;
        let path = self.store_path.clone();
        cx.spawn(async move |this, cx| {
            loop {
                let step = this.update(cx, |log, cx| log.backfill_step(cx));
                match step {
                    Ok(Step::Read(cursor)) => {
                        let path = path.clone();
                        let page = cx
                            .background_spawn(async move {
                                MessageStore::open_reading(&path).and_then(|store| {
                                    let total = if cursor.is_none() {
                                        store.undownloaded_media_count().ok()
                                    } else {
                                        None
                                    };
                                    store
                                        .undownloaded_media(cursor.as_ref(), PAGE)
                                        .map(|rows| (rows, total))
                                })
                            })
                            .await;
                        let fed = this.update(cx, |log, cx| log.backfill_page(page, cx));
                        if fed.is_err() {
                            break;
                        }
                    }
                    Ok(Step::Wait) => {
                        cx.background_executor().timer(WAIT).await;
                    }
                    Ok(Step::Done) | Err(_) => break,
                }
            }
        })
        .detach();
    }

    /// Offers this page's candidates to the background queue while
    /// it has room, then says what the feeder does next.
    fn backfill_step(&mut self, cx: &mut Context<Self>) -> Step {
        // One at a time against the queue's real depth: a candidate
        // the rules refuse takes no slot, so a page of refusals is
        // judged at once, not eight per wait.
        while self.background.waiting.len() + self.background.running < AHEAD {
            let Some(fetch) = self.backfill.pending.pop_front() else {
                break;
            };
            self.backfill_offer(fetch, cx);
        }
        if !self.backfill.pending.is_empty() {
            // The queue is full; the rest of the page waits here,
            // not in the Downloads page.
            return Step::Wait;
        }
        if !self.backfill.exhausted {
            return Step::Read(self.backfill.cursor.clone());
        }
        if self.backfill.dirty {
            // One more pass over the settled store, once history
            // has been quiet a spell. A settings change owes its
            // pass at once (`filed_at` cleared there).
            if self
                .backfill
                .filed_at
                .is_some_and(|at| at.elapsed() < QUIET)
            {
                return Step::Wait;
            }
            self.backfill.dirty = false;
            self.backfill.filed_at = None;
            self.backfill.exhausted = false;
            self.backfill.cursor = None;
            self.backfill.pages = 0;
            return Step::Read(None);
        }
        self.backfill.active = false;
        self.backfill.wanted = false;
        tracing::info!(
            scanned = self.backfill.scanned,
            queued = self.backfill.queued,
            skipped = self.backfill.skipped,
            "old media scan done: missing media queued under the download settings"
        );
        Step::Done
    }

    /// One candidate from the scan: on disk or indexed settles
    /// without a download, stopped/gone/failed rests, and the
    /// automatic-download rules decide the rest exactly as for a
    /// live arrival. View-once and expired links never reach here
    /// (`fetch_on_sight` and the store query leave them out).
    fn backfill_offer(&mut self, fetch: Fetch, cx: &mut Context<Self>) {
        if !self.backfill.seen.insert(fetch.message_id.clone()) {
            self.backfill.skipped += 1;
            return;
        }
        if self.stopped.contains(&fetch.message_id)
            || self.is_gone(&fetch.message_id)
            || self.is_resting(&fetch.message_id)
            || self.failed.fetches.contains(&fetch.message_id)
            || self.fetching.contains_key(&fetch.message_id)
        {
            self.backfill.skipped += 1;
            return;
        }
        if self.reconcile_saved(&fetch, cx) {
            self.backfill.skipped += 1;
            return;
        }
        if self.starts_on_its_own(&fetch.origin.chat.clone(), &fetch, cx) {
            self.backfill.queued += 1;
            self.fetch(fetch, Then::Keep, cx);
        } else {
            self.backfill.skipped += 1;
        }
    }

    /// A page read from the store: its candidates join the feeder,
    /// newest first as read.
    fn backfill_page(
        &mut self,
        page: rusqlite::Result<(Vec<crate::message::Message>, Option<usize>)>,
        cx: &mut Context<Self>,
    ) {
        let (rows, total) = match page {
            Ok(page) => page,
            Err(error) => {
                // The store could not be read (a restore mid-swap,
                // a locked file): end this pass quietly; the next
                // connection or history chunk asks again.
                tracing::warn!(%error, "old media scan could not read the store");
                self.backfill.active = false;
                self.backfill.wanted = false;
                self.backfill.dirty = false;
                return;
            }
        };
        if let Some(total) = total {
            tracing::info!(
                candidates = total,
                "old media scan: media not downloaded yet, newest first, \
                 under the download settings"
            );
        }
        self.backfill.scanned += rows.len();
        self.backfill.pages += 1;
        if rows.len() < PAGE {
            self.backfill.exhausted = true;
        }
        if let Some(last) = rows.last() {
            self.backfill.cursor = Some((last.sent_at, last.id.clone()));
        }
        self.backfill.pending.extend(fetch_on_sight(&rows));
        if self.backfill.pages % 20 == 0 {
            tracing::info!(
                scanned = self.backfill.scanned,
                queued = self.backfill.queued,
                skipped = self.backfill.skipped,
                "old media scan progress"
            );
        }
        cx.notify();
    }
}
