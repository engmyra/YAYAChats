use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use whatsapp_rust::prelude::{Event, EventHandler, EventInterest, wa};

/// The history sync type that answers an on-demand history ask
/// (`fetch_message_history`): the only chunk kind this app ever
/// requests, so the only one that can arrive unrequested. Every
/// other type (initial bootstrap, full, recent, push-name,
/// non-blocking data, status) is pushed by the server as the
/// link's own sync and is always admitted: it may carry the
/// only copy of those messages.
pub const ON_DEMAND_HISTORY_SYNC: i32 = wa::message::HistorySyncType::ON_DEMAND as i32;

/// How long an on-demand history ask stays expected. The phone
/// answers in seconds; an ask still unanswered after this is
/// dead (refused, offline, superseded), and a chunk claiming
/// its session afterwards is stale, not the answer waited for.
const HISTORY_ASK_TTL: Duration = Duration::from_secs(10 * 60);

/// Most history asks expected at once; the oldest is forgotten
/// past this, so a burst of asks that never answer cannot grow
/// the registry without bound.
const HISTORY_ASKS_KEPT: usize = 64;

/// On-demand history asks sent from here and not yet answered,
/// by the session id each went out with, oldest first.
#[derive(Debug, Default)]
struct HistoryAsks {
    pending: VecDeque<(String, Instant)>,
    /// Full-history asks (fix568): their answer is many
    /// chunks under one session, so a chunk matching one is
    /// admitted without consuming the ask; it stands until
    /// the TTL or a refusal forgets it.
    full: VecDeque<(String, Instant)>,
    /// Unrequested on-demand chunks dropped so far, counted so
    /// the log carries a summary, not a line per chunk.
    rejected: u64,
}

/// Forwards each protocol event to every subscriber interested in its kind.
///
/// Clones share one subscriber list: the [`crate::Protocol`] keeps one and
/// hands a clone to each client it starts, so subscriptions survive client
/// restarts.
#[derive(Debug, Default, Clone)]
pub(crate) struct Fanout {
    subscribers: Arc<Mutex<Vec<Subscriber>>>,
    history_asks: Arc<Mutex<HistoryAsks>>,
}

#[derive(Debug)]
struct Subscriber {
    interest: EventInterest,
    tx: async_channel::Sender<Arc<Event>>,
}

impl Fanout {
    pub(crate) fn subscribe(&self, interest: EventInterest) -> async_channel::Receiver<Arc<Event>> {
        let (tx, rx) = async_channel::unbounded();
        self.lock().push(Subscriber { interest, tx });
        rx
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Subscriber>> {
        // A panic while holding the lock cannot leave the list half-updated,
        // so a poisoned lock is still safe to use.
        self.subscribers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn asks(&self) -> std::sync::MutexGuard<'_, HistoryAsks> {
        self.history_asks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// An on-demand history ask is about to go out with
    /// `session` as its id: the chunk answering it is expected,
    /// and only that chunk. Registered before the ask is sent,
    /// so an answer can never arrive ahead of its registration.
    pub(crate) fn expect_history(&self, session: String) {
        let mut asks = self.asks();
        prune(&mut asks);
        asks.pending.push_back((session, Instant::now()));
        while asks.pending.len() > HISTORY_ASKS_KEPT {
            asks.pending.pop_front();
        }
    }

    /// The ask with `session` will not be answered (it failed
    /// to send): stop expecting its chunk.
    pub(crate) fn forget_history(&self, session: &str) {
        let mut asks = self.asks();
        asks.pending.retain(|(id, _)| id != session);
        asks.full.retain(|(id, _)| id != session);
    }

    /// A full-history ask is about to go out with `session`
    /// (fix568): every on-demand chunk carrying it is
    /// admitted, not only the first — fix567b registered it
    /// as a one-chunk page ask, so chunk two onward of a
    /// full sync was dropped as unrequested.
    pub(crate) fn expect_full_history(&self, session: String) {
        let mut asks = self.asks();
        prune(&mut asks);
        asks.full.push_back((session, Instant::now()));
        while asks.full.len() > HISTORY_ASKS_KEPT {
            asks.full.pop_front();
        }
    }

    /// Whether `event` may reach subscribers. An on-demand
    /// history chunk is admitted only while the ask it answers
    /// is pending, judged on the metadata the chunk carries
    /// before any decoding (its sync type and session id): an
    /// unrequested one — a stale answer, another device's ask,
    /// a resend after reconnect — is dropped here, so no
    /// subscriber inflates, decodes or files it. A chunk with
    /// no session id cannot be correlated; it is admitted
    /// while any ask is pending (the oldest is taken as
    /// answered), never when none is.
    fn admits(&self, event: &Event) -> bool {
        let Event::HistorySync(history) = event else {
            return true;
        };
        if history.sync_type() != ON_DEMAND_HISTORY_SYNC {
            return true;
        }
        let mut asks = self.asks();
        prune(&mut asks);
        // A full-history chunk (fix568): admitted while its
        // ask stands, and the ask stands for the next chunk.
        if let Some(session) = history.peer_data_request_session_id()
            && asks.full.iter().any(|(id, _)| id == session)
        {
            return true;
        }
        let answered = match history.peer_data_request_session_id() {
            Some(session) => asks
                .pending
                .iter()
                .position(|(id, _)| id == session)
                .and_then(|at| asks.pending.remove(at)),
            None => asks.pending.pop_front(),
        };
        if answered.is_some() {
            return true;
        }
        asks.rejected += 1;
        if asks.rejected == 1 || asks.rejected.is_multiple_of(100) {
            tracing::info!(
                rejected = asks.rejected,
                session = history.peer_data_request_session_id().unwrap_or("-"),
                "history recovery: unrequested on-demand chunk dropped before decoding"
            );
        }
        false
    }
}

/// Forgets asks older than [`HISTORY_ASK_TTL`].
fn prune(asks: &mut HistoryAsks) {
    let now = Instant::now();
    asks.pending
        .retain(|(_, asked)| now.duration_since(*asked) < HISTORY_ASK_TTL);
    asks.full
        .retain(|(_, asked)| now.duration_since(*asked) < HISTORY_ASK_TTL);
}

impl EventHandler for Fanout {
    fn handle_event(&self, event: Arc<Event>) {
        // Before any subscriber can decode it: an on-demand
        // history chunk nobody here asked for goes no further.
        if !self.admits(&event) {
            return;
        }
        let kind = event.kind();
        self.lock().retain(|subscriber| {
            if !subscriber.interest.wants(kind) {
                return true;
            }
            // A closed channel means the subscriber was dropped; forget it.
            subscriber.tx.try_send(event.clone()).is_ok()
        });
    }
}

#[cfg(test)]
mod tests {
    use whatsapp_rust::prelude::EventKind;
    use whatsapp_rust::types::events::StreamReplaced;

    use super::*;

    fn replaced() -> Arc<Event> {
        Arc::new(Event::StreamReplaced(StreamReplaced::builder().build()))
    }

    #[test]
    fn delivers_only_the_kinds_each_subscriber_asked_for() {
        let fanout = Fanout::default();
        let wants = fanout.subscribe(EventInterest::of(&[EventKind::StreamReplaced]));
        let ignores = fanout.subscribe(EventInterest::of(&[EventKind::Connected]));

        fanout.handle_event(replaced());

        assert!(matches!(
            wants.try_recv().as_deref(),
            Ok(Event::StreamReplaced(_))
        ));
        assert!(ignores.try_recv().is_err());
    }

    fn chunk(sync_type: i32, session: Option<&str>) -> Arc<Event> {
        use whatsapp_rust::types::events::LazyHistorySync;

        Arc::new(Event::HistorySync(Box::new(
            LazyHistorySync::new(whatsapp_rust::bytes::Bytes::new(), 0, sync_type, None, None)
                .with_peer_data_request_session_id(session.map(str::to_owned)),
        )))
    }

    #[test]
    fn an_unrequested_on_demand_chunk_is_dropped_before_subscribers() {
        let fanout = Fanout::default();
        let wants = fanout.subscribe(EventInterest::of(&[EventKind::HistorySync]));

        // Nobody asked: dropped, whatever session it claims.
        fanout.handle_event(chunk(ON_DEMAND_HISTORY_SYNC, Some("stale")));
        fanout.handle_event(chunk(ON_DEMAND_HISTORY_SYNC, None));
        assert!(wants.try_recv().is_err());

        // The chunk answering a pending ask is delivered, once:
        // its repeat is unrequested again.
        fanout.expect_history("asked".into());
        fanout.handle_event(chunk(ON_DEMAND_HISTORY_SYNC, Some("other")));
        assert!(wants.try_recv().is_err());
        fanout.handle_event(chunk(ON_DEMAND_HISTORY_SYNC, Some("asked")));
        assert!(wants.try_recv().is_ok());
        fanout.handle_event(chunk(ON_DEMAND_HISTORY_SYNC, Some("asked")));
        assert!(wants.try_recv().is_err());

        // No session id to correlate: admitted while an ask
        // stands, dropped once none does.
        fanout.expect_history("asked".into());
        fanout.handle_event(chunk(ON_DEMAND_HISTORY_SYNC, None));
        assert!(wants.try_recv().is_ok());
        fanout.handle_event(chunk(ON_DEMAND_HISTORY_SYNC, None));
        assert!(wants.try_recv().is_err());

        // A forgotten ask (it failed to send) expects nothing.
        fanout.expect_history("failed".into());
        fanout.forget_history("failed");
        fanout.handle_event(chunk(ON_DEMAND_HISTORY_SYNC, Some("failed")));
        assert!(wants.try_recv().is_err());
    }

    #[test]
    fn a_full_history_ask_admits_every_chunk_under_its_session() {
        // fix568: a full sync answers in many chunks under
        // one session; consuming the ask on chunk one dropped
        // the rest as unrequested.
        let fanout = Fanout::default();
        let wants = fanout.subscribe(EventInterest::of(&[EventKind::HistorySync]));
        fanout.expect_full_history("full".into());
        fanout.handle_event(chunk(ON_DEMAND_HISTORY_SYNC, Some("full")));
        fanout.handle_event(chunk(ON_DEMAND_HISTORY_SYNC, Some("full")));
        assert!(wants.try_recv().is_ok());
        assert!(wants.try_recv().is_ok());
        fanout.forget_history("full");
        fanout.handle_event(chunk(ON_DEMAND_HISTORY_SYNC, Some("full")));
        assert!(wants.try_recv().is_err());
    }

    #[test]
    fn server_pushed_history_is_always_delivered() {
        let fanout = Fanout::default();
        let wants = fanout.subscribe(EventInterest::of(&[EventKind::HistorySync]));

        // Bootstrap, full, recent, push-name, non-blocking and
        // status syncs are the link's own: no ask stands behind
        // them and none is needed.
        for sync_type in [0, 1, 2, 3, 4, 5, 9] {
            fanout.handle_event(chunk(sync_type, None));
            assert!(wants.try_recv().is_ok(), "sync type {sync_type}");
        }
    }

    #[test]
    fn keeps_delivering_after_a_subscriber_goes_away() {
        let fanout = Fanout::default();
        drop(fanout.subscribe(EventInterest::ALL));
        let alive = fanout.subscribe(EventInterest::ALL);

        fanout.handle_event(replaced());
        fanout.handle_event(replaced());

        assert_eq!(alive.len(), 2);
    }
}
