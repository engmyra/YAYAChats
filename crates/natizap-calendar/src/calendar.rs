//! The calendar, kept in step with the chats in the background: every
//! message heard goes through the [`Detector`], plans agreed become
//! suggestions, and the events the user keeps are stored.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use chrono::{Local, NaiveDateTime, TimeZone as _};
use gpui::{AppContext as _, Context, Entity, EventEmitter, SharedString, Task};
use natizap_protocol::whatsapp_rust::prelude::{Event, EventKind};
use natizap_protocol::whatsapp_rust::types::events::InboundMessage;
use natizap_protocol::{ChatId, Content, Marked, Protocol};

use crate::detect::{Author, Detector, Said, Suggestion};
use crate::store::{Event as Planned, NewEvent, Store};

/// What the calendar's worker hears.
enum Input {
    Event(Arc<Event>),
    /// A message sent from this computer, which WhatsApp does not echo.
    Sent {
        chat: ChatId,
        text: String,
        sent_at: i64,
    },
    Add(NewEvent),
    Remove(i64),
    Dismiss(String),
    /// Chats the startup repair moved off a LID address: the events
    /// that name one name its phone number from now on.
    Moved(Vec<(ChatId, ChatId)>),
    /// Its Join prompt was answered (fix403).
    PromptDone(i64),
    /// Its Join prompt waits until this Unix time (fix403).
    SnoozePrompt(i64, i64),
}

/// A scheduled call on the calendar reached its start (fix403):
/// the binary rings the reminder and shows the Join prompt,
/// window or tray. Emitted once per run per event, only while
/// the call window still runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledCallDue {
    pub event_id: i64,
    pub title: String,
    pub chat: Option<ChatId>,
    pub start: i64,
    pub end: Option<i64>,
    pub link: String,
    pub video: bool,
    pub approval_required: bool,
}

/// What the calendar shows: its events and the plans waiting for an
/// answer.
struct Snapshot {
    events: Vec<Planned>,
    suggestions: Vec<Suggestion>,
    /// Set when the store fell back to memory: shown in the shell.
    notice: Option<SharedString>,
}

/// The user's calendar: events from today on, and plans agreed in chats
/// offered for it.
pub struct Calendar {
    events: Vec<Planned>,
    suggestions: Vec<Suggestion>,
    /// What people and chats are called, by every address they go by.
    names: HashMap<ChatId, SharedString>,
    notice: Option<SharedString>,
    inputs: async_channel::Sender<Input>,
    /// Events whose Join prompt already rang this run.
    prompted: HashSet<i64>,
    _tasks: [Task<()>; 4],
}

impl std::fmt::Debug for Calendar {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Calendar")
            .field("events", &self.events.len())
            .field("suggestions", &self.suggestions.len())
            .finish_non_exhaustive()
    }
}

impl EventEmitter<ScheduledCallDue> for Calendar {}

impl Calendar {
    /// Keeps the calendar in the store at `path`, reading plans in the
    /// messages heard through `protocol`.
    pub fn new(protocol: &Entity<Protocol>, path: PathBuf, cx: &mut Context<Self>) -> Self {
        let events = protocol.read(cx).subscribe(&[EventKind::Messages]);
        let (inputs_tx, inputs) = async_channel::unbounded();
        let forward_tx = inputs_tx.clone();
        let forward = cx.background_spawn(async move {
            while let Ok(event) = events.recv().await {
                if forward_tx.send(Input::Event(event)).await.is_err() {
                    break;
                }
            }
        });
        let (snapshots_tx, snapshots) = async_channel::unbounded();
        let work = cx.background_spawn(async move {
            let mut notice = None;
            let opened = Store::open(&path).or_else(|error| {
                tracing::error!(%error, "could not open the calendar; keeping it in memory");
                notice = Some(SharedString::from(
                    "The calendar could not be opened, so it is kept in memory only and will be lost when the app closes.",
                ));
                Store::in_memory()
            });
            let mut store = match opened {
                Ok(store) => store,
                Err(error) => {
                    tracing::error!(%error, "no calendar at all");
                    return;
                }
            };
            let suggestions = store
                .waiting(Local::now().date_naive())
                .unwrap_or_else(|error| {
                    tracing::error!(%error, "could not read the plans waiting");
                    Vec::new()
                });
            let mut worker = Worker {
                detector: Detector::default(),
                suggestions,
            };
            loop {
                let snapshot = Snapshot {
                    events: store
                        .from(Local::now().date_naive())
                        .unwrap_or_else(|error| {
                            tracing::error!(%error, "could not read the calendar");
                            Vec::new()
                        }),
                    suggestions: worker.suggestions.clone(),
                    notice: notice.clone(),
                };
                if snapshots_tx.send(snapshot).await.is_err() {
                    return;
                }
                // Waits for something that changes what shows.
                loop {
                    let Ok(input) = inputs.recv().await else {
                        return;
                    };
                    if worker.take(input, &mut store) {
                        break;
                    }
                }
            }
        });
        let apply = cx.spawn(async move |this, cx| {
            while let Ok(snapshot) = snapshots.recv().await {
                let applied = this.update(cx, |calendar, cx| {
                    calendar.events = snapshot.events;
                    calendar.suggestions = snapshot.suggestions;
                    calendar.notice = snapshot.notice;
                    cx.notify();
                });
                if applied.is_err() {
                    break;
                }
            }
        });
        // The Join-prompt clock (fix403), the task clock's
        // shape: wakes at least every 30 seconds, first after
        // a beat so subscribers are in place, and rings a
        // scheduled call whose start was reached while its
        // window still runs -- missed while the app was closed
        // included, past its end never.
        let clock = cx.spawn(async move |this, cx| {
            let mut wait = std::time::Duration::from_secs(5);
            loop {
                cx.background_executor().timer(wait).await;
                let next = this.update(cx, |calendar, cx| {
                    let now = Local::now().timestamp();
                    let mut due = Vec::new();
                    for event in &calendar.events {
                        let Some(call) = &event.call else { continue };
                        if event.prompt_done || calendar.prompted.contains(&event.id) {
                            continue;
                        }
                        if event.snooze_until.is_some_and(|until| until > now) {
                            continue;
                        }
                        let Some(start) = event_start(event) else {
                            continue;
                        };
                        let end = call.end.filter(|end| *end > start).unwrap_or(start + 1800);
                        if start <= now && now < end {
                            calendar.prompted.insert(event.id);
                            due.push(ScheduledCallDue {
                                event_id: event.id,
                                title: event.title.clone(),
                                chat: event.chat.clone(),
                                start,
                                end: call.end,
                                link: call.link.clone(),
                                video: call.video,
                                approval_required: call.approval_required,
                            });
                        }
                    }
                    for due in due {
                        natizap_ui::log_note(&format!(
                            "scheduled call due: event={} start={}",
                            due.event_id, due.start
                        ));
                        cx.emit(due);
                    }
                    calendar
                        .events
                        .iter()
                        .filter(|event| event.call.is_some() && !event.prompt_done)
                        .filter_map(|event| {
                            let start = event_start(event)?;
                            let at = event.snooze_until.map_or(start, |until| until.max(start));
                            (at > now).then_some(at - now)
                        })
                        .min()
                });
                let Ok(next) = next else { break };
                wait = std::time::Duration::from_secs(
                    next.map_or(30, |secs| u64::try_from(secs).unwrap_or(30).clamp(1, 30)),
                );
            }
        });
        Self {
            events: Vec::new(),
            suggestions: Vec::new(),
            names: HashMap::new(),
            notice: None,
            inputs: inputs_tx,
            prompted: HashSet::new(),
            _tasks: [forward, work, apply, clock],
        }
    }

    /// Why the calendar is not on disk, when it is not: the shell
    /// shows it, so a broken store never fails silently.
    #[must_use]
    pub fn store_notice(&self) -> Option<SharedString> {
        self.notice.clone()
    }

    /// Learns what people and chats are called, to show them by name.
    pub fn set_names(&mut self, names: HashMap<ChatId, SharedString>, cx: &mut Context<Self>) {
        self.names = names;
        cx.notify();
    }

    /// What the person or chat at `address` is called: their name, or
    /// their number.
    #[must_use]
    pub fn name(&self, address: &ChatId) -> SharedString {
        self.names.get(address).cloned().unwrap_or_else(|| {
            // Only a phone-number address is a number: a LID or a
            // broadcast list's timestamp dressed as `+<digits>`
            // invented a person who does not exist (fix398).
            address
                .phone_number()
                .map_or_else(|| SharedString::from("Unknown contact"), SharedString::from)
        })
    }

    /// `title` with its mentions named (fix422): a plan's title is
    /// the proposal's own words, and WhatsApp writes a mention as
    /// `@` and the person's LID or number digits -- the calendar
    /// showed that raw code (`T3048 @7559585359...`) while the
    /// people line under it named everyone. A literal site code
    /// (`T3048`) is not a mention and stays. A title stored before
    /// this, cut at 60 chars through a mention, keeps only a
    /// prefix of the digits and an ellipsis: a unique known
    /// address starting with those digits heals it.
    #[must_use]
    pub fn named_title(&self, title: &str) -> String {
        if !title.contains('@') {
            return title.to_owned();
        }
        let lookup = |digits: &str| -> Option<String> {
            let exact = [
                ChatId::new(&format!("{digits}@lid")),
                ChatId::new(&format!("{digits}@s.whatsapp.net")),
            ]
            .into_iter()
            .find_map(|address| self.names.get(&address))
            .filter(|name| name.as_ref() != "Unknown contact");
            if let Some(name) = exact {
                return Some(name.trim_start_matches('@').to_owned());
            }
            if digits.len() < 7 {
                return None;
            }
            let mut found: Option<&SharedString> = None;
            for (address, name) in &self.names {
                let user = address.as_str().split('@').next().unwrap_or_default();
                if user.len() > digits.len()
                    && user.starts_with(digits)
                    && name.as_ref() != "Unknown contact"
                {
                    match found {
                        None => found = Some(name),
                        Some(kept) if kept != name => return None,
                        _ => {}
                    }
                }
            }
            found.map(|name| name.trim_start_matches('@').to_owned())
        };
        // A stored title cut through a mention ends in a prefix of
        // the digits and an ellipsis: name that prefix first, or
        // the mention parser reads the short digits as a whole
        // person.
        let healed = ["...", "\u{2026}"].into_iter().find_map(|tail| {
            let body = title.strip_suffix(tail)?;
            let at = body.rfind('@')?;
            let digits = &body[at + 1..];
            (digits.len() >= 7 && digits.bytes().all(|b| b.is_ascii_digit()))
                .then(|| lookup(digits).map(|name| format!("{}@{name}", &body[..at])))
                .flatten()
        });
        if let Some(healed) = healed {
            return healed;
        }
        let mut marked = Marked::parse(title);
        marked.name_mentions(lookup);
        marked.text
    }

    /// The events from today on, soonest first.
    #[must_use]
    pub fn events(&self) -> &[Planned] {
        &self.events
    }

    /// The plans agreed in chats, waiting for the user to keep or drop
    /// them, oldest first.
    #[must_use]
    pub fn suggestions(&self) -> &[Suggestion] {
        &self.suggestions
    }

    /// The plans waiting in the chat known by any of `addresses`.
    pub fn suggestions_in<'a>(
        &'a self,
        addresses: &'a [ChatId],
    ) -> impl Iterator<Item = &'a Suggestion> + 'a {
        self.suggestions
            .iter()
            .filter(move |suggestion| addresses.contains(&suggestion.chat))
    }

    /// The events with the person or in the chat known by any of
    /// `addresses`, soonest first.
    pub fn with<'a>(&'a self, addresses: &'a [ChatId]) -> impl Iterator<Item = &'a Planned> + 'a {
        self.events.iter().filter(move |event| {
            event.people.iter().any(|person| addresses.contains(person))
                || event
                    .chat
                    .as_ref()
                    .is_some_and(|chat| addresses.contains(chat))
        })
    }

    /// Hears a message sent from this computer: WhatsApp does not echo
    /// those back, and a plan the user proposes counts as well.
    pub fn heard_sent(&self, chat: ChatId, text: String, sent_at: i64) {
        self.send(Input::Sent {
            chat,
            text,
            sent_at,
        });
    }

    /// Puts `event` on the calendar.
    pub fn add(&self, event: NewEvent) {
        self.send(Input::Add(event));
    }

    /// Puts the plan `suggestion` offers on the calendar, as `title`.
    pub fn accept(&self, suggestion: &Suggestion, title: String) {
        self.add(NewEvent {
            title,
            when: suggestion.when,
            chat: Some(suggestion.chat.clone()),
            people: suggestion.people.clone(),
            proposal: Some(suggestion.proposal.clone()),
            call: None,
        });
    }

    /// Drops `suggestion` for good.
    pub fn dismiss(&self, suggestion: &Suggestion) {
        self.send(Input::Dismiss(suggestion.proposal.clone()));
    }

    /// Takes event `id` off the calendar.
    pub fn remove(&self, id: i64) {
        self.send(Input::Remove(id));
    }

    /// The Join prompt was answered: never ring it again (fix403).
    pub fn prompt_done(&self, event_id: i64) {
        self.send(Input::PromptDone(event_id));
    }

    /// Holds the Join prompt for five minutes (fix403); the
    /// clock may ring it again then, still inside the window.
    pub fn snooze_prompt(&mut self, event_id: i64) {
        self.prompted.remove(&event_id);
        self.send(Input::SnoozePrompt(
            event_id,
            Local::now().timestamp() + 300,
        ));
    }

    /// Points the events at the address each chat now lives at, after
    /// the startup repair moved it off a LID address. The store is the
    /// worker's, so the moves travel in as an input.
    pub fn move_chats(&self, moves: Vec<(ChatId, ChatId)>) {
        if moves.is_empty() {
            return;
        }
        self.send(Input::Moved(moves));
    }

    fn send(&self, input: Input) {
        if self.inputs.try_send(input).is_err() {
            tracing::error!("the calendar's worker stopped");
        }
    }
}

/// An event's start as Unix seconds, when it has a time.
fn event_start(event: &Planned) -> Option<i64> {
    let time = event.when.time?;
    Local
        .from_local_datetime(&event.when.date.and_time(time))
        .single()
        .map(|at| at.timestamp())
}

/// Where `address` leads after `moves`, when it moved.
fn moved_to(moves: &[(ChatId, ChatId)], address: &ChatId) -> Option<ChatId> {
    moves
        .iter()
        .find(|(from, _)| from == address)
        .map(|(_, to)| to.clone())
}

/// The worker's own state beside the store.
struct Worker {
    detector: Detector,
    suggestions: Vec<Suggestion>,
}

impl Worker {
    /// Takes `input`; whether what shows changed.
    fn take(&mut self, input: Input, store: &mut Store) -> bool {
        match input {
            Input::Event(event) => {
                let mut changed = false;
                for inbound in event.messages() {
                    if let Some(heard) = heard(inbound) {
                        changed |= self.hear(&heard, store);
                    }
                }
                changed
            }
            Input::Sent {
                chat,
                text,
                sent_at,
            } => {
                let Some(sent_at) = local(sent_at) else {
                    return false;
                };
                let heard = Heard {
                    chat,
                    id: format!("sent-{}", sent_at.and_utc().timestamp()),
                    author: Author::Me,
                    sent_at,
                    text,
                };
                self.hear(&heard, store)
            }
            Input::Add(event) => {
                if let Err(error) = store.add(&event) {
                    tracing::error!(%error, "could not keep an event");
                }
                if let Some(proposal) = &event.proposal {
                    self.suggestions
                        .retain(|suggestion| suggestion.proposal != *proposal);
                }
                true
            }
            Input::Moved(moves) => {
                if moves.is_empty() {
                    return false;
                }
                let events = match store.from(Local::now().date_naive()) {
                    Ok(events) => events,
                    Err(error) => {
                        tracing::error!(%error, "could not read the calendar to move its chats");
                        return false;
                    }
                };
                let mut changed = 0;
                for event in &events {
                    let mut chat = event.chat.clone();
                    // `moved_to` wants the address by reference, so the
                    // option is read with `as_ref` rather than `as_deref`:
                    // ChatId is not a pointer to dereference.
                    if let Some(at) = chat.as_ref().and_then(|chat| moved_to(&moves, chat)) {
                        chat = Some(at);
                    }
                    // A person can arrive twice after a move: the LID and
                    // the phone number both name them, and an event says
                    // each person once.
                    let mut people: Vec<ChatId> = Vec::with_capacity(event.people.len());
                    for person in &event.people {
                        let person = moved_to(&moves, person).unwrap_or_else(|| person.clone());
                        if !people.contains(&person) {
                            people.push(person);
                        }
                    }
                    if chat == event.chat && people == event.people {
                        continue;
                    }
                    match store.set_addresses(event.id, chat.as_ref(), &people) {
                        Ok(()) => changed += 1,
                        Err(error) => {
                            tracing::error!(
                                %error,
                                "could not point a calendar event at its chat's phone number"
                            );
                        }
                    }
                }
                if changed > 0 {
                    for (from, to) in &moves {
                        natizap_ui::log_note(&format!(
                            "calendar event moved: {} -> {}",
                            from.as_str(),
                            to.as_str()
                        ));
                    }
                    natizap_ui::log_note(&format!(
                        "calendar: {changed} events now name their chat's phone number"
                    ));
                }
                changed > 0
            }
            Input::Remove(id) => {
                if let Err(error) = store.remove(id) {
                    tracing::error!(%error, "could not remove an event");
                }
                true
            }
            Input::PromptDone(id) => {
                if let Err(error) = store.prompt_done(id) {
                    tracing::error!(%error, "could not keep a Join prompt answered");
                }
                true
            }
            Input::SnoozePrompt(id, until) => {
                if let Err(error) = store.snooze_prompt(id, until) {
                    tracing::error!(%error, "could not snooze a Join prompt");
                }
                true
            }
            Input::Dismiss(proposal) => {
                if let Err(error) = store.answer(&proposal) {
                    tracing::error!(%error, "could not keep a dismissed plan");
                }
                self.suggestions
                    .retain(|suggestion| suggestion.proposal != proposal);
                true
            }
        }
    }

    fn hear(&mut self, heard: &Heard, store: &Store) -> bool {
        let Some(suggestion) = self.detector.hear(Said {
            chat: &heard.chat,
            id: &heard.id,
            author: &heard.author,
            sent_at: heard.sent_at,
            text: &heard.text,
        }) else {
            return false;
        };
        let answered = store
            .answered(&suggestion.proposal)
            .unwrap_or_else(|error| {
                tracing::error!(%error, "could not read the plans answered");
                false
            });
        if answered
            || self
                .suggestions
                .iter()
                .any(|known| known.proposal == suggestion.proposal)
        {
            return false;
        }
        tracing::info!(title = %suggestion.title, "a plan was agreed in a chat");
        if let Err(error) = store.wait(&suggestion) {
            tracing::error!(%error, "could not keep a plan agreed");
        }
        self.suggestions.push(suggestion);
        true
    }
}

/// A message, owned, as the detector reads it.
struct Heard {
    chat: ChatId,
    id: String,
    author: Author,
    sent_at: NaiveDateTime,
    text: String,
}

/// `inbound` as the detector reads it: a message with text in a chat,
/// not a status update or a channel post.
fn heard(inbound: &InboundMessage) -> Option<Heard> {
    use natizap_protocol::whatsapp_rust::wacore_binary::JidExt as _;
    let source = &inbound.info.source;
    if source.chat.is_status_broadcast() || source.chat.is_newsletter() {
        return None;
    }
    let text = Content::of(&inbound.message)?.text?;
    let sent_at = local(inbound.info.timestamp.as_secs())?;
    Some(Heard {
        chat: ChatId::of_message(
            &ChatId::new(&source.chat.to_string()),
            &ChatId::new(&source.sender.to_string()),
            source.is_from_me,
        ),
        id: inbound.info.id.to_string(),
        author: if source.is_from_me {
            Author::Me
        } else {
            Author::Them(ChatId::new(&source.sender.to_string()))
        },
        sent_at,
        text,
    })
}

/// Unix `seconds` as a local date and time.
fn local(seconds: i64) -> Option<NaiveDateTime> {
    Local
        .timestamp_opt(seconds, 0)
        .single()
        .map(|moment| moment.naive_local())
}
