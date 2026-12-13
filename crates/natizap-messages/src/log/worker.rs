//! The message store's worker: off the UI thread, it files every change and
//! rebuilds the rows of the chats on screen when they are affected.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::Local;
use natizap_protocol::whatsapp_rust::prelude::Event;
use natizap_protocol::{Account, Anchor, ChatId, ContentKind, PersonName, Ringing, Unread};

use super::{Aside, Input, Older, OpenChat, Output, Pane, Pinned, SHOWN_MESSAGES};
use crate::items::{Members, Summary, items};
use crate::media::{fetch_on_sight, posters_on_sight};
use crate::message::{Message, MessageChange};
use crate::poll::Addons;
use crate::store::MessageStore;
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
}

impl Seat {
    /// `chat`, just opened, its members named as `names` says.
    fn new(chat: OpenChat, names: &Arc<HashMap<ChatId, PersonName>>) -> Self {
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
        }
    }
}

/// Stores incoming changes and rebuilds the rows of the chats on screen,
/// one per pane, when they are affected, off the UI thread.
///
/// Two lanes (see `Queues`): control inputs — a chat opened above
/// all — are always handled before bulk work, and bulk work is
/// sliced, so a history-sync flood after a relink can never keep an
/// opened chat waiting behind thousands of events. That flood in a
/// single FIFO queue was why every chat stood on "Loading
/// messages…" even after batch 10 bounded the drain: the opened
/// chat itself was queued behind the flood.
/// Starts the worker on its own thread, with a watchdog: if the
/// queues hold work and the worker's heartbeat goes stale — blocked
/// on a database lock, a disk, anything — a fresh worker takes over
/// the lanes and the old one stands down when it wakes. A worker
/// that silently stopped once left 478 inputs waiting, the store
/// frozen, and every chat empty for the rest of the run.
pub(super) fn spawn(
    store_path: PathBuf,
    queues: super::SharedQueues,
    wake: async_channel::Receiver<()>,
    outputs: async_channel::Sender<Output>,
    account: Account,
    ringing: Ringing,
) {
    let epoch = {
        let mut queues = queues.lock().unwrap_or_else(|p| p.into_inner());
        queues.epoch += 1;
        queues.heartbeat = Some(std::time::Instant::now());
        queues.epoch
    };
    let worker = (
        store_path.clone(),
        Arc::clone(&queues),
        wake.clone(),
        outputs.clone(),
        account.clone(),
        ringing.restart(),
    );
    let _ = std::thread::Builder::new()
        .name("message-store".into())
        .spawn(move || {
            let (path, queues, wake, outputs, account, ringing) = worker;
            sync(path, queues, wake, outputs, account, ringing, epoch);
        });
    let _ = std::thread::Builder::new()
        .name("message-store-watchdog".into())
        .spawn(move || {
            loop {
                std::thread::sleep(std::time::Duration::from_secs(5));
                if outputs.is_closed() {
                    return;
                }
                let restart = {
                    let mut queues = queues.lock().unwrap_or_else(|p| p.into_inner());
                    let waiting = queues.control.len() + queues.history.len() + queues.bulk.len();
                    let stale = queues
                        .heartbeat
                        .is_some_and(|at| at.elapsed() > std::time::Duration::from_secs(20));
                    if waiting > 0 && stale {
                        tracing::error!(
                            waiting,
                            handled = queues.handled,
                            "message worker stopped answering; restarting it"
                        );
                        queues.epoch += 1;
                        queues.heartbeat = Some(std::time::Instant::now());
                        Some(queues.epoch)
                    } else {
                        None
                    }
                };
                if let Some(epoch) = restart {
                    let worker = (
                        store_path.clone(),
                        Arc::clone(&queues),
                        wake.clone(),
                        outputs.clone(),
                        account.clone(),
                        ringing.restart(),
                    );
                    let _ = std::thread::Builder::new()
                        .name("message-store".into())
                        .spawn(move || {
                            let (path, queues, wake, outputs, account, ringing) = worker;
                            sync(path, queues, wake, outputs, account, ringing, epoch);
                        });
                }
            }
        });
}

fn sync(
    store_path: PathBuf,
    queues: super::SharedQueues,
    wake: async_channel::Receiver<()>,
    outputs: async_channel::Sender<Output>,
    account: Account,
    ringing: Ringing,
    epoch: u64,
) {
    let Some(mut store) = open_store(&store_path) else {
        return;
    };
    let mut seats: HashMap<Pane, Seat> = HashMap::new();
    let mut names = Arc::default();
    // Chats whose missing media was asked for, once per launch.
    let mut asked: HashSet<ChatId> = HashSet::new();
    let mut translating = Sync::new(ringing);
    // Changes from bulk events, applied in slices between control
    // checks: one history chunk can hold thousands.
    let mut pending: std::collections::VecDeque<MessageChange> = Default::default();

    while wake.recv_blocking().is_ok() {
        while wake.try_recv().is_ok() {}
        loop {
            {
                let mut queues = queues.lock().unwrap_or_else(|p| p.into_inner());
                if queues.epoch != epoch {
                    tracing::warn!("superseded message worker standing down");
                    return;
                }
                queues.heartbeat = Some(std::time::Instant::now());
            }
            let mut arrived: Vec<(ChatId, Unread)> = Vec::new();
            let mut shown = Vec::new();

            // Control lane first, all of it. A burst of name updates
            // (the chat list renames as it syncs) keeps only the
            // last: each one refreshes every seat, and handling
            // fourteen of them rebuilt the open chat fourteen times
            // while bulk work waited.
            let mut controls: Vec<Input> = {
                let mut queues = queues.lock().unwrap_or_else(|p| p.into_inner());
                queues.control.drain(..).collect()
            };
            let names_waiting = controls
                .iter()
                .filter(|input| matches!(input, Input::Names(_)))
                .count();
            if names_waiting > 1 {
                let mut seen = 0;
                controls.retain(|input| {
                    if matches!(input, Input::Names(_)) {
                        seen += 1;
                        seen == names_waiting
                    } else {
                        true
                    }
                });
            }
            let handled = controls.len() as u64;
            for input in controls {
                handle(
                    input,
                    &mut store,
                    &mut seats,
                    &mut names,
                    &mut translating,
                    &account,
                    &mut pending,
                    &mut arrived,
                    &mut shown,
                );
            }
            show_seats(&store, &mut seats, &mut arrived, &mut asked, &mut shown);
            for output in shown.drain(..) {
                if outputs.try_send(output).is_err() {
                    return;
                }
            }

            // A burst of bulk work, history-sync chunks ahead of
            // routine events: expand many inputs, store them in
            // large slices, and rebuild the seats once at the end.
            // One input per pass, with the open chat rebuilt after
            // each (a receipt touches every seat, having no chat of
            // its own), drained a 458-input backlog at a rebuild
            // apiece and the phone's history answer waited behind
            // all of them. The burst is time-boxed so control is
            // rechecked often and the seats refresh while it goes.
            let burst = std::time::Instant::now();
            let mut handled_bulk = handled;
            loop {
                let control_waiting = {
                    let queues = queues.lock().unwrap_or_else(|p| p.into_inner());
                    !queues.control.is_empty()
                };
                if control_waiting {
                    break;
                }
                // Expand inputs until enough changes wait to store,
                // or the lanes run dry.
                let mut expanded = 0usize;
                while pending.len() < 2_000 && expanded < 128 {
                    let input = {
                        let mut queues = queues.lock().unwrap_or_else(|p| p.into_inner());
                        queues
                            .history
                            .pop_front()
                            .or_else(|| queues.bulk.pop_front())
                    };
                    let Some(input) = input else { break };
                    expanded += 1;
                    handled_bulk += 1;
                    handle(
                        input,
                        &mut store,
                        &mut seats,
                        &mut names,
                        &mut translating,
                        &account,
                        &mut pending,
                        &mut arrived,
                        &mut shown,
                    );
                }
                if pending.is_empty() {
                    break;
                }
                let slice: Vec<MessageChange> = pending.drain(..pending.len().min(1_000)).collect();
                for seat in seats.values_mut() {
                    seat.refresh |= touches(&seat.chat, &slice);
                    let chat = seat.chat.id.clone();
                    arrived
                        .extend(arrivals(&seat.chat, &slice).map(|unread| (chat.clone(), unread)));
                }
                let applied = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    log_error(store.apply(&slice), "could not store messages");
                }));
                if applied.is_err() {
                    tracing::error!("storing a slice of messages panicked; carrying on");
                }
                {
                    let mut queues = queues.lock().unwrap_or_else(|p| p.into_inner());
                    queues.handled += handled_bulk;
                    handled_bulk = 0;
                    queues.heartbeat = Some(std::time::Instant::now());
                    queues.pending_changes = pending.len();
                    if queues.bulk.len() + queues.history.len() > 100 {
                        tracing::info!(
                            history = queues.history.len(),
                            bulk = queues.bulk.len(),
                            pending = pending.len(),
                            handled = queues.handled,
                            "message worker draining a backlog"
                        );
                    }
                }
                if burst.elapsed() > std::time::Duration::from_millis(250) {
                    break;
                }
            }
            if handled_bulk > 0 {
                let mut queues = queues.lock().unwrap_or_else(|p| p.into_inner());
                queues.handled += handled_bulk;
                queues.pending_changes = pending.len();
            }
            show_seats(&store, &mut seats, &mut arrived, &mut asked, &mut shown);
            for output in shown {
                if outputs.try_send(output).is_err() {
                    return;
                }
            }
            let more = {
                let queues = queues.lock().unwrap_or_else(|p| p.into_inner());
                !queues.control.is_empty() || !queues.history.is_empty() || !queues.bulk.is_empty()
            };
            if !more && pending.is_empty() {
                break;
            }
        }
    }
}

/// Shows every seat that opened or changed.
fn show_seats(
    store: &MessageStore,
    seats: &mut HashMap<Pane, Seat>,
    arrived: &mut Vec<(ChatId, Unread)>,
    asked: &mut HashSet<ChatId>,
    shown: &mut Vec<Output>,
) {
    for seat in seats.values_mut() {
        if !seat.opened && !seat.refresh {
            continue;
        }
        let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            show(store, seat, arrived, asked)
        }));
        match read {
            Ok(outputs) => shown.extend(outputs),
            Err(_) => {
                tracing::error!(
                    chat = seat.chat.id.as_str(),
                    "reading a chat's messages panicked; carrying on"
                );
                seat.opened = false;
                seat.refresh = false;
            }
        }
    }
}

/// Handles one input. Bulk events only expand into `pending`; the
/// caller applies those in slices. One bad input must not kill the
/// worker: dead, it left every chat loading for the whole run.
#[allow(clippy::too_many_arguments)]
fn handle(
    input: Input,
    store: &mut MessageStore,
    seats: &mut HashMap<Pane, Seat>,
    names: &mut Arc<HashMap<ChatId, PersonName>>,
    translating: &mut Sync,
    account: &Account,
    pending: &mut std::collections::VecDeque<MessageChange>,
    arrived: &mut Vec<(ChatId, Unread)>,
    shown: &mut Vec<Output>,
) {
    let handled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        match input {
            Input::Close(pane) => {
                seats.remove(&pane);
            }
            Input::Refresh => {
                for seat in seats.values_mut() {
                    seat.refresh = true;
                }
            }
            Input::Reach(pane, sent_at) => {
                if let Some(seat) = seats.get_mut(&pane) {
                    seat.reach = Some(seat.reach.map_or(sent_at, |reach| reach.min(sent_at)));
                    seat.refresh = true;
                }
            }
            Input::Older(pane) => {
                if let Some(seat) = seats.get_mut(&pane) {
                    shown.extend(go_back(seat));
                }
            }
            Input::Open(pane, chat) => {
                seats.insert(pane, Seat::new(chat, names));
            }
            Input::Members(chat, known) => {
                for seat in seats.values_mut().filter(|seat| seat.chat.id == chat) {
                    seat.members = Members {
                        names: Arc::clone(names),
                        ..known.clone()
                    };
                    seat.refresh = true;
                }
            }
            Input::Names(known) => {
                *names = known;
                for seat in seats.values_mut() {
                    seat.members.names = Arc::clone(names);
                    seat.refresh = true;
                }
            }
            Input::Event(event) if matches!(*event, Event::PairSuccess(_)) => {
                // The one clear there is: a pairing whose JID differs
                // from the store owner's. The device part is stripped,
                // so relinking the same account (a new device number)
                // keeps its history; a different account never reads
                // or mixes with the previous one's.
                if let Event::PairSuccess(success) = &*event {
                    let linked = success.id.to_non_ad().to_string();
                    match store.owner_jid() {
                        Ok(Some(owner)) if owner != linked => {
                            crate::health::note(format!(
                                "paired as {linked}, store belonged to {owner}: clearing the previous account's messages"
                            ));
                            pending.clear();
                            log_error(store.clear(), "could not clear the message store");
                        }
                        Ok(_) => {}
                        Err(error) => {
                            tracing::error!(%error, "could not read the store owner");
                        }
                    }
                    log_error(
                        store.set_owner_jid(&linked),
                        "could not name the store owner",
                    );
                }
                for seat in seats.values_mut() {
                    seat.refresh = true;
                }
            }
            Input::Event(event) if matches!(*event, Event::LoggedOut(_)) => {
                // Never wipe on a LoggedOut event alone: it also fires
                // when the phone unlinks or the session drops, and the
                // history cannot be synced again. Clearing waits for
                // a pairing of a different account (above); explicit
                // log out deletes the account folder at the next
                // start, by the user's choice.
                crate::health::note(
                    "logged out event: message store kept, not cleared".into(),
                );
                tracing::warn!("logged out; keeping the message store");
                for seat in seats.values_mut() {
                    seat.refresh = true;
                }
            }
            Input::Event(event) => {
                let changes = translating.changes(&event);
                let changes = store.open_votes(changes, || account.addresses());
                pending.extend(changes);
            }
            Input::Aside(aside) => keep_aside(store, &aside),
            Input::Apply(change) => pending.push_back(*change),
        }
    }));
    if handled.is_err() {
        tracing::error!("the message worker panicked on an input; carrying on");
    }
    let _ = arrived;
}

/// Reads `chat`'s rows straight from `store`, bypassing the worker
/// queue entirely: opening a chat must show what is on disk even
/// while history sync floods the worker. The worker still refreshes
/// the seat afterwards with anything newer.
pub(super) fn read_output(store: &MessageStore, chat: &OpenChat, members: &Members) -> Output {
    thread(store, chat, members, None, 0).0
}

/// What changed in `seat`'s chat: its unread messages to acknowledge,
/// among `arrived`, and its rows when they are to be read.
fn show(
    store: &MessageStore,
    seat: &mut Seat,
    arrived: &mut Vec<(ChatId, Unread)>,
    asked: &mut HashSet<ChatId>,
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
            Ok(messages) => unread.extend(messages),
            Err(error) => tracing::error!(%error, "could not read unread messages"),
        }
    }
    if !unread.is_empty() {
        shown.push(Output::Unread {
            chat: chat.id.clone(),
            messages: unread,
        });
    }
    if seat.opened || seat.refresh {
        let (rows, resend, oldest) = thread(store, chat, &seat.members, seat.reach, seat.extra);
        if let Output::Thread { older, .. } = &rows {
            seat.older = *older;
        }
        seat.oldest = oldest;
        shown.push(rows);
        shown.extend(resend.filter(|_| asked.insert(chat.id.clone())));
    }
    seat.opened = false;
    seat.refresh = false;
    shown
}

/// Messages shown before one the user went to, so it does not open at the
/// very top of the chat.
const REACH_CONTEXT: usize = 20;

/// The messages the phone sends back at a time.
const PHONE_PAGE: u8 = 50;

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
            // Nothing shown yet: there is no oldest message to count
            // back from, so ask for the latest there are, counting
            // back from now. Without this a chat with no history on
            // this computer could never be filled from the phone.
            let (chat, before) = seat.oldest.clone().unwrap_or_else(|| {
                // Count back from just after the chat's latest known
                // message, never from the future: a future anchor
                // with an empty id is not a message the phone knows,
                // and it answered nothing.
                let now = Local::now().timestamp();
                (
                    seat.chat.id.clone(),
                    Anchor {
                        // The chat list's preview message: a real
                        // message the phone knows. An empty id was
                        // ignored, so empty chats asked forever.
                        id: seat.chat.last_id.clone().unwrap_or_default(),
                        from_me: seat.chat.last_from_me,
                        sent_at: seat.chat.last_at.map_or(now, |at| (at + 1).min(now)),
                    },
                )
            });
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
) -> (Output, Option<Output>, Option<(ChatId, Anchor)>) {
    let reached = reach
        .and_then(|sent_at| {
            store
                .count_since(&chat.addresses, sent_at)
                .inspect_err(|error| tracing::error!(%error, "could not count messages"))
                .ok()
        })
        .map_or(0, |count| count + REACH_CONTEXT);
    let limit = SHOWN_MESSAGES.max(reached) + extra;
    let messages = store
        .latest(&chat.addresses, limit)
        .unwrap_or_else(|error| {
            tracing::error!(%error, "could not read messages");
            Vec::new()
        });
    let reactions = store.reactions(&messages).unwrap_or_else(|error| {
        tracing::error!(%error, "could not read reactions");
        HashMap::new()
    });
    let votes = store.votes(&messages).unwrap_or_else(|error| {
        tracing::error!(%error, "could not read votes");
        HashMap::new()
    });
    let addons = Addons {
        reactions: &reactions,
        votes: &votes,
    };
    let rows = items(&messages, &addons, &chat.title, members).into();
    let resend = resend(&messages);
    // What the user deleted on the storage page stays deleted: it
    // is not fetched (nor its still downloaded) on sight again,
    // however the automatic-download rules stand. A press in the
    // chat still fetches it.
    let forgotten = store.forgotten_ids(&messages).unwrap_or_else(|error| {
        tracing::error!(%error, "could not read the forgotten attachments");
        HashSet::new()
    });
    let fetch: Vec<_> = fetch_on_sight(&messages)
        .into_iter()
        .filter(|fetch| !forgotten.contains(&fetch.message_id))
        .collect();
    let posters: Vec<_> = posters_on_sight(&messages)
        .into_iter()
        .filter(|job| !forgotten.contains(&job.fetch.message_id))
        .collect();
    let pinned = store
        .pinned(&chat.addresses, Local::now().timestamp())
        .unwrap_or_else(|error| {
            tracing::error!(%error, "could not read the pinned message");
            None
        })
        .map(|message| Pinned {
            id: message.id.clone().into(),
            text: Summary::of(&message),
        });
    // Fewer than asked for: the store holds no more of the chat.
    let older = if messages.len() < limit {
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
            .is_none_or(|chat| open.addresses.contains(chat))
    })
}

fn open_store(path: &Path) -> Option<MessageStore> {
    crate::health::set_log_beside(path);
    // Another copy still closing (the old tray app, say) can hold the
    // store locked for a while, so a busy/locked store is retried
    // before falling back: the in-memory store makes every chat look
    // empty, as if the history were gone, when it is only locked.
    // Any other error — a failed migration, a corrupt file, another
    // build's schema — will not heal by waiting, so it is not
    // retried, and the file is never moved aside or replaced: it
    // holds history WhatsApp will not send again, and a fresh store
    // in its place would bury it. The banner says the file is
    // untouched, and it is.
    let mut attempt = 0;
    let error = loop {
        attempt += 1;
        match MessageStore::open(path) {
            Ok(store) => {
                crate::health::clear_fallback();
                crate::health::note(format!(
                    "opened the message store {} (attempt {attempt})",
                    path.display()
                ));
                tracing::info!(path = %path.display(), attempt, "opened the message store");
                return Some(store);
            }
            Err(error) => {
                let busy = matches!(
                    error.sqlite_error_code(),
                    Some(
                        rusqlite::ErrorCode::DatabaseBusy
                            | rusqlite::ErrorCode::DatabaseLocked
                    )
                );
                tracing::warn!(
                    %error,
                    path = %path.display(),
                    attempt,
                    busy,
                    "could not open the message store"
                );
                if !busy || attempt >= 6 {
                    break error;
                }
                std::thread::sleep(std::time::Duration::from_secs(2));
            }
        }
    };
    crate::health::set_fallback(format!(
        "The message store {} could not be opened ({error}), so this run keeps messages in memory only and chats look empty. The file itself is untouched; quit any other copy of the app and restart. Copy diagnostics and send the report.",
        path.display()
    ));
    tracing::error!(
        path = %path.display(),
        "could not open the message store; chats will look empty this run, the file itself is untouched"
    );
    MessageStore::in_memory()
        .inspect_err(|error| tracing::error!(%error, "could not create an in-memory store"))
        .ok()
}

fn log_error(result: rusqlite::Result<()>, context: &str) {
    if let Err(error) = result {
        tracing::error!(%error, "{context}");
    }
}

/// Keeps what waits beside the messages: drafts, messages to send later,
/// quick replies, transcripts and reminders.
fn keep_aside(store: &MessageStore, aside: &Aside) {
    let kept = match aside {
        Aside::Draft(chat, text) => store.keep_draft(chat, text.as_deref()),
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
