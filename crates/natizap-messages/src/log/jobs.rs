//! The download queue as the Downloads page shows it: every attachment
//! downloading, waiting, paused or failed, and the actions on each.
//!
//! WhatsApp serves a whole file or nothing — there is no range to ask
//! for — so pausing stops a download and keeps its job, and resuming
//! starts the file again from the beginning. The page says so.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use gpui::Context;
use natizap_protocol::ContentKind;

use super::MessageLog;
use super::downloads::Then;
use crate::media::Fetch;

/// How often a running download's speed is sampled, and the page
/// redrawn with its progress.
const TICK: Duration = Duration::from_millis(500);
/// Failed jobs kept for the page; older ones fall off.
const FAILED_KEPT: usize = 50;
/// How long a failed job stays on the page before it expires off
/// it, refused ones included: a day to retry it by hand, then the
/// list clears itself. Expiring never retries the file; it stays
/// failed underneath until an explicit press asks again.
const FAILED_KEEP_FOR: i64 = 24 * 60 * 60;

/// Where a download job stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DownloadState {
    /// Downloading now.
    Active,
    /// Waiting its turn behind the background cap.
    Queued,
    /// Stopped by the user, its job kept: resuming restarts the file.
    Paused,
    /// It failed; retrying restarts the file.
    Failed,
}

/// One download job, as the Downloads page draws it.
#[derive(Debug, Clone)]
pub(crate) struct DownloadJob {
    /// The message the attachment came in.
    pub(crate) id: String,
    /// The file's name, as a save dialog would offer it.
    pub(crate) name: String,
    /// What kind of attachment it is.
    pub(crate) kind: ContentKind,
    /// The chat it came from.
    pub(crate) chat: String,
    /// The message's text or caption, shown under the file's name
    /// in the row's hover tooltip.
    pub(crate) caption: Option<String>,
    /// How many bytes the file has, when known.
    pub(crate) size: Option<u64>,
    /// How many bytes had arrived when last sampled; a paused job
    /// keeps what it had reached, though resuming restarts it.
    pub(crate) received: u64,
    /// Where it stands.
    pub(crate) state: DownloadState,
    /// Whether the user asked for it, rather than the automatic rules.
    pub(crate) manual: bool,
    /// Why it failed, for a failed job.
    pub(crate) error: Option<String>,
    /// When it failed, in Unix seconds, for a failed job.
    pub(crate) failed_at: Option<i64>,
    /// How fast it is arriving, in bytes a second, while active.
    pub(crate) speed: Option<f64>,
}

/// A job the queue remembers: what to fetch again on resume or retry,
/// and what the page shows meanwhile.
#[derive(Debug)]
pub(super) struct Job {
    fetch: Fetch,
    thens: Vec<Then>,
    chat: String,
    state: DownloadState,
    manual: bool,
    received: u64,
    error: Option<String>,
    failed_at: Option<i64>,
}

/// One active download's speed, sampled on the tick.
#[derive(Debug)]
struct Sample {
    received: u64,
    at: Instant,
    /// The smoothed rate, bytes a second.
    ema: f64,
}

/// Every job the queue remembers, in the order they arrived.
#[derive(Debug, Default)]
pub(super) struct Jobs {
    records: HashMap<String, Job>,
    order: VecDeque<String>,
    samples: HashMap<String, Sample>,
    /// Whether the speed tick is already running.
    ticking: bool,
    /// Presses waiting for a free press slot, in the order they were
    /// pressed. They wait apart from the automatic queue, so neither cap
    /// can hold the other up.
    pub(super) manual_waiting: VecDeque<(Fetch, Then)>,
    /// Whether the failed-entry expiry timer is already running.
    expiry_scheduled: bool,
}

impl MessageLog {
    /// Every download job — active, queued, paused and failed — in
    /// arrival order. What opens only once is never listed: its name
    /// and chat are the sender's to keep private.
    pub(crate) fn download_jobs(&self) -> Vec<DownloadJob> {
        self.jobs
            .order
            .iter()
            .filter_map(|id| self.jobs.records.get(id).map(|job| (id, job)))
            .filter(|(id, job)| {
                // A failure the connection's return already cleared,
                // or one that sat failed past its day, is no longer
                // the page's to show.
                job.state != DownloadState::Failed
                    || (self.failed.fetches.contains(*id) && !failed_expired(job.failed_at, now()))
            })
            .map(|(id, job)| {
                let received = self
                    .receiving
                    .get(id)
                    .map_or(job.received, |(received, _)| received.bytes());
                DownloadJob {
                    id: id.clone(),
                    name: job.fetch.save_name(),
                    kind: job.fetch.kind,
                    chat: job.chat.clone(),
                    caption: job.fetch.caption.clone(),
                    size: job.fetch.media.size.filter(|size| *size > 0),
                    received,
                    state: job.state,
                    manual: job.manual,
                    error: job.error.clone(),
                    failed_at: job.failed_at,
                    speed: (job.state == DownloadState::Active)
                        .then(|| self.jobs.samples.get(id).map(|sample| sample.ema))
                        .flatten()
                        .filter(|speed| *speed > 0.0),
                }
            })
            .collect()
    }

    /// Why message `id`'s attachment could not be downloaded,
    /// while it stands failed and nothing is trying again: what
    /// the view shows instead of loading forever. A download
    /// under way again is not a failure yet.
    pub(crate) fn download_failure(&self, id: &str) -> Option<String> {
        if self.running.contains_key(id) || !self.failed.fetches.contains(id) {
            return None;
        }
        Some(
            self.jobs
                .records
                .get(id)
                .filter(|job| job.state == DownloadState::Failed)
                .and_then(|job| job.error.clone())
                .unwrap_or_else(|| "the download failed".to_owned()),
        )
    }

    /// Pauses job `id`: a running download stops, a queued one leaves
    /// the queue, and either keeps its job for resuming. It does not
    /// download on its own meanwhile.
    pub(crate) fn pause_download(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(job) = self.jobs.records.get_mut(id) else {
            return;
        };
        if !matches!(job.state, DownloadState::Active | DownloadState::Queued) {
            return;
        }
        job.state = DownloadState::Paused;
        if let Some((received, _)) = self.receiving.get(id) {
            job.received = received.bytes();
        }
        if let Some(waiting) = self.fetching.remove(id) {
            job.thens = waiting;
        }
        self.background
            .waiting
            .retain(|waiting| waiting.message_id != id);
        self.jobs
            .manual_waiting
            .retain(|(waiting, _)| waiting.message_id != id);
        self.receiving.remove(id);
        self.jobs.samples.remove(id);
        self.stopped.insert(id.to_owned());
        if let Some(running) = self.running.remove(id) {
            drop(running.task);
            if running.background {
                self.background.running = self.background.running.saturating_sub(1);
                self.next_background(cx);
            } else {
                self.next_manual(cx);
            }
        }
        cx.notify();
    }

    /// Resumes a paused job, or retries a failed one: the file starts
    /// again from the beginning, doing whatever waited on it. One the
    /// user had asked for goes at once; an automatic one rejoins the
    /// background queue, unless its link expired, when only asking
    /// the phone again — a manual act — can fetch it.
    pub(crate) fn resume_download(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(job) = self.jobs.records.get(id) else {
            return;
        };
        if !matches!(job.state, DownloadState::Paused | DownloadState::Failed) {
            return;
        }
        let (fetch, thens, failed) = (
            job.fetch.clone(),
            job.thens.clone(),
            job.state == DownloadState::Failed,
        );
        self.forget_job(id);
        self.stopped.remove(id);
        let asked: Vec<Then> = thens
            .into_iter()
            .filter(|then| *then != Then::Keep)
            .collect();
        if asked.is_empty() {
            let then = if failed || fetch.media.link_expired() {
                Then::Manual
            } else {
                Then::Keep
            };
            self.fetch(fetch, then, cx);
        } else {
            for then in asked {
                self.fetch(fetch.clone(), then, cx);
            }
        }
        cx.notify();
    }

    /// Cancels job `id` whatever its state: it stops or leaves the
    /// queue, and does not download on its own again until asked for.
    pub(crate) fn cancel_download(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.jobs.records.contains_key(id) {
            self.forget_job(id);
            self.background
                .waiting
                .retain(|waiting| waiting.message_id != id);
            self.jobs
                .manual_waiting
                .retain(|(waiting, _)| waiting.message_id != id);
            self.receiving.remove(id);
            self.fetching.remove(id);
            self.stopped.insert(id.to_owned());
            if let Some(running) = self.running.remove(id) {
                drop(running.task);
                if running.background {
                    self.background.running = self.background.running.saturating_sub(1);
                    self.next_background(cx);
                } else {
                    self.next_manual(cx);
                }
            }
            cx.notify();
        }
    }

    /// Takes a failed job off the page. It stays failed underneath, so
    /// dismissing it does not set it downloading again on its own:
    /// only an explicit press on the file retries it.
    pub(crate) fn dismiss_download(&mut self, id: &str, cx: &mut Context<Self>) {
        if self
            .jobs
            .records
            .get(id)
            .is_some_and(|job| job.state == DownloadState::Failed)
        {
            self.forget_job(id);
            cx.notify();
        }
    }

    /// Takes every failed job off the page at once, dismissed as
    /// [`Self::dismiss_download`] dismisses one: nothing retries on
    /// its own, an explicit press still can.
    pub(crate) fn clear_failed_downloads(&mut self, cx: &mut Context<Self>) {
        let failed: Vec<String> = self
            .jobs
            .order
            .iter()
            .filter(|id| {
                self.jobs
                    .records
                    .get(*id)
                    .is_some_and(|job| job.state == DownloadState::Failed)
            })
            .cloned()
            .collect();
        if failed.is_empty() {
            return;
        }
        for id in &failed {
            self.forget_job(id);
        }
        cx.notify();
    }

    /// Drops failed jobs that sat past [`FAILED_KEEP_FOR`], refused
    /// ones included, as dismissing each would: off the page, still
    /// failed underneath, retried only by an explicit press.
    pub(super) fn prune_expired_failed(&mut self, cx: &mut Context<Self>) {
        let at = now();
        let expired: Vec<String> = self
            .jobs
            .order
            .iter()
            .filter(|id| {
                self.jobs.records.get(*id).is_some_and(|job| {
                    job.state == DownloadState::Failed && failed_expired(job.failed_at, at)
                })
            })
            .cloned()
            .collect();
        if expired.is_empty() {
            return;
        }
        for id in &expired {
            self.forget_job(id);
        }
        cx.notify();
    }

    /// Wakes when the oldest failed job expires and drops it, so a
    /// refused file does not sit in the list forever while the app
    /// stays open with nothing downloading. One timer at a time; it
    /// re-arms while failed jobs remain.
    pub(super) fn schedule_failed_expiry(&mut self, cx: &mut Context<Self>) {
        if self.jobs.expiry_scheduled {
            return;
        }
        let Some(wait) = self.failed_expiry_wait() else {
            return;
        };
        self.jobs.expiry_scheduled = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |log, cx| {
                log.jobs.expiry_scheduled = false;
                log.prune_expired_failed(cx);
                log.schedule_failed_expiry(cx);
            });
        })
        .detach();
    }

    /// How long until the next failed job expires, if any stands
    /// failed: at least a minute, so a clock step cannot spin the
    /// timer, and never past the keep-for itself.
    fn failed_expiry_wait(&self) -> Option<Duration> {
        let at = now();
        self.jobs
            .records
            .values()
            .filter(|job| job.state == DownloadState::Failed)
            .filter_map(|job| job.failed_at)
            .map(|failed_at| failed_at + FAILED_KEEP_FOR - at)
            .min()
            .map(|seconds| Duration::from_secs(seconds.clamp(60, FAILED_KEEP_FOR).unsigned_abs()))
    }

    /// Pauses every active and queued job.
    pub(crate) fn pause_all_downloads(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = self
            .jobs
            .order
            .iter()
            .filter(|id| {
                self.jobs.records.get(*id).is_some_and(|job| {
                    matches!(job.state, DownloadState::Active | DownloadState::Queued)
                })
            })
            .cloned()
            .collect();
        for id in &ids {
            self.pause_download(id, cx);
        }
    }

    /// Resumes every paused job; failed ones wait for their own retry.
    pub(crate) fn resume_all_downloads(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = self
            .jobs
            .order
            .iter()
            .filter(|id| {
                self.jobs
                    .records
                    .get(*id)
                    .is_some_and(|job| job.state == DownloadState::Paused)
            })
            .cloned()
            .collect();
        for id in &ids {
            self.resume_download(id, cx);
        }
    }

    /// Retries every failed job, in the order they failed.
    pub(crate) fn retry_all_downloads(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = self
            .jobs
            .order
            .iter()
            .filter(|id| {
                self.jobs
                    .records
                    .get(*id)
                    .is_some_and(|job| job.state == DownloadState::Failed)
            })
            .cloned()
            .collect();
        for id in &ids {
            self.resume_download(id, cx);
        }
    }

    /// Remembers `fetch` as a job in `state`, or moves its job there:
    /// `then` joins what waits on it, and asking for it by hand marks
    /// it manual. What opens only once is never remembered.
    pub(super) fn note_job(&mut self, fetch: &Fetch, then: &Then, state: DownloadState) {
        if fetch.view_once {
            return;
        }
        let manual = *then != Then::Keep;
        if let Some(job) = self.jobs.records.get_mut(&fetch.message_id) {
            job.state = state;
            job.manual |= manual;
            job.error = None;
            job.failed_at = None;
            if manual && !job.thens.contains(then) {
                job.thens.push(then.clone());
            }
            return;
        }
        let chat = self.chat_title(&fetch.origin.chat);
        self.jobs.order.push_back(fetch.message_id.clone());
        self.jobs.records.insert(
            fetch.message_id.clone(),
            Job {
                fetch: fetch.clone(),
                thens: vec![then.clone()],
                chat,
                state,
                manual,
                received: 0,
                error: None,
                failed_at: None,
            },
        );
    }

    /// Moves job `id` to `state`, if it is remembered.
    pub(super) fn set_job_state(&mut self, id: &str, state: DownloadState) {
        if let Some(job) = self.jobs.records.get_mut(id) {
            job.state = state;
        }
    }

    /// Marks job `id` failed with `error`, keeping the newest
    /// [`FAILED_KEPT`] failures for the page.
    pub(super) fn fail_job(&mut self, id: &str, error: &str) {
        if let Some(job) = self.jobs.records.get_mut(id) {
            job.state = DownloadState::Failed;
            job.error = Some(error.to_owned());
            job.failed_at = Some(now());
        }
        self.jobs.samples.remove(id);
        let failed: Vec<String> = self
            .jobs
            .order
            .iter()
            .filter(|id| {
                self.jobs
                    .records
                    .get(*id)
                    .is_some_and(|job| job.state == DownloadState::Failed)
            })
            .cloned()
            .collect();
        for old in failed.iter().take(failed.len().saturating_sub(FAILED_KEPT)) {
            self.forget_job(old);
        }
    }

    /// A queued job whose link expired while it waited cannot go on
    /// its own; it pauses, for a manual resume to ask the phone again.
    pub(super) fn note_expired(&mut self, id: &str) {
        if let Some(job) = self.jobs.records.get_mut(id) {
            if job.state == DownloadState::Queued {
                job.state = DownloadState::Paused;
                // It stopped for a reason of its own: the page says
                // which, rather than showing a pause nobody asked for.
                job.error = Some(
                    "its link expired while it waited; ask for it again so the sender's phone uploads it"
                        .to_owned(),
                );
                self.stopped.insert(id.to_owned());
            }
        }
    }

    /// Forgets every failed job: the connection is back and they are
    /// tried again on sight, registering anew if they fail again.
    pub(super) fn forget_failed_jobs(&mut self) {
        let failed: Vec<String> = self
            .jobs
            .order
            .iter()
            .filter(|id| {
                self.jobs
                    .records
                    .get(*id)
                    .is_some_and(|job| job.state == DownloadState::Failed)
            })
            .cloned()
            .collect();
        for id in &failed {
            self.forget_job(id);
        }
    }

    /// Forgets job `id`: it landed, was cancelled or dismissed.
    pub(super) fn forget_job(&mut self, id: &str) {
        self.jobs.records.remove(id);
        self.jobs.order.retain(|kept| kept != id);
        self.jobs.samples.remove(id);
    }

    /// Starts sampling running downloads' speeds, if not already:
    /// every [`TICK`] the page redraws with fresh progress, until
    /// nothing runs.
    pub(super) fn tick_downloads(&mut self, cx: &mut Context<Self>) {
        if self.jobs.ticking {
            return;
        }
        self.jobs.ticking = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let going = this.update(cx, |log, cx| {
                    log.give_up_stalled(cx);
                    log.prune_expired_failed(cx);
                    // A waiting queue behind a free slot starts here
                    // even if nothing was running: the tick is the
                    // queue's stall recovery, not only its clock.
                    log.wake_download_queues(cx);
                    if log.running.is_empty() && !log.downloads_waiting() {
                        log.jobs.ticking = false;
                        return false;
                    }
                    log.sample_speeds();
                    cx.notify();
                    true
                });
                if !matches!(going, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Folds each running download's arrived bytes into its smoothed
    /// speed. A count that drops — the file restarted — resets it.
    fn sample_speeds(&mut self) {
        let at = Instant::now();
        let arrived: Vec<(String, u64)> = self
            .receiving
            .iter()
            .map(|(id, (received, _))| (id.clone(), received.bytes()))
            .collect();
        for (id, received) in arrived {
            match self.jobs.samples.get_mut(&id) {
                Some(sample) if received >= sample.received => {
                    let seconds = at.duration_since(sample.at).as_secs_f64();
                    if seconds > 0.0 {
                        #[expect(
                            clippy::cast_precision_loss,
                            reason = "a rate needs no exact bytes"
                        )]
                        let rate = (received - sample.received) as f64 / seconds;
                        sample.ema = if sample.ema > 0.0 {
                            sample.ema * 0.6 + rate * 0.4
                        } else {
                            rate
                        };
                    }
                    sample.received = received;
                    sample.at = at;
                }
                Some(sample) => {
                    sample.received = received;
                    sample.at = at;
                    sample.ema = 0.0;
                }
                None => {
                    self.jobs.samples.insert(
                        id,
                        Sample {
                            received,
                            at,
                            ema: 0.0,
                        },
                    );
                }
            }
        }
        self.jobs
            .samples
            .retain(|id, _| self.receiving.contains_key(id));
    }
}

/// Whether a job that failed at `failed_at` has sat past its day
/// by `at`. One with no failure time recorded never expires here;
/// the kept-count cap still bounds those.
fn failed_expired(failed_at: Option<i64>, at: i64) -> bool {
    failed_at.is_some_and(|failed_at| at - failed_at >= FAILED_KEEP_FOR)
}

/// Now, in Unix seconds.
fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| i64::try_from(since.as_secs()).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::{FAILED_KEEP_FOR, failed_expired};

    #[test]
    fn a_failed_job_expires_after_its_day() {
        let failed_at = 1_700_000_000;
        assert!(!failed_expired(Some(failed_at), failed_at));
        assert!(
            !failed_expired(Some(failed_at), failed_at + FAILED_KEEP_FOR - 1),
            "still inside its day: the page keeps it for a press"
        );
        assert!(
            failed_expired(Some(failed_at), failed_at + FAILED_KEEP_FOR),
            "a day failed: off the list, refused or not"
        );
        assert!(!failed_expired(None, failed_at + FAILED_KEEP_FOR * 2));
    }
}
