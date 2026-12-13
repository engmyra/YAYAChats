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
    /// The phone was asked on its own for this chat's newest messages,
    /// the chat having nothing kept here: asked once, not on every
    /// refresh.
    asked_recent: bool,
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
            asked_recent: false,
        }
    }
}

/// Stores incoming changes and rebuilds the rows of the chats on screen,
/// one per pane, when they are affected, off the UI thread.
pub(super) async fn sync(
    store_path: PathBuf,
    inputs: async_channel::Receiver<Input>,
    outputs: async_channel::Sender<Output>,
    account: Account,
    ringing: Ringing,
) {
    let Some(mut store) = open_store(&store_path) else {
        return;
    };
    let mut seats: HashMap<Pane, Seat> = HashMap::new();
    let mut names = Arc::default();
    // Chats whose missing media was asked for, once per launch.
    let mut asked: HashSet<ChatId> = HashSet::new();
    let mut translating = Sync::new(ringing);

    while let Ok(input) = inputs.recv().await {
        let mut arrived: Vec<(ChatId, Unread)> = Vec::new();
        let mut shown = Vec::new();
        let mut next = Some(input);
        let mut drained = 0usize;
        while let Some(input) = next.take() {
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
                    seats.insert(pane, Seat::new(chat, &names));
                }
                Input::Members(chat, known) => {
                    for seat in seats.values_mut().filter(|seat| seat.chat.id == chat) {
                        seat.members = Members {
                            names: Arc::clone(&names),
                            ..known.clone()
                        };
                        seat.refresh = true;
                    }
                }
                Input::Names(known) => {
                    names = known;
                    for seat in seats.values_mut() {
                        seat.members.names = Arc::clone(&names);
                        seat.refresh = true;
                    }
                }
                Input::Event(event) if matches!(*event, Event::LoggedOut(_)) => {
                    // Whoever links next may be a different account.
                    log_error(store.clear(), "could not clear the message store");
                    // The photo drafts' files go with their index.
                    let drafts = crate::photo_drafts::drafts_dir(&store_path);
                    if let Err(error) = std::fs::remove_dir_all(&drafts)
                        && error.kind() != std::io::ErrorKind::NotFound
                    {
                        tracing::warn!(%error, "could not delete the photo drafts");
                    }
                    for seat in seats.values_mut() {
                        seat.refresh = true;
                    }
                }
                Input::Event(event) => {
                    let changes = translating.changes(&event);
                    let changes = store.open_votes(changes, || account.addresses());
                    for seat in seats.values_mut() {
                        seat.refresh |= touches(&seat.chat, &changes);
                        let chat = seat.chat.id.clone();
                        arrived.extend(
                            arrivals(&seat.chat, &changes).map(|unread| (chat.clone(), unread)),
                        );
                    }
                    log_error(store.apply(&changes), "could not store messages");
                }
                Input::Aside(aside) => keep_aside(&store, &aside),
                Input::Apply(change) => {
                    for seat in seats.values_mut() {
                        seat.refresh |= touches(&seat.chat, std::slice::from_ref(&change));
                    }
                    log_error(store.apply(&[*change]), "could not store a message");
                }
            }
            drained += 1;
            // Bounded: a link's first sync arrives as thousands of
            // changes at once, and filed in one unbounded pass they
            // would keep the rows on screen from being read and drawn
            // until the last of them was written.
            next = if drained < DRAIN_MAX {
                inputs.try_recv().ok()
            } else {
                None
            };
        }

        for seat in seats.values_mut() {
            shown.extend(show(&store, seat, &mut arrived, &mut asked));
        }
        for output in shown {
            if outputs.send(output).await.is_err() {
                return;
            }
        }
    }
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
        let blank = matches!(&rows, Output::Thread { items, .. } if items.is_empty());
        if let Output::Thread { older, .. } = &rows {
            seat.older = *older;
        }
        seat.oldest = oldest;
        shown.push(rows);
        shown.extend(resend.filter(|_| asked.insert(chat.id.clone())));
        // Nothing kept here and the phone has more: ask it for the
        // newest messages once, rather than leave the chat blank until
        // someone presses for older ones. `go_back` counts back from now
        // when there is no oldest message to count from.
        if blank && seat.older == Older::OnPhone && !seat.asked_recent {
            seat.asked_recent = true;
            shown.extend(go_back(seat));
        }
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

/// How many queued changes one pass files before the rows on screen are
/// read again and sent out. A link's first sync arrives as thousands of
/// changes at once: unbounded, the window would not draw until the last
/// of them was written, and a live message would wait behind all of it.
const DRAIN_MAX: usize = 64;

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
            // Nothing shown yet: there is no oldest message to count back
            // from, so ask for the newest ones there are, counting back
            // from now. Without this a chat with nothing kept on this
            // computer could never be filled from the phone at all.
            let (chat, before) = seat.oldest.clone().unwrap_or_else(|| {
                let now = Local::now().timestamp();
                (
                    seat.chat.id.clone(),
                    Anchor {
                        id: String::new(),
                        from_me: false,
                        sent_at: now,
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
    MessageStore::open(path)
        .or_else(|error| {
            // Conversations still work for this session without the file.
            tracing::error!(%error, path = %path.display(), "could not open the message store");
            MessageStore::in_memory()
        })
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
        Aside::Remind(reminder) => store.remind(reminder),
        Aside::Unremind(id) => store.forget_reminder(id),
    };
    log_error(kept, "could not keep what waits beside the messages");
}

#[cfg(test)]
mod tests;
