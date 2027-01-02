//! The message store's worker: off the UI thread, it files every change and
//! rebuilds the rows of the chats on screen when they are affected.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Local;
use futures::FutureExt;
use natizap_protocol::whatsapp_rust::prelude::Event;
use natizap_protocol::{
    Account, Anchor, ChatId, ContentKind, ON_DEMAND_HISTORY_SYNC, PersonName, Ringing, Unread,
};

use super::{
    Aside, DateFilter, FIRST_PAINT_MESSAGES, Input, LIGHT_ROWS, Lane, Lanes, Older, OpenChat,
    Output, Pane, Pinned, SHOWN_MESSAGES,
};
use crate::items::{Members, Summary, items};
use crate::media::{fetch_on_sight, posters_on_sight};
use crate::message::{Delivery, Message, MessageChange};
use crate::poll::Addons;
use crate::store::{MessageStore, OwnerClaim};
use crate::sync::Sync;

/// One chat on screen, as the worker keeps it.
struct Seat {
    chat: OpenChat,
    /// How far back the chat shows, past its newest messages: to a message
    /// the user asked to go to.
    reach: Option<i64>,
    /// Messages shown past the newest ones, as the user went back for them.
    extra: usize,
    /// Where the messages before those shown are.
    older: Older,
    /// The oldest message shown, which the phone is asked for those before.
    oldest: Option<(ChatId, Anchor)>,
    members: Members,
    /// Just opened: its rows are read, and its unread messages
    /// acknowledged.
    opened: bool,
    /// Something in it changed: its rows are read again.
    refresh: bool,
    /// The phone was asked on its own for this chat's newest messages,
    /// the chat having nothing kept here: asked once, not on every
    /// refresh.
    asked_recent: bool,
    /// Only this date filter's days are read and shown, until
    /// reset. Its span is computed at every read, so a quick
    /// filter rolls over midnight.
    filter: Option<DateFilter>,
}

impl Seat {
    /// `chat`, just opened, its members named as `names` says.
    fn new(
        chat: OpenChat,
        filter: Option<DateFilter>,
        names: &Arc<HashMap<ChatId, PersonName>>,
    ) -> Self {
        Self {
            chat,
            reach: None,
            extra: 0,
            older: Older::Stored,
            oldest: None,
            members: Members {
                names: Arc::clone(names),
                ..Members::default()
            },
            opened: true,
            refresh: false,
            asked_recent: false,
            filter,
        }
    }
}

/// The worker's state, so one input can be filed from any lane, and a
/// history chunk can let control inputs in between its slices.
struct Worker {
    store: MessageStore,
    store_path: PathBuf,
    /// Previous account's rows kept untouched (failed backup/clear):
    /// nothing shown or filed as the paired account's while blocked.
    blocked: bool,
    /// Disk store would not open; in-memory this run, ownership
    /// settling waits for a run that can open the real store.
    fell_back: bool,
    /// Number this account was last known by: proof a relink is the
    /// same account even while owner was never seeded.
    known_phone: Option<String>,
    seats: HashMap<Pane, Seat>,
    names: Arc<HashMap<ChatId, PersonName>>,
    /// Chats whose missing media was asked for, once per launch.
    asked: HashSet<ChatId>,
    /// Chats whose recent page was asked of the phone this
    /// launch, to recover any message a rolled-back store
    /// batch lost: once per chat, on its first opening.
    recovered: HashSet<ChatId>,
    /// Recovery pages still to ask for, by the address asked:
    /// each history chunk that answers pages back one more,
    /// anchored at its oldest message, until these run out.
    /// The last anchor asked from stands beside the count, so
    /// a repeated chunk is ignored — it neither loops the
    /// chain nor kills it.
    /// The third value is a Unix-second floor (fix563 today
    /// sync; 0 = page back freely, -1 = entire chat, fix565):
    /// the chain stops at the first page reaching before it.
    /// The fourth is the ask order (fix566): an empty answer
    /// names no chat, so it ends the oldest chain still
    /// waiting instead of leaving it standing — a finished
    /// entire recovery left in this map filtered (and
    /// dropped) every later chat's recovery page.
    recovering: HashMap<ChatId, (u32, String, i64, u64)>,
    translating: Sync,
    account: Account,
    /// When rows were last read for the screen, so a flood of
    /// urgent inputs cannot make the worker re-read the whole
    /// window between every filing and starve the filing itself.
    last_shown: Option<Instant>,
}

/// How many inputs one pass takes from each lane before the rows on
/// screen are read again. Control is generous (live messages and the
/// user's actions), history is a few chunks, bulk is background.
const CONTROL_PASS: usize = 256;
const HISTORY_PASS: usize = 4;
const BULK_PASS: usize = 64;
/// Changes filed from one history chunk before the control lane is
/// checked again, so a live message waits for at most one slice of a
/// sync chunk, never for the whole backlog.
const HISTORY_SLICE: usize = 256;

/// Stores incoming changes and rebuilds the rows of the chats on screen,
/// one per pane, when they are affected, off the UI thread.
///
/// Three lanes, emptied in order control, history, bulk on every pass:
/// a live message or a click is filed before any waiting history, and
/// history before receipts and stars. The bounded history and bulk
/// queues cap a startup flood where events are received (see
/// `Inputs`), and each pass takes only a bounded number from the
/// lower lanes, so the rows on screen are redrawn between slices of
/// the backlog instead of after all of it.
pub(super) async fn sync(
    store_path: PathBuf,
    lanes: Lanes,
    outputs: async_channel::Sender<Output>,
    account: Account,
    known_phone: Option<String>,
    ringing: Ringing,
) {
    let Some((mut store, fell_back)) = open_store(&store_path) else {
        return;
    };
    let mut blocked = !fell_back && matches!(store.blocked_jid(), Ok(Some(_)));
    if blocked {
        crate::health::set_exposure_blocked(&store_path, true);
    }
    if !fell_back && let Ok(Some(jid)) = store.owner_jid() {
        tracing::info!("store owner: {jid}");
    }
    // Settle before showing/filing: seed legacy owner or retry a
    // blocked claim when the phone JID is already known.
    if !fell_back && let Some(linked) = own_phone_jid(&account) {
        settle_owner(
            &mut store,
            &linked,
            false,
            &store_path,
            &known_phone,
            &mut blocked,
        );
    }
    let mut worker = Worker {
        store,
        store_path,
        blocked,
        fell_back,
        known_phone,
        seats: HashMap::new(),
        names: Arc::default(),
        asked: HashSet::new(),
        recovered: HashSet::new(),
        recovering: HashMap::new(),
        translating: Sync::new(ringing),
        account,
        last_shown: None,
    };

    loop {
        // Wait for the first input in any lane, control first when
        // several are ready at once.
        // `async_channel::Recv` is not a `FusedFuture`, so pin and fuse
        // each receiver before selecting; biased order keeps control
        // ahead of history ahead of bulk when several are ready.
        let mut control = Box::pin(lanes.control.recv()).fuse();
        let mut history = Box::pin(lanes.history.recv()).fuse();
        let mut bulk = Box::pin(lanes.bulk.recv()).fuse();
        let first = futures::select_biased! {
            input = control => input.map(|input| (Lane::Control, input)),
            input = history => input.map(|input| (Lane::History, input)),
            input = bulk => input.map(|input| (Lane::Bulk, input)),
        };
        let Ok((first_lane, first)) = first else {
            return;
        };
        let mut control = Vec::new();
        let mut history = Vec::new();
        let mut bulk = Vec::new();
        match first_lane {
            Lane::Control => control.push(first),
            Lane::History => history.push(first),
            Lane::Bulk => bulk.push(first),
        }
        drain(&lanes.control, CONTROL_PASS, &mut control);
        drain(&lanes.history, HISTORY_PASS, &mut history);
        drain(&lanes.bulk, BULK_PASS, &mut bulk);
        let waiting = lanes.history.len() + lanes.bulk.len();
        if waiting > 100 {
            tracing::info!(
                waiting,
                history = lanes.history.len(),
                bulk = lanes.bulk.len(),
                "message store backlog"
            );
        }

        let mut arrived: Vec<(ChatId, Unread)> = Vec::new();
        let mut shown = Vec::new();
        // File the whole control batch, then read the rows once.
        // Reading after every urgent input (fix215) made a busy
        // pass re-read the full window — 120 wide rows, reactions,
        // votes, pins, notes, download jobs — hundreds of times,
        // and the filing of live messages queued behind readings
        // nobody had painted yet: received bubbles and ticks
        // minutes late, worst in groups, recovering when the
        // backlog drained. Filing itself is cheap; one reading
        // after the batch holds everything the batch brought.
        let mut urgent = false;
        for input in control {
            urgent |= shows_at_once(&input);
            worker.file(input, &lanes, &outputs, &mut arrived, &mut shown);
        }
        if urgent && !worker.flush_shown(&mut arrived, &outputs) {
            return;
        }
        if !worker.flush_opened(&mut arrived, &outputs) {
            return;
        }
        shown.extend(worker.collect_shown(&mut arrived, false));
        for output in shown.drain(..) {
            if outputs.send(output).await.is_err() {
                return;
            }
        }
        // History and bulk are filed one input at a time, with the
        // control lane checked between each: a chat opened while
        // the backlog is filing waits for at most the input under
        // way, never for the whole history and bulk pass. Before,
        // an open filed between a history chunk's slices still had
        // its rows read only after every remaining chunk and bulk
        // event, so the chat stayed blank for the whole backlog.
        let mut since_shown = 0usize;
        for input in history.into_iter().chain(bulk) {
            worker.file(input, &lanes, &outputs, &mut arrived, &mut shown);
            since_shown += 1;
            let mut waiting = Vec::new();
            drain(&lanes.control, CONTROL_PASS, &mut waiting);
            // What the control lane carried (a message sent,
            // accepted or received live) shows now, between backlog
            // inputs: filing it promptly but reading its rows only
            // after the whole history and bulk pass left the bubble
            // and its ticks waiting behind receipts and sync chunks,
            // longest in groups, whose receipts flood the bulk lane.
            let urgent = waiting.iter().any(shows_at_once);
            for input in waiting {
                worker.file(input, &lanes, &outputs, &mut arrived, &mut shown);
                if !worker.flush_opened(&mut arrived, &outputs) {
                    return;
                }
            }
            if urgent && !worker.flush_shown(&mut arrived, &outputs) {
                return;
            }
            // A segment of the backlog, then the rows: ticks,
            // Refresh and Members paint after at most a segment,
            // never after four whole history chunks and 64 bulk
            // inputs filed as one pass.
            if since_shown >= 16 {
                since_shown = 0;
                shown.extend(worker.collect_shown(&mut arrived, false));
                for output in shown.drain(..) {
                    if outputs.send(output).await.is_err() {
                        return;
                    }
                }
            }
        }
        shown.extend(worker.collect_shown(&mut arrived, false));
        for output in shown {
            if outputs.send(output).await.is_err() {
                return;
            }
        }
    }
}

/// Takes up to `most` waiting inputs from `lane` into `into`, without
/// waiting for more.
fn drain(lane: &async_channel::Receiver<Input>, most: usize, into: &mut Vec<Input>) {
    while into.len() < most {
        match lane.try_recv() {
            Ok(input) => into.push(input),
            Err(_) => break,
        }
    }
}

/// Whether filing `input` can change what a seat shows in a way
/// nobody should wait on: a message sent, accepted, rejected or
/// received live, or a chat opened. Names, members and receipts
/// refresh seats too, but their rows ride the next showing.
fn shows_at_once(input: &Input) -> bool {
    match input {
        Input::Open(..) | Input::Apply(_) | Input::Refresh | Input::Members(..) => true,
        Input::Event(event) => matches!(**event, Event::Messages(_)),
        _ => false,
    }
}

impl Worker {
    /// Sends the rows of every seat opened or touched since last
    /// shown, now. `false` when the receiving end is gone.
    fn flush_shown(
        &mut self,
        arrived: &mut Vec<(ChatId, Unread)>,
        outputs: &async_channel::Sender<Output>,
    ) -> bool {
        if !self.seats.values().any(|seat| seat.opened || seat.refresh) {
            return true;
        }
        // Load-shed, never lose: while the screen still holds
        // unread readings and the last reading went out moments
        // ago, skip this one — the refresh stands and the segment
        // end (or the next flush past the interval) reads the
        // newest rows once. Without this, every receipt-flood
        // pass re-read the window per urgent input and filing
        // starved behind its own readings.
        if !outputs.is_empty()
            && self
                .last_shown
                .is_some_and(|at| at.elapsed() < Duration::from_millis(100))
        {
            return true;
        }
        self.collect_shown(arrived, false)
            .into_iter()
            .all(|output| outputs.try_send(output).is_ok())
    }

    /// Sends the rows of any seat just opened, now: the output
    /// channel is unbounded, so this never waits. `false` when the
    /// receiving end is gone and the worker should stop.
    fn flush_opened(
        &mut self,
        arrived: &mut Vec<(ChatId, Unread)>,
        outputs: &async_channel::Sender<Output>,
    ) -> bool {
        if !self.seats.values().any(|seat| seat.opened) {
            return true;
        }
        self.collect_shown(arrived, true)
            .into_iter()
            .all(|output| outputs.try_send(output).is_ok())
    }

    /// The rows of every seat opened or touched since last shown;
    /// with `only_opened`, only the just-opened ones, so a chat
    /// opening does not wait on re-reading every other pane.
    fn collect_shown(
        &mut self,
        arrived: &mut Vec<(ChatId, Unread)>,
        only_opened: bool,
    ) -> Vec<Output> {
        if self.seats.values().any(|seat| seat.opened || seat.refresh) {
            self.last_shown = Some(Instant::now());
        }
        // fix560: a preview whose bubble is missing from the
        // store (the store-fallback run kept messages in
        // memory only while previews persisted in chats.db)
        // is rebuilt from the preview itself when it is text,
        // and the chat is marked for a fresh phone recovery
        // ask either way, so the rest of that gap is fetched
        // too. Done before the seats are borrowed for showing.
        if !self.blocked {
            let missing: Vec<Message> = self
                .seats
                .values()
                .filter(|seat| seat.opened && seat.filter.is_none())
                .filter_map(|seat| preview_bubble(&self.store, &seat.chat))
                .collect();
            for message in &missing {
                self.recovered.remove(&message.chat);
                natizap_ui::log_note(&format!(
                    "history recovery: preview bubble missing chat={} id={} rebuilt={}",
                    message.chat.as_str(),
                    message.id,
                    message.text.is_some()
                ));
            }
            let rebuilt: Vec<MessageChange> = missing
                .into_iter()
                .filter(|message| message.text.is_some())
                .map(MessageChange::Received)
                .collect();
            if !rebuilt.is_empty()
                && let Err(error) = self.store.apply(&rebuilt)
            {
                tracing::error!(%error, "could not rebuild preview bubble");
            }
        }
        let mut shown = Vec::new();
        for seat in self.seats.values_mut() {
            if only_opened && !seat.opened {
                continue;
            }
            if self.blocked {
                if seat.opened || seat.refresh {
                    shown.push(Output::Thread {
                        chat: seat.chat.id.clone(),
                        items: std::sync::Arc::from([]),
                        fetch: Vec::new(),
                        posters: Vec::new(),
                        pinned: Vec::new(),
                        older: Older::Stored,
                        quick: false,
                    });
                    seat.opened = false;
                    seat.refresh = false;
                }
                continue;
            }
            shown.extend(show(
                &self.store,
                seat,
                arrived,
                &mut self.asked,
                &mut self.recovered,
                &mut self.recovering,
            ));
        }
        shown
    }

    /// Files one input. A history chunk is applied in slices, with
    /// the control lane emptied between slices, so live messages that
    /// arrive during a sync are filed at once, not after the chunk.
    fn file(
        &mut self,
        input: Input,
        lanes: &Lanes,
        outputs: &async_channel::Sender<Output>,
        arrived: &mut Vec<(ChatId, Unread)>,
        shown: &mut Vec<Output>,
    ) {
        match input {
            Input::Close(pane) => {
                self.seats.remove(&pane);
            }
            Input::Refresh => {
                for seat in self.seats.values_mut() {
                    seat.refresh = true;
                }
            }
            Input::Reach(pane, sent_at) => {
                if let Some(seat) = self.seats.get_mut(&pane) {
                    seat.reach = Some(seat.reach.map_or(sent_at, |reach| reach.min(sent_at)));
                    seat.refresh = true;
                }
            }
            Input::Older(pane) => {
                if let Some(seat) = self.seats.get_mut(&pane) {
                    shown.extend(go_back(seat));
                }
            }
            Input::Recover(pane, pages, floor) => {
                if let Some(seat) = self.seats.get(&pane) {
                    // Manual: whatever the automatic ask did
                    // this launch, ask again and page deeper.
                    self.recovered.insert(seat.chat.id.clone());
                    // Both addresses of a one-to-one chat
                    // (fix566): the phone keeps the phone-number
                    // and LID conversations apart, and asking
                    // only the number address answered empty
                    // for a contact whose history stands under
                    // the LID — today's messages on the phone,
                    // none of them recovered.
                    for page in manual_recovery(seat, &self.store, floor) {
                        if let Output::Resend { chat, .. } = &page {
                            let order = next_order(&self.recovering);
                            self.recovering.insert(
                                chat.clone(),
                                (pages.saturating_sub(1), String::new(), floor, order),
                            );
                            natizap_ui::log_note(&format!(
                                "history recovery: manual ask chat={} pages={pages} floor={floor}",
                                chat.as_str()
                            ));
                        }
                        shown.push(page);
                    }
                }
            }
            Input::Open(pane, chat, filter) => {
                self.seats
                    .insert(pane, Seat::new(chat, filter, &self.names));
            }
            Input::Prefetch(chat) => {
                // Hover only: read the newest rows for the light
                // cache. Nothing is acknowledged, downloaded or
                // asked of the phone from a hover.
                if !self.blocked && !self.seats.values().any(|seat| seat.chat.id == chat.id) {
                    let members = Members {
                        names: Arc::clone(&self.names),
                        ..Members::default()
                    };
                    let (rows, _, _) = thread(
                        &self.store,
                        &chat,
                        &members,
                        None,
                        0,
                        Some(LIGHT_ROWS),
                        None,
                    );
                    if let Output::Thread {
                        items,
                        pinned,
                        older,
                        ..
                    } = rows
                    {
                        shown.push(Output::Prefetched {
                            chat: chat.id,
                            items,
                            pinned,
                            older,
                        });
                    }
                }
            }
            Input::DateFilter(pane, filter) => {
                if let Some(seat) = self.seats.get_mut(&pane) {
                    seat.filter = filter;
                    seat.reach = None;
                    seat.extra = 0;
                    seat.refresh = true;
                }
            }
            Input::Members(chat, known) => {
                // Usernames a pairing ask learned ride in
                // `known.names`: merge them into the worker's
                // names so every seat (and reopen) keeps them,
                // not only this group's reading.
                if !known.names.is_empty() {
                    let mut names = (*self.names).clone();
                    for (address, learned) in known.names.iter() {
                        let entry = names.entry(address.clone()).or_default();
                        if entry.username.is_none() {
                            entry.username = learned.username.clone();
                        }
                    }
                    self.names = Arc::new(names);
                }
                for seat in self.seats.values_mut().filter(|seat| seat.chat.id == chat) {
                    seat.members = Members {
                        names: Arc::clone(&self.names),
                        ..known.clone()
                    };
                    seat.refresh = true;
                }
            }
            Input::Acknowledge(chat, addresses, latest) => {
                match self.store.latest_incoming(&addresses, ACKNOWLEDGED) {
                    Ok(found) => {
                        // One receipt per address the messages were
                        // filed under, as opening the chat sends them.
                        let mut by_chat: Vec<(ChatId, Vec<Unread>)> = Vec::new();
                        for (filed, message) in found {
                            match by_chat.iter_mut().find(|(at, _)| *at == filed) {
                                Some((_, messages)) => messages.push(message),
                                None => by_chat.push((filed, vec![message])),
                            }
                        }
                        // The newest message may not be kept here yet:
                        // the list preview knows its id, and that is
                        // the one whose ticks must turn blue. In a
                        // group its sender is unknown here, so only a
                        // one-to-one chat takes the preview's word.
                        if let Some(latest) = latest.filter(|_| !chat.is_group())
                            && !by_chat
                                .iter()
                                .flat_map(|(_, messages)| messages)
                                .any(|message| message.id == latest)
                        {
                            by_chat.push((
                                chat.clone(),
                                vec![Unread {
                                    id: latest,
                                    sender: None,
                                }],
                            ));
                        }
                        if by_chat.is_empty() {
                            tracing::warn!(
                                "mark-read receipt skipped: no incoming messages kept for the chat"
                            );
                        }
                        for (filed, messages) in by_chat {
                            shown.push(Output::Unread {
                                chat: filed,
                                messages,
                                explicit: true,
                            });
                        }
                    }
                    Err(error) => {
                        tracing::error!(%error, "could not read the messages to acknowledge");
                    }
                }
            }
            Input::Names(known) => {
                self.names = known;
                for seat in self.seats.values_mut() {
                    seat.members.names = Arc::clone(&self.names);
                    seat.refresh = true;
                }
            }
            Input::Event(event) if matches!(*event, Event::PairSuccess(_)) => {
                // The one clear there is: pairing whose phone JID
                // differs from the owner's (backup first, in
                // claim_owner). A LID id names no owner: settling
                // waits for Connected, where the phone JID is known.
                if !self.fell_back {
                    let linked = match &*event {
                        Event::PairSuccess(success) => {
                            phone_jid(&success.id.to_non_ad().to_string())
                                .or_else(|| own_phone_jid(&self.account))
                        }
                        _ => None,
                    };
                    if let Some(linked) = linked {
                        settle_owner(
                            &mut self.store,
                            &linked,
                            true,
                            &self.store_path.clone(),
                            &self.known_phone.clone(),
                            &mut self.blocked,
                        );
                    }
                }
                for seat in self.seats.values_mut() {
                    seat.refresh = true;
                }
            }
            Input::Event(event) if matches!(*event, Event::Connected(_)) => {
                if !self.fell_back
                    && let Some(linked) = own_phone_jid(&self.account)
                {
                    settle_owner(
                        &mut self.store,
                        &linked,
                        false,
                        &self.store_path.clone(),
                        &self.known_phone.clone(),
                        &mut self.blocked,
                    );
                }
                for seat in self.seats.values_mut() {
                    seat.refresh = true;
                }
            }
            Input::Event(event) if matches!(*event, Event::LoggedOut(_)) => {
                // Never wipe on LoggedOut alone: phone unlink/session
                // drop also fire it, history cannot be re-synced.
                // Clearing waits for a different account's pairing.
                crate::health::note(
                    &self.store_path,
                    "logged out event: message store kept, not cleared".into(),
                );
                tracing::warn!("logged out; keeping the message store");
                for seat in self.seats.values_mut() {
                    seat.refresh = true;
                }
            }
            Input::Event(event)
                if matches!(*event, Event::FullHistorySyncOnDemandResponse(_)) =>
            {
                // fix568: the phone's answer to a full-history
                // ask. fix567b never subscribed to it, so a
                // refusal (non-SMB primary, declined sharing)
                // was silent and today sync looked like it
                // simply never answered.
                if let Event::FullHistorySyncOnDemandResponse(answer) = &*event {
                    use natizap_protocol::whatsapp_rust::waproto::whatsapp::message::peer_data_operation_request_response_message::peer_data_operation_result::FullHistorySyncOnDemandResponseCode as Code;
                    let meaning = match answer.response_code {
                        Some(Code::REQUEST_SUCCESS) => "accepted, history chunks follow",
                        Some(Code::REQUEST_TIME_EXPIRED) => "request time expired",
                        Some(Code::DECLINED_SHARING_HISTORY) => {
                            "phone declined sharing history"
                        }
                        Some(Code::GENERIC_ERROR) => "generic error on the phone",
                        Some(Code::ERROR_REQUEST_ON_NON_SMB_PRIMARY) => {
                            "phone is not an SMB primary, full sync refused; newest-page asks carry today sync"
                        }
                        Some(Code::ERROR_HOSTED_DEVICE_NOT_CONNECTED) => {
                            "hosted device not connected"
                        }
                        Some(Code::ERROR_HOSTED_DEVICE_LOGIN_TIME_NOT_SET) => {
                            "hosted device login time not set"
                        }
                        Some(Code::ERROR_MULTI_PROVIDER_NOT_CONFIGURED) => {
                            "multi-provider not configured"
                        }
                        Some(_) => "unknown response code",
                        None => "no response code carried",
                    };
                    natizap_ui::log_note(&format!(
                        "history recovery: full history sync answer code={:?} ({meaning})",
                        answer.response_code
                    ));
                }
            }
            Input::Event(event) => {
                if self.blocked {
                    return;
                }
                let history = matches!(*event, Event::HistorySync(_));
                // Only an on-demand chunk answers a history ask
                // made here (the fanout already dropped any
                // on-demand chunk no ask stood behind, before
                // decoding). A server-pushed chunk — bootstrap,
                // recent, full — is filed as the link's own
                // sync, but it neither advances a recovery
                // chain nor is searched for a pending ask: it
                // carries hundreds of chats, none of them the
                // answer waited for.
                let on_demand = matches!(
                    &*event,
                    Event::HistorySync(chunk) if chunk.sync_type() == ON_DEMAND_HISTORY_SYNC
                );
                let live = matches!(*event, Event::Messages(_));
                let mut changes = self.translating.changes(&event);
                // Chats this chunk carries messages for, read
                // before any recovery filtering (fix566).
                let carried: Vec<ChatId> = changes
                    .iter()
                    .filter_map(|change| match change {
                        MessageChange::Received(message) => Some(message.chat.clone()),
                        _ => None,
                    })
                    .collect();
                if let Event::HistorySync(chunk) = &*event {
                    // fix568: in the log file, not only tracing,
                    // so a full-sync answer (or its absence) is
                    // visible beside the ask that caused it.
                    natizap_ui::log_note(&format!(
                        "history recovery: chunk arrived sync_type={} messages={}",
                        chunk.sync_type(),
                        carried.len()
                    ));
                }
                if on_demand {
                    // Entire chat (fix565, floor -1): this chat
                    // only, compared against what stands here.
                    // Other chats carried in the page are not
                    // filed, and delete/edit changes are not
                    // applied, so nothing current is lost; a
                    // message already here files as a no-op
                    // (existing text/flags win on conflict),
                    // only new ones are added. The counts say
                    // which, page by page.
                    // Scoped to this chunk (fix566): only an
                    // entire chain whose chat this page actually
                    // carries filters it. Before, any standing
                    // entire chain filtered every on-demand
                    // page, so other chats' recovery pages were
                    // counted skipped and dropped unfiled.
                    let entire: Vec<ChatId> = self
                        .recovering
                        .iter()
                        .filter(|(asked, (_, _, floor, _))| {
                            *floor < 0
                                && carried
                                    .iter()
                                    .any(|chat| same_seat(&self.seats, chat, asked))
                        })
                        .map(|(chat, _)| chat.clone())
                        .collect();
                    if !entire.is_empty() {
                        let (mut added, mut already, mut skipped) = (0usize, 0usize, 0usize);
                        changes.retain(|change| {
                            let same_chat = |chat: &ChatId| {
                                entire
                                    .iter()
                                    .any(|asked| same_seat(&self.seats, chat, asked))
                            };
                            match change {
                                MessageChange::Received(message) if same_chat(&message.chat) => {
                                    if self.store.has_message_id(&message.id) {
                                        already += 1;
                                    } else {
                                        added += 1;
                                    }
                                    true
                                }
                                // Add-new only: a page must not
                                // delete or rewrite what stands.
                                MessageChange::Edited { .. }
                                | MessageChange::Deleted { .. }
                                | MessageChange::Removed { .. } => {
                                    skipped += 1;
                                    false
                                }
                                MessageChange::Received(_) => {
                                    skipped += 1;
                                    false
                                }
                                _ => true,
                            }
                        });
                        natizap_ui::log_note(&format!(
                            "history recovery: entire recover page new={added} already_here={already} skipped={skipped}"
                        ));
                    }
                    // Today sync (fix563): a page that reaches
                    // before the floor carries yesterday's tail.
                    // Those older messages of the asked chat are
                    // dropped, not filed — today only, as asked.
                    // Other chats in the chunk file as usual.
                    let floors: Vec<(ChatId, i64)> = self
                        .recovering
                        .iter()
                        .filter(|(asked, (_, _, floor, _))| {
                            *floor > 0
                                && carried
                                    .iter()
                                    .any(|chat| same_seat(&self.seats, chat, asked))
                        })
                        .map(|(chat, (_, _, floor, _))| (chat.clone(), *floor))
                        .collect();
                    if !floors.is_empty() {
                        let mut dropped = 0usize;
                        let mut reached: Vec<ChatId> = Vec::new();
                        changes.retain(|change| {
                            let MessageChange::Received(message) = change else {
                                return true;
                            };
                            for (chat, floor) in &floors {
                                let same_chat = message.chat == *chat
                                    || self.seats.values().any(|seat| {
                                        (seat.chat.id == message.chat
                                            || seat.chat.addresses.contains(&message.chat))
                                            && (seat.chat.id == *chat
                                                || seat.chat.addresses.contains(chat))
                                    });
                                if same_chat && message.sent_at < *floor {
                                    dropped += 1;
                                    if !reached.contains(chat) {
                                        reached.push(chat.clone());
                                    }
                                    return false;
                                }
                            }
                            true
                        });
                        if dropped > 0 {
                            natizap_ui::log_note(&format!(
                                "history recovery: today sync dropped {dropped} messages from before today"
                            ));
                        }
                        // A page carrying before-today messages
                        // spans midnight: every today message is
                        // in this or an earlier page, and every
                        // further page is older. Stop the chain
                        // here instead of paging on (fix563).
                        for chat in reached {
                            self.recovering.remove(&chat);
                            natizap_ui::log_note(&format!(
                                "history recovery: today sync done chat={} reached before today, stopping",
                                chat.as_str()
                            ));
                        }
                    }
                }
                if live {
                    // A message arriving now carries its attachment
                    // to the automatic-download decision at once,
                    // whether its chat is open or not. History sync
                    // is not live arrival: filing thousands of old
                    // messages must not flood the download queue at
                    // once; the old-media scan queues them paced,
                    // newest first, once the chunk is filed.
                    let arrived: Vec<_> = changes
                        .iter()
                        .filter_map(|change| match change {
                            MessageChange::Received(message) if !message.deleted => {
                                Some(message.clone())
                            }
                            _ => None,
                        })
                        .collect();
                    let fetch = fetch_on_sight(&arrived);
                    if !fetch.is_empty() {
                        shown.push(Output::ArrivedMedia(fetch));
                    }
                }
                let changes = self.store.open_votes(changes, || self.account.addresses());
                for seat in self.seats.values_mut() {
                    seat.refresh |= touches(&seat.chat, &changes);
                    let chat = seat.chat.id.clone();
                    arrived.extend(
                        arrivals(&seat.chat, &changes).map(|unread| (chat.clone(), unread)),
                    );
                }
                if history {
                    for slice in changes.chunks(HISTORY_SLICE) {
                        log_error(self.store.apply(slice), "could not store messages");
                        // Live messages and clicks that arrived while
                        // this slice was filed go next, ahead of the
                        // rest of the chunk.
                        let mut waiting = Vec::new();
                        drain(&lanes.control, CONTROL_PASS, &mut waiting);
                        let urgent = waiting.iter().any(shows_at_once);
                        for input in waiting {
                            self.file(input, lanes, outputs, arrived, shown);
                            // A chat opened during this chunk shows
                            // between slices, not after the chunk.
                            self.flush_opened(arrived, outputs);
                        }
                        // And a message sent, accepted or received
                        // live during the chunk shows between
                        // slices too, not after the whole backlog.
                        if urgent {
                            self.flush_shown(arrived, outputs);
                        }
                    }
                    // Filed: the chunk's old media is the
                    // background scan's to queue, paced and under
                    // the download settings — not this lane's.
                    shown.push(Output::HistoryFiled);
                    // A recovery chain in progress pages back
                    // one more from this chunk's oldest message
                    // in the chat asked for, while pages remain
                    // and the chunk brought messages: a short
                    // page is not proof the phone has no more
                    // (it filters what it sends), so only an
                    // empty answer or the pages running out
                    // ends the chain.
                    if on_demand && !self.recovering.is_empty() {
                        // An empty answer names no chat (fix566):
                        // it ends the oldest chain still waiting.
                        // Before, it ended none — the finished
                        // entire chain stood in the map for the
                        // rest of the launch, filtering every
                        // later recovery page as skipped.
                        if carried.is_empty()
                            && let Some(asked) = self
                                .recovering
                                .iter()
                                .min_by_key(|(_, (_, _, _, order))| *order)
                                .map(|(chat, _)| chat.clone())
                        {
                            self.recovering.remove(&asked);
                            natizap_ui::log_note(&format!(
                                "history recovery: chain done chat={} page_messages=0",
                                asked.as_str()
                            ));
                        }
                        let mut oldest: HashMap<ChatId, (usize, Anchor)> = HashMap::new();
                        for change in &changes {
                            if let MessageChange::Received(message) = change {
                                let entry =
                                    oldest.entry(message.chat.clone()).or_insert_with(|| {
                                        (
                                            0,
                                            Anchor {
                                                id: message.id.clone(),
                                                from_me: message.from_me,
                                                sent_at: message.sent_at,
                                            },
                                        )
                                    });
                                entry.0 += 1;
                                if message.sent_at < entry.1.sent_at {
                                    entry.1 = Anchor {
                                        id: message.id.clone(),
                                        from_me: message.from_me,
                                        sent_at: message.sent_at,
                                    };
                                }
                            }
                        }
                        // Chats in the chunk no chain ask names
                        // (a page asked for one chat can carry
                        // others): counted, one summary line,
                        // never a line per chat.
                        let mut unmatched = 0usize;
                        for (chat, (count, anchor)) in oldest {
                            // The chunk may file the chat under
                            // its other address (LID vs phone):
                            // match the pending ask by seat.
                            let asked = if self.recovering.contains_key(&chat) {
                                Some(chat.clone())
                            } else {
                                self.seats
                                    .values()
                                    .filter(|seat| {
                                        seat.chat.addresses.contains(&chat) || seat.chat.id == chat
                                    })
                                    .find_map(|seat| {
                                        let (address, _) = recent_anchor(seat);
                                        self.recovering.contains_key(&address).then_some(address)
                                    })
                            };
                            let Some(asked) = asked else {
                                unmatched += 1;
                                continue;
                            };
                            let Some((left, last, floor, order)) = self.recovering.remove(&asked) else {
                                continue;
                            };
                            if last == anchor.id {
                                // The same page again — a second
                                // asker, a resent chunk, or the
                                // phone answering the next ask
                                // with nothing older. It must not
                                // kill the chain: keep the pages
                                // left and wait for a chunk that
                                // actually pages back.
                                natizap_ui::log_note(&format!(
                                    "history recovery: duplicate page chat={} messages={count}, chain kept waiting",
                                    asked.as_str()
                                ));
                                self.recovering.insert(asked, (left, last, floor, order));
                                continue;
                            }
                            if floor > 0 && anchor.sent_at < floor {
                                // Today sync (fix563): this page
                                // reached before today, so every
                                // further page is older still.
                                // Stop here; do not page on.
                                natizap_ui::log_note(&format!(
                                    "history recovery: today sync done chat={} reached before today, stopping",
                                    asked.as_str()
                                ));
                                continue;
                            }
                            if left == 0 || count == 0 {
                                natizap_ui::log_note(&format!(
                                    "history recovery: chain done chat={} page_messages={count}",
                                    asked.as_str()
                                ));
                                continue;
                            }
                            let order = next_order(&self.recovering);
                            self.recovering.insert(
                                asked.clone(),
                                (left - 1, anchor.id.clone(), floor, order),
                            );
                            natizap_ui::log_note(&format!(
                                "history recovery: next page chat={} before_at={} pages_left={}",
                                asked.as_str(),
                                anchor.sent_at,
                                left - 1
                            ));
                            shown.push(Output::Resend {
                                chat: asked,
                                before: anchor,
                                count: PHONE_PAGE,
                            });
                        }
                        if unmatched > 0 {
                            natizap_ui::log_note(&format!(
                                "history recovery: chunk carried {unmatched} chats matched no pending ask"
                            ));
                        }
                    }
                } else {
                    log_error(self.store.apply(&changes), "could not store messages");
                }
            }
            Input::Aside(aside) => {
                if !self.blocked {
                    keep_aside(&self.store, &aside);
                }
            }
            Input::Apply(change) => {
                if self.blocked {
                    return;
                }
                for seat in self.seats.values_mut() {
                    seat.refresh |= touches(&seat.chat, std::slice::from_ref(&change));
                }
                log_error(self.store.apply(&[*change]), "could not store a message");
            }
            Input::ApplyBatch(changes) => {
                if self.blocked || changes.is_empty() {
                    return;
                }
                for seat in self.seats.values_mut() {
                    seat.refresh |= touches(&seat.chat, &changes);
                }
                // Sliced like a history chunk: one transaction
                // of thousands of relinks/rebuilt bubbles held
                // the worker while a chat opening queued in
                // control behind it, and the pane stood blank
                // for the whole batch. Between slices the
                // control lane files and an opened chat shows.
                for slice in changes.chunks(HISTORY_SLICE) {
                    log_error(self.store.apply(slice), "could not store messages");
                    let mut waiting = Vec::new();
                    drain(&lanes.control, CONTROL_PASS, &mut waiting);
                    let urgent = waiting.iter().any(shows_at_once);
                    for input in waiting {
                        self.file(input, lanes, outputs, arrived, shown);
                        self.flush_opened(arrived, outputs);
                    }
                    if urgent {
                        self.flush_shown(arrived, outputs);
                    }
                }
            }
        }
    }
}

/// The chat list's latest message when its bubble is missing
/// from the store (fix560): a text preview carries the whole
/// message, so it can be filed again exactly; other kinds
/// return a textless marker only to force the phone recovery
/// ask, and are never filed as a bubble.
fn preview_bubble(store: &MessageStore, chat: &OpenChat) -> Option<Message> {
    let id = chat.last_id.as_deref().filter(|id| !id.is_empty())?;
    if store.has_message_id(id) {
        return None;
    }
    // A local- id was never accepted under that name; only a
    // real id rebuilds, the phone ask covers the rest.
    let text = (chat.last_kind == Some(ContentKind::Text)
        && !chat.last_deleted
        && !id.starts_with("local-"))
    .then(|| chat.last_text.clone())
    .flatten()
    .filter(|text| !text.is_empty());
    Some(Message {
        chat: chat.id.clone(),
        id: id.to_owned(),
        from_me: chat.last_from_me,
        sender: (!chat.last_from_me)
            .then(|| chat.last_author_id.clone())
            .flatten(),
        author: chat.last_author.clone(),
        sent_at: chat.last_at?,
        kind: chat.last_kind.unwrap_or(ContentKind::Text),
        text,
        edited: false,
        deleted: chat.last_deleted,
        delivery: Delivery::Sent,
        quote: None,
        media: None,
        media_file: None,
        media_poster: None,
        starred: false,
        pinned_until: None,
        sender_phone: None,
        extra: None,
        forwarding: None,
        link: None,
        secret: None,
        view_once: None,
        local_note: None,
        separate: false,
    })
}

/// What changed in `seat`'s chat: its unread messages to acknowledge,
/// among `arrived`, and its rows when they are to be read.
fn show(
    store: &MessageStore,
    seat: &mut Seat,
    arrived: &mut Vec<(ChatId, Unread)>,
    asked: &mut HashSet<ChatId>,
    recovered: &mut HashSet<ChatId>,
    recovering: &mut HashMap<ChatId, (u32, String, i64, u64)>,
) -> Vec<Output> {
    let chat = &seat.chat;
    let mut shown = Vec::new();
    let mut unread: Vec<Unread> = Vec::new();
    arrived.retain(|(at, message)| {
        let mine = *at == chat.id;
        if mine {
            unread.push(message.clone());
        }
        !mine
    });
    if seat.opened && chat.unread > 0 {
        match store.latest_incoming(&chat.addresses, chat.unread) {
            Ok(messages) => unread.extend(messages.into_iter().map(|(_, message)| message)),
            Err(error) => tracing::error!(%error, "could not read unread messages"),
        }
    }
    if !unread.is_empty() {
        shown.push(Output::Unread {
            chat: chat.id.clone(),
            messages: unread,
            explicit: false,
        });
    }
    let mut full_window_due = false;
    if seat.opened || seat.refresh {
        // An opening chat first paints its newest screenful, read
        // with the smaller limit; the full window follows in the
        // refresh this asks for, behind rows already on screen.
        // A chat gone to an older message, or already paged back,
        // reads its whole window at once, as before.
        let first_paint = seat.opened && seat.reach.is_none() && seat.extra == 0;
        let (rows, resend, oldest) = thread(
            store,
            chat,
            &seat.members,
            seat.reach,
            seat.extra,
            first_paint.then_some(FIRST_PAINT_MESSAGES),
            seat.filter,
        );
        // Always: the first paint skips reactions, votes, pins,
        // notes and download jobs (see `thread`), and this full
        // read behind it brings them, however short the chat is.
        if first_paint {
            full_window_due = true;
        }
        let blank = matches!(&rows, Output::Thread { items, .. } if items.is_empty());
        if let Output::Thread { older, .. } = &rows {
            seat.older = *older;
        }
        seat.oldest = oldest;
        shown.push(rows);
        shown.extend(resend.filter(|_| asked.insert(chat.id.clone())));
        // The chat list's preview is newer than anything filed
        // here: its latest message itself is missing. This was
        // the UI's own preview ask, a second asker beside this
        // one whose duplicate chunk then met the chain; the
        // worker is the single asker now, and a preview still
        // newer on a later opening asks again even though the
        // once-per-launch ask already ran.
        let preview_newer = seat.opened
            && seat.filter.is_none()
            && chat.id.is_conversation()
            && (chat.last_at.is_some_and(|at| {
                store
                    .latest_sent_at(&chat.addresses)
                    .is_none_or(|newest| at > newest)
            }) || chat
                .last_id
                .as_deref()
                .is_some_and(|id| !id.is_empty() && !store.has_message_id(id)));
        // Nothing kept here and the phone has more: ask it for the
        // newest messages once, rather than leave the chat blank until
        // someone presses for older ones. `go_back` counts back from
        // just after the chat's latest message then.
        if blank
            && seat.filter.is_none()
            && chat.id.is_conversation()
            && seat.older == Older::OnPhone
            && !seat.asked_recent
        {
            seat.asked_recent = true;
            recovered.insert(chat.id.clone());
            shown.extend(go_back(seat));
        } else if seat.opened
            && seat.filter.is_none()
            && chat.id.is_conversation()
            && (recovered.insert(chat.id.clone()) || preview_newer)
        {
            // Recover what a rolled-back store batch lost (the
            // constraint-failed rounds): a sent message whose
            // Sending, Accepted and echo all rolled back left
            // no row here, and newer messages after it mean
            // Load earlier (which pages before the oldest
            // shown) never reaches the gap. Once per chat per
            // launch — and again whenever the preview stands
            // newer than anything filed — on
            // opening, ask the phone for the recent page
            // ending at the chat list's latest message; what
            // is already kept dedupes on filing, a stale local
            // clock row settles against its real copy in the
            // store, and nothing is ever resent. Paced by the
            // user opening chats. One page was not deep enough
            // in a busy chat (a morning gap under an evening of
            // messages), so the ask chains: each answering
            // chunk pages back one more, AUTO_RECOVERY_PAGES
            // pages in all, then stops.
            let page = recent_page(seat, store);
            if let Output::Resend { chat, .. } = &page {
                let order = next_order(recovering);
                recovering.insert(
                    chat.clone(),
                    (AUTO_RECOVERY_PAGES - 1, String::new(), 0, order),
                );
                natizap_ui::log_note(&format!(
                    "history recovery: auto ask chat={} pages={AUTO_RECOVERY_PAGES}",
                    chat.as_str()
                ));
            }
            shown.push(page);
        }
    }
    seat.opened = false;
    // A first paint that filled its screenful asks for the full
    // window behind it; every other showing settles here.
    seat.refresh = full_window_due;
    shown
}

/// Messages shown before one the user went to, so it does not open at the
/// very top of the chat.
const REACH_CONTEXT: usize = 20;

/// How many unread messages a chat marked read acknowledges: the newest
/// ones carry the receipt, and WhatsApp counts the rest read with them.
const ACKNOWLEDGED: u32 = 50;

/// The messages the phone sends back at a time.
const PHONE_PAGE: u8 = 50;

/// Pages the automatic recovery on opening chains through:
/// one page (fix409). Four chained pages on every open/search
/// result made the app hang while messages arrived; deeper
/// recovery stays manual/scroll-driven.
const AUTO_RECOVERY_PAGES: u32 = 1;

/// The recent page of `seat`'s chat, asked of the phone to
/// recover any message this computer lost: counting back from
/// the chat list's latest message, exact anchor when known.
fn recent_page(seat: &Seat, store: &MessageStore) -> Output {
    let (chat, mut before) = recent_anchor(seat);
    // The phone answers an on-demand history ask only for a
    // real message key. An empty id at last_at + 1 (fix230)
    // named a message that does not exist, and the phone
    // silently sent nothing back: asks logged, no chunk, no
    // chain, missing messages never filled. When the preview
    // carries no id, anchor at the newest real message kept
    // here instead; the page counts back from it and meets
    // the gap below it.
    if before.id.is_empty() || before.id.starts_with("local-") {
        if let Some((id, from_me, sent_at)) = store.latest_anchor(&seat.chat.addresses) {
            before = Anchor {
                id,
                from_me,
                sent_at,
            };
        }
    }
    Output::Resend {
        chat,
        before,
        count: PHONE_PAGE,
    }
}

/// The next ask order for a recovery chain (fix566): one past
/// the newest chain still waiting, so an empty answer can end
/// the oldest of them.
fn next_order(recovering: &HashMap<ChatId, (u32, String, i64, u64)>) -> u64 {
    recovering
        .values()
        .map(|(_, _, _, order)| *order)
        .max()
        .map_or(0, |order| order + 1)
}

/// Whether two addresses name the same open chat (fix566):
/// equal, or both among one seat's addresses (phone number
/// and LID of one contact).
fn same_seat(seats: &HashMap<Pane, Seat>, chat: &ChatId, asked: &ChatId) -> bool {
    chat == asked
        || seats.values().any(|seat| {
            (seat.chat.id == *chat || seat.chat.addresses.contains(chat))
                && (seat.chat.id == *asked || seat.chat.addresses.contains(asked))
        })
}

/// The pages a manual recovery asks for (fix566): every
/// address of a one-to-one chat, because the phone keeps the
/// phone-number and LID conversations apart — asking only
/// the number address answered empty for a contact whose
/// history stands under the LID, and today's messages on the
/// phone never recovered. Every address anchors at the
/// preview message: whichever conversation holds it answers
/// with the page before it (today's missing messages), the
/// other answers empty and its chain ends. Anchoring the
/// other address at its newest stored message instead would
/// page before that and miss everything newer. A group or
/// bot is asked once, by its own address.
/// What a manual recovery asks the phone for (fix567b,
/// superseding fix567's empty-anchor page ask). Today sync
/// (a positive floor, local midnight) is one full history
/// sync for that day — `request_full_history_sync` from the
/// floor, duration 1 day — not a page before an anchor: a
/// page anchored at or before a stale preview can never
/// carry today messages newer than it, which is how today
/// messages on the phone stayed missing. The answer files
/// through the ordinary history-sync path, deduping what
/// already stands. Recent and entire recovery keep paging
/// this chat's addresses as before.
fn manual_recovery(seat: &Seat, store: &MessageStore, floor: i64) -> Vec<Output> {
    if floor > 0 {
        // fix570: live log fix569 — full history refused
        // (ERROR_REQUEST_ON_NON_SMB_PRIMARY, a normal phone
        // is not an SMB primary) and the empty-anchor
        // newest-page asks got no chunk at all: the phone
        // ignores a PDO page ask whose oldest_msg_id names
        // no message it holds. So today sync anchors at
        // the preview message itself (a real id) with the
        // present as its timestamp: the page counted back
        // from now includes today messages newer than a
        // stale preview, and the floor chain pages back
        // to midnight dropping older. Both addresses, as
        // the phone keeps them apart (fix566).
        return newest_pages(seat);
    }
    manual_pages(seat, store)
}

/// The newest page of every address of `seat` (fix570):
/// anchored at the preview message id with the present
/// timestamp — an empty anchor id is ignored by the phone
/// (no chunk, live fix569), a real id at now pages back
/// from the present, today included however stale the
/// preview stands.
fn newest_pages(seat: &Seat) -> Vec<Output> {
    let (primary, anchor) = recent_anchor(seat);
    let mut addresses: Vec<ChatId> = Vec::new();
    if seat.chat.id.is_conversation() {
        for address in std::iter::once(&primary).chain(seat.chat.addresses.iter()) {
            if !addresses.contains(address) {
                addresses.push(address.clone());
            }
        }
    } else {
        addresses.push(primary);
    }
    let now = Local::now().timestamp();
    addresses
        .into_iter()
        .map(|chat| Output::Resend {
            chat,
            before: Anchor {
                id: anchor.id.clone(),
                from_me: anchor.from_me,
                sent_at: now,
            },
            count: PHONE_PAGE,
        })
        .collect()
}

fn manual_pages(seat: &Seat, store: &MessageStore) -> Vec<Output> {
    let (primary, _) = recent_anchor(seat);
    if !seat.chat.id.is_conversation() {
        return vec![recent_page(seat, store)];
    }
    let mut addresses: Vec<ChatId> = Vec::new();
    for address in std::iter::once(&primary).chain(seat.chat.addresses.iter()) {
        if !addresses.contains(address) {
            addresses.push(address.clone());
        }
    }
    addresses
        .into_iter()
        .map(|address| {
            if address == primary {
                return recent_page(seat, store);
            }
            let (_, before) = recent_anchor(seat);
            Output::Resend {
                chat: address,
                before,
                count: PHONE_PAGE,
            }
        })
        .collect()
}

/// Where a recent-page ask counts back from: just after the
/// chat's latest message as the chat list knows it (`last_at`),
/// not from now, so the page meets the chat's last message and
/// includes it.
fn recent_anchor(seat: &Seat) -> (ChatId, Anchor) {
    let now = Local::now().timestamp();
    // Just after the latest message, empty id: the phone pages
    // back from the anchor and excludes the anchor message
    // itself, so anchoring at the latest message (the preview
    // id) meant a missing latest message — a sent file the
    // list previewed but no bubble showed — could never be in
    // the page asked for. Counting from just after it includes
    // it and the 49 before it.
    // Exact second of the latest message, with its real id
    // below: the anchor must name a message the phone holds.
    let sent_at = seat.chat.last_at.map_or(now, |at| at.min(now));
    // A group is asked by its group address; a one-to-one chat
    // by its phone-number address when known (the LID alias is
    // not where the phone keeps the conversation).
    let address = if seat.chat.id.is_group() || seat.chat.id.is_bot() {
        seat.chat.id.clone()
    } else {
        seat.chat
            .addresses
            .iter()
            .find(|a| a.as_str().ends_with("@s.whatsapp.net"))
            .cloned()
            .unwrap_or_else(|| seat.chat.id.clone())
    };
    (
        address,
        Anchor {
            id: seat
                .chat
                .last_id
                .clone()
                .filter(|id| !id.is_empty())
                .unwrap_or_default(),
            from_me: seat.chat.last_from_me,
            sent_at,
        },
    )
}

/// Shows `seat` the messages before those it shows: the next ones kept
/// here, or else asks the phone for some, which arrive as a history sync.
fn go_back(seat: &mut Seat) -> Option<Output> {
    match seat.older {
        Older::Stored => {
            seat.extra += SHOWN_MESSAGES;
            seat.refresh = true;
            None
        }
        Older::OnPhone => {
            // Nothing shown yet: there is no oldest message to
            // count back from, so ask for the newest ones
            // there are (see `recent_anchor`). Without this a
            // chat with nothing kept on this computer could
            // never be filled from the phone at all.
            let (chat, before) = seat.oldest.clone().unwrap_or_else(|| recent_anchor(seat));
            seat.extra += usize::from(PHONE_PAGE);
            Some(Output::Resend {
                chat,
                before,
                count: PHONE_PAGE,
            })
        }
    }
}

/// The open chat's rows and what they need fetched, read from `store`,
/// the request for media its messages were filed without, and its
/// oldest message shown.
fn thread(
    store: &MessageStore,
    chat: &OpenChat,
    members: &Members,
    reach: Option<i64>,
    extra: usize,
    first_paint: Option<usize>,
    filter: Option<DateFilter>,
) -> (Output, Option<Output>, Option<(ChatId, Anchor)>) {
    // The filter's span, computed now: a quick filter chosen
    // yesterday covers today's days today.
    let span = filter.and_then(DateFilter::range);
    let reached = reach
        .and_then(|sent_at| {
            store
                .count_since(&chat.addresses, sent_at)
                .inspect_err(|error| tracing::error!(%error, "could not count messages"))
                .ok()
        })
        .map_or(0, |count| count + REACH_CONTEXT);
    let limit = first_paint.unwrap_or_else(|| SHOWN_MESSAGES.max(reached) + extra);
    let messages = match span {
        Some((from, until)) => store.history_between(&chat.addresses, from, until, limit),
        None => store.latest(&chat.addresses, limit),
    }
    .unwrap_or_else(|error| {
        tracing::error!(%error, "could not read messages");
        Vec::new()
    });
    // First paint is rows only: reactions, votes, pin entries,
    // group notes, pinned bar and download jobs are six more
    // store reads, and none of them is the message text the user
    // is waiting for. The full-window read queued behind every
    // first paint brings them a moment later.
    let quick = first_paint.is_some();
    let reactions = if quick {
        HashMap::new()
    } else {
        store.reactions(&messages).unwrap_or_else(|error| {
            tracing::error!(%error, "could not read reactions");
            HashMap::new()
        })
    };
    let votes = if quick {
        HashMap::new()
    } else {
        store.votes(&messages).unwrap_or_else(|error| {
            tracing::error!(%error, "could not read votes");
            HashMap::new()
        })
    };
    // The pin entries standing among the messages shown: from
    // the oldest of them on, so one older than the window waits
    // until the chat is shown back to it.
    let since = messages.first().map_or(0, |message| message.sent_at);
    let mut pin_notices = if quick {
        Vec::new()
    } else {
        store
            .pin_notices(&chat.addresses, since)
            .unwrap_or_else(|error| {
                tracing::error!(%error, "could not read the pin entries");
                Vec::new()
            })
    };
    // The group changes standing among them, from the same moment.
    let mut notes = if quick {
        Vec::new()
    } else {
        store.notes(&chat.addresses, since).unwrap_or_else(|error| {
            tracing::error!(%error, "could not read the group changes");
            Vec::new()
        })
    };
    if let Some((_, until)) = span {
        pin_notices.retain(|notice| notice.at < until);
        notes.retain(|note| note.at < until);
    }
    let addons = Addons {
        reactions: &reactions,
        votes: &votes,
        pin_notices: &pin_notices,
        notes: &notes,
    };
    let rows = items(&messages, &addons, &chat.title, members).into();
    let resend = resend(&messages);
    // What the user deleted on the storage page stays deleted: it
    // is not fetched (nor its still downloaded) on sight again,
    // however the automatic-download rules stand. A press in the
    // chat still fetches it.
    let forgotten = if quick {
        HashSet::new()
    } else {
        store.forgotten_ids(&messages).unwrap_or_else(|error| {
            tracing::error!(%error, "could not read the forgotten attachments");
            HashSet::new()
        })
    };
    // No download or poster jobs from the quick paint either:
    // the full read behind it asks for the same files, and a
    // forgotten attachment must never be fetched on sight.
    let fetch: Vec<_> = if quick {
        Vec::new()
    } else {
        fetch_on_sight(&messages)
            .into_iter()
            .filter(|fetch| !forgotten.contains(&fetch.message_id))
            .collect()
    };
    let posters: Vec<_> = if quick {
        Vec::new()
    } else {
        posters_on_sight(&messages)
            .into_iter()
            .filter(|job| !forgotten.contains(&job.fetch.message_id))
            .collect()
    };
    let pinned = if quick {
        Vec::new()
    } else {
        store
            .pinned_messages(&chat.addresses, Local::now().timestamp())
            .unwrap_or_else(|error| {
                tracing::error!(%error, "could not read the pinned messages");
                Vec::new()
            })
            .iter()
            .map(|message| Pinned {
                id: message.id.clone().into(),
                text: Summary::of(message),
                sent_at: message.sent_at,
                from_me: message.from_me,
                participant: message.sender.clone().filter(|_| !message.from_me),
            })
            .collect()
    };
    // Fewer than asked for: the store holds no more of the chat.
    // A full first paint says nothing either way; the full window
    // read behind it settles it, and Stored keeps the way back
    // open meanwhile.
    let older = if span.is_some() {
        // Paging back stays inside the span; the phone is never
        // asked for days the filter excludes.
        Older::Stored
    } else if first_paint.is_some() && messages.len() >= limit {
        Older::Stored
    } else if messages.len() < limit {
        Older::OnPhone
    } else {
        Older::Stored
    };
    let oldest = messages.first().map(|message| {
        (
            message.chat.clone(),
            Anchor {
                id: message.id.clone(),
                from_me: message.from_me,
                sent_at: message.sent_at,
            },
        )
    });
    let thread = Output::Thread {
        chat: chat.id.clone(),
        items: rows,
        fetch,
        posters,
        pinned,
        older,
        quick,
    };
    (thread, resend, oldest)
}

/// Asks for the messages from the oldest to the newest of `messages`
/// (oldest first) that should carry media, contacts or a poll but were
/// filed without them,
/// counting back from the message after them.
fn resend(messages: &[Message]) -> Option<Output> {
    let lacking = |message: &Message| {
        let media = matches!(
            message.kind,
            ContentKind::Photo
                | ContentKind::Video
                | ContentKind::Sticker
                | ContentKind::Audio
                | ContentKind::VoiceMessage
                | ContentKind::Document
        );
        let extra = matches!(message.kind, ContentKind::Contact | ContentKind::Poll);
        !message.deleted
            && ((media && message.media.is_none()) || (extra && message.extra.is_none()))
    };
    let oldest = messages.iter().position(lacking)?;
    let newest = messages.iter().rposition(lacking)?;
    let anchor = messages.get(newest + 1)?;
    // The phone answers at most 50 at a time.
    let count = u8::try_from(newest + 1 - oldest).unwrap_or(u8::MAX).min(50);
    Some(Output::Resend {
        chat: anchor.chat.clone(),
        before: Anchor {
            id: anchor.id.clone(),
            from_me: anchor.from_me,
            sent_at: anchor.sent_at,
        },
        count,
    })
}

/// Messages others sent to the chat on screen: read as they arrive.
fn arrivals<'a>(
    open: &'a OpenChat,
    changes: &'a [MessageChange],
) -> impl Iterator<Item = Unread> + 'a {
    changes.iter().filter_map(move |change| match change {
        MessageChange::Received(message)
            if !message.from_me && open.addresses.contains(&message.chat) =>
        {
            Some(Unread {
                id: message.id.clone(),
                sender: message.sender.clone(),
            })
        }
        _ => None,
    })
}

fn touches(open: &OpenChat, changes: &[MessageChange]) -> bool {
    changes.iter().any(|change| {
        change
            .chat()
            .is_none_or(|chat| *chat == open.id || open.addresses.contains(chat))
    })
}

/// Phone JID (no device part) from a JID string, `None` for a LID
/// or anything else: the owner is named by phone, never by LID.
fn phone_jid(jid: &str) -> Option<String> {
    let (user, server) = jid.split_once('@')?;
    (server == "s.whatsapp.net")
        .then(|| format!("{}@{server}", user.split(':').next().unwrap_or(user)))
}

/// This account's phone JID from its addresses (phone + LID).
fn own_phone_jid(account: &Account) -> Option<String> {
    account
        .addresses()
        .iter()
        .find_map(|id| phone_jid(id.as_str()))
}

/// Whether `phone` (as last known, with/without `+`) is `linked`'s number.
fn same_number(phone: &str, linked: &str) -> bool {
    let digits = |t: &str| -> String { t.chars().filter(char::is_ascii_digit).collect() };
    let (phone, linked) = (
        digits(phone),
        digits(linked.split('@').next().unwrap_or(linked)),
    );
    !phone.is_empty() && phone == linked
}

fn backup_before_clear(store: &MessageStore, path: &Path) -> rusqlite::Result<PathBuf> {
    let stamp = Local::now().format("%Y%m%d-%H%M%S%.3f");
    let backup = path.with_extension(format!("db.bak-{stamp}-{}", std::process::id()));
    store.backup_to(&backup)?;
    Ok(backup)
}

/// Settles whose history the store holds for `linked`: pairing claims;
/// start/Connected seeds legacy owner or retries a blocked/differing
/// claim. Notice only after a real clear; failed backup/clear keeps
/// rows+old owner, marks blocked, nothing shown/filed meanwhile.
fn settle_owner(
    store: &mut MessageStore,
    linked: &str,
    pairing: bool,
    store_path: &Path,
    known_phone: &Option<String>,
    blocked: &mut bool,
) {
    let unblock = |blocked: &mut bool| {
        *blocked = false;
        crate::health::set_exposure_blocked(store_path, false);
    };
    // An explicit log out left its marker beside the store: the
    // account's data goes whoever links next, with no `.bak`
    // copy. The done file tells the next start this store was
    // already cleared, so the new account's data is not deleted
    // then; the marker itself stands until both stores are done.
    let account_dir = store_path.parent().unwrap_or(store_path);
    let explicit_logout = account_dir.join("logged-out").exists();
    let mark_done = |explicit_logout: bool| {
        if explicit_logout {
            let _ = std::fs::write(account_dir.join("logged-out-messages-cleared"), "");
        }
    };
    // Same account relinking before owner was seeded: last-known
    // number proves history is its own; name it, clear nothing.
    if pairing
        && !explicit_logout
        && matches!(store.owner_jid(), Ok(None))
        && (matches!(store.blocked_jid(), Ok(None))
            || matches!(store.blocked_jid(), Ok(Some(ref b)) if b == linked))
        && known_phone
            .as_deref()
            .is_some_and(|p| same_number(p, linked))
    {
        match store.seed_owner(linked) {
            Ok(_) => {
                tracing::info!("store owner: {linked}");
                unblock(blocked);
            }
            Err(error) => tracing::error!(%error, "could not name the store owner"),
        }
        return;
    }
    let claim = if pairing {
        true
    } else {
        match (store.owner_jid(), store.blocked_jid()) {
            (Ok(Some(current)), Ok(marker)) => {
                explicit_logout || current != linked || marker.is_some()
            }
            (Ok(None), Ok(Some(_))) => true,
            (Ok(None), Ok(None)) if explicit_logout => true,
            (Ok(None), Ok(None)) => {
                match store.seed_owner(linked) {
                    Ok(_) => {
                        tracing::info!("store owner: {linked}");
                        unblock(blocked);
                    }
                    Err(error) => tracing::error!(%error, "could not name the store owner"),
                }
                return;
            }
            (Err(error), _) | (_, Err(error)) => {
                tracing::error!(%error, "could not read the store owner");
                *blocked = true;
                crate::health::set_exposure_blocked(store_path, true);
                crate::health::set_notice(
                    store_path,
                    format!(
                        "The message store's owner could not be read ({error}), so its messages are kept untouched and not shown until that is resolved. Copy diagnostics and send the report."
                    ),
                );
                return;
            }
        }
    };
    if !claim {
        tracing::info!("store owner: {linked}");
        unblock(blocked);
        return;
    }
    match store.claim_owner(linked, explicit_logout, |s| {
        backup_before_clear(s, store_path)
    }) {
        Ok(OwnerClaim::Claimed { cleared: None }) => {
            tracing::info!("store owner: {linked}");
            mark_done(explicit_logout);
            unblock(blocked);
        }
        Ok(OwnerClaim::Claimed {
            cleared: Some(backup),
        }) => {
            tracing::info!("store owner: {linked}");
            match &backup {
                Some(backup) => {
                    crate::health::set_notice(
                        store_path,
                        format!(
                            "A different account is paired, so the previous account's messages were backed up whole to {} and cleared from the store. Copy diagnostics and send the report if that was not intended.",
                            backup.display()
                        ),
                    );
                    crate::health::note(
                        store_path,
                        format!(
                            "paired as {linked}: backed up to {}, cleared the previous account's messages",
                            backup.display()
                        ),
                    );
                }
                None => {
                    crate::health::note(
                        store_path,
                        format!(
                            "paired as {linked}: previous account logged out explicitly, its messages cleared with no backup copy"
                        ),
                    );
                }
            }
            mark_done(explicit_logout);
            // Photo-draft files go with their cleared index, only now.
            let drafts = crate::photo_drafts::drafts_dir(store_path);
            if let Err(error) = std::fs::remove_dir_all(&drafts)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                tracing::warn!(%error, "could not delete the photo drafts");
            }
            unblock(blocked);
        }
        Ok(OwnerClaim::ClearedUnnamed { backup, error }) => {
            let kept = match &backup {
                Some(backup) => format!("backed up whole to {} and cleared", backup.display()),
                None => "cleared with no backup copy, as the explicit log out asked".to_owned(),
            };
            crate::health::set_notice(
                store_path,
                format!(
                    "A different account is paired, so the previous account's messages were {kept} from the store, but naming the new owner failed ({error}); it retries on reconnect. Copy diagnostics and send the report."
                ),
            );
            mark_done(explicit_logout);
            unblock(blocked);
        }
        Ok(OwnerClaim::Kept {
            owner: previous,
            backup,
            error,
        }) => {
            let previous = previous.as_deref().unwrap_or("a previous account");
            let kept = match &backup {
                Some(b) => format!(
                    "were backed up whole to {} but could not be cleared ({error})",
                    b.display()
                ),
                None => format!("could not be backed up ({error})"),
            };
            crate::health::set_notice(
                store_path,
                format!(
                    "A different account is paired, but the previous account's messages {kept}, so they were kept, untouched, in {} under {previous}, and are not shown or filed into as the new account's. Restart to retry; copy diagnostics and send the report.",
                    store_path.display()
                ),
            );
            *blocked = true;
            crate::health::set_exposure_blocked(store_path, true);
        }
        Err(error) => {
            *blocked = true;
            crate::health::set_exposure_blocked(store_path, true);
            crate::health::set_notice(
                store_path,
                format!(
                    "The message store could not be claimed for the paired account ({error}), so the previous account's messages are kept untouched and not shown. Copy diagnostics and send the report."
                ),
            );
        }
    }
}

fn open_store(path: &Path) -> Option<(MessageStore, bool)> {
    // Busy/locked (another copy still closing) retried; any other
    // error will not heal by waiting. File never moved/deleted/
    // replaced: it holds history WhatsApp will not send again.
    let mut attempt = 0;
    let mut busy = false;
    let error = loop {
        attempt += 1;
        match MessageStore::open(path) {
            Ok(store) => {
                crate::health::clear_fallback(path);
                crate::health::note(
                    path,
                    format!(
                        "opened the message store {} (attempt {attempt})",
                        path.display()
                    ),
                );
                return Some((store, false));
            }
            Err(error) => {
                busy = matches!(
                    error.sqlite_error_code(),
                    Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
                );
                tracing::warn!(%error, path = %path.display(), attempt, busy, "could not open the message store");
                if !busy || attempt >= 6 {
                    break error;
                }
                std::thread::sleep(std::time::Duration::from_secs(2));
            }
        }
    };
    crate::health::set_fallback(
        path,
        if busy {
            format!(
                "The message store {} could not be opened ({error}), so this run keeps messages in memory only and chats look empty. The file itself is untouched; quit any other copy of the app and restart. Copy diagnostics and send the report.",
                path.display()
            )
        } else {
            format!(
                "The message store {} could not be opened ({error}), so this run keeps messages in memory only and chats look empty. The file itself is untouched and was not moved; this build may need updating to open it. Copy diagnostics and send the report.",
                path.display()
            )
        },
    );
    MessageStore::in_memory()
        .inspect_err(|error| tracing::error!(%error, "could not create an in-memory store"))
        .ok()
        .map(|store| (store, true))
}

fn log_error(result: rusqlite::Result<()>, context: &str) {
    if let Err(error) = result {
        // Into the log file too: a rolled-back batch is a
        // received message that never shows, and tracing alone
        // left Copy diagnostics with nothing to prove it.
        natizap_ui::log_note(&format!("{context}: {error}"));
        tracing::error!(%error, "{context}");
    }
}

/// Keeps what waits beside the messages: drafts, messages to send later,
/// quick replies, transcripts and reminders.
fn keep_aside(store: &MessageStore, aside: &Aside) {
    let kept = match aside {
        Aside::Draft(chat, draft) => {
            store.keep_draft(chat, draft.as_ref().map(|(text, at)| (text.as_str(), *at)))
        }
        Aside::Schedule(scheduled) => store.schedule(scheduled),
        Aside::Unschedule(id) => store.unschedule(id),
        Aside::QuickReply(word, text) => store.keep_quick_reply(word, text.as_deref()),
        Aside::Transcript(id, text) => store.keep_transcript(id, text),
        Aside::Translation(id, into, from, text) => {
            store.keep_translation(id, into, from.as_deref(), text)
        }
        Aside::Remind(reminder) => store.remind(reminder),
        Aside::Unremind(id) => store.forget_reminder(id),
    };
    log_error(kept, "could not keep what waits beside the messages");
}

#[cfg(test)]
mod tests;
