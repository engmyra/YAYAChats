//! The messages of every chat holding what is typed in the chat list's
//! search field, newest first, each a way to the message.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use chrono::{Local, TimeZone as _};
use gpui::prelude::*;
use gpui::{
    App, Context, Entity, EventEmitter, FontWeight, SharedString, Task, UniformListScrollHandle,
    Window, div, px, rgb, uniform_list,
};
use natizap_chats::{ChatHit, ChatList, HitChatsChanged};
use natizap_protocol::{ChatId, ContentKind, Marked, PersonName};
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{Button, ButtonVariant, Tr as _, fill, found_line, scrollbar};

use crate::log::MessageLog;
use crate::message::Message;
use crate::text_search::{Case, Kind, occurrences};

/// How long typing rests before every chat is searched.
const TYPING_REST: Duration = Duration::from_millis(250);
/// The most messages shown.
const MOST_HITS: usize = 100;
const ROW_HEIGHT: f32 = 64.0;
/// Characters kept before the match in a hit's line, so it shows.
const LEAD: usize = 24;

/// The user picked a message among the hits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHitOpened {
    /// The chat it is in.
    pub chat: ChatId,
    /// The message.
    pub id: SharedString,
    /// When it was sent, to show the chat back far enough.
    pub sent_at: i64,
}

/// The messages holding a query, in every chat.
pub struct MessageSearch {
    log: Entity<MessageLog>,
    /// The chats, for their notes and tags under the Notes
    /// filter (fix463).
    chats: Entity<ChatList>,
    titles: HashMap<ChatId, SharedString>,
    /// Everyone's names, for naming a group hit's writer as
    /// their bubble and the chat list's preview do (fix437).
    names: Arc<HashMap<ChatId, PersonName>>,
    /// Chats kept out of the hits, by every address they go by.
    hidden: HashSet<ChatId>,
    query: String,
    case: Case,
    /// The kind of message looked among.
    kind: Kind,
    hits: Vec<Message>,
    /// Hit rows built once per result/titles change (fix409):
    /// render must not re-parse snippets for every hit on every
    /// incoming message while search is open.
    rows: Vec<HitRow>,
    /// The chats holding a hit, in the order their first hit comes, for
    /// the chat list to merge into its Chats section.
    chat_hits: Vec<ChatHit>,
    searched: bool,
    searching: Task<()>,
    scroll: UniformListScrollHandle,
}

impl std::fmt::Debug for MessageSearch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MessageSearch")
            .field("query", &self.query)
            .field("hits", &self.hits.len())
            .finish_non_exhaustive()
    }
}

/// The user picked a chat/contact note or tag hit (fix463): it
/// has no message to go to, so its chat opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteChatOpened {
    /// The chat or contact the note is kept about.
    pub chat: ChatId,
    /// What it is called, for opening a chat with no row yet.
    pub title: SharedString,
}

impl EventEmitter<SearchHitOpened> for MessageSearch {}
impl EventEmitter<NoteChatOpened> for MessageSearch {}
impl EventEmitter<HitChatsChanged> for MessageSearch {}

impl MessageSearch {
    /// Searches the messages `log` keeps.
    #[must_use]
    pub fn new(log: Entity<MessageLog>, chats: Entity<ChatList>) -> Self {
        Self {
            log,
            chats,
            titles: HashMap::new(),
            names: Arc::default(),
            hidden: HashSet::new(),
            query: String::new(),
            case: Case::Insensitive,
            kind: Kind::Any,
            hits: Vec::new(),
            rows: Vec::new(),
            chat_hits: Vec::new(),
            searched: false,
            searching: Task::ready(()),
            scroll: UniformListScrollHandle::new(),
        }
    }

    /// Names the chats the hits are in, by every address they go by.
    pub fn set_titles(&mut self, titles: HashMap<ChatId, SharedString>, cx: &mut Context<Self>) {
        // Incoming messages notify the chat list constantly; titles
        // usually stand unchanged, and an unchanged map must not
        // re-render (and rebuild) the whole search (fix409).
        if titles == self.titles {
            return;
        }
        self.titles = titles;
        self.rebuild_rows(cx);
        cx.notify();
    }

    /// Names everyone, so a group hit's writer reads saved,
    /// username or number, not only the chosen name the
    /// message carried (fix437).
    pub fn set_names(&mut self, names: Arc<HashMap<ChatId, PersonName>>, cx: &mut Context<Self>) {
        if Arc::ptr_eq(&names, &self.names) {
            return;
        }
        self.names = names;
        self.refresh_chat_hits(cx);
        cx.notify();
    }

    /// Whether a search is typed, so callers skip title work
    /// while nobody is searching (fix409).
    #[must_use]
    pub fn has_query(&self) -> bool {
        !self.query.is_empty()
    }

    /// Builds the shown hit rows once, from the hits, titles and
    /// hidden set at hand.
    fn rebuild_rows(&mut self, cx: &App) {
        let mut rows: Vec<HitRow> = Vec::new();
        if self.kind == Kind::Notes && !self.query.is_empty() {
            // Chat/contact notes and tags first (fix463), by
            // name, labelled with the field that answered; a
            // locked chat's notes stay behind its password.
            let mut notes: Vec<(SharedString, ChatId, natizap_chats::CrmHit)> = self
                .chats
                .read(cx)
                .crm_hits(&self.query)
                .into_iter()
                .filter(|(chat, _)| !self.hidden.contains(chat))
                .map(|(chat, hit)| (self.title(&chat), chat, hit))
                .collect();
            notes.sort_by(|a, b| {
                a.0.to_lowercase()
                    .cmp(&b.0.to_lowercase())
                    .then_with(|| a.1.as_str().cmp(b.1.as_str()))
            });
            rows.extend(
                notes
                    .into_iter()
                    .map(|(title, chat, hit)| HitRow::note(title, chat, hit, &self.query, self.case, cx)),
            );
        }
        rows.extend(
            self.hits
                .iter()
                .filter(|message| !self.hidden.contains(&message.chat))
                .map(|message| {
                    HitRow::of(
                        message,
                        &self.title(&message.chat),
                        &self.names,
                        &self.query,
                        self.case,
                        self.kind,
                        cx,
                    )
                }),
        );
        self.rows = rows;
    }

    /// Keeps the chats going by `hidden` out of the hits: locked ones,
    /// whose messages show only behind the password.
    pub fn set_hidden(&mut self, hidden: HashSet<ChatId>, cx: &mut Context<Self>) {
        if hidden == self.hidden {
            return;
        }
        self.hidden = hidden;
        self.refresh_chat_hits(cx);
        cx.notify();
    }

    /// The chats holding what is typed, in the order their first hit
    /// comes, each with that hit's line: the chat list merges them into
    /// its Chats section, so it reads them here rather than the messages.
    #[must_use]
    pub fn chat_hits(&self) -> &[ChatHit] {
        &self.chat_hits
    }

    /// Rebuilds the chats holding a hit from the hits at hand, and tells
    /// the chat list they changed.
    fn refresh_chat_hits(&mut self, cx: &mut Context<Self>) {
        self.rebuild_rows(cx);
        self.chat_hits = chat_hits(
            &self.hits,
            &self.hidden,
            &self.names,
            &self.query,
            self.case,
            self.kind,
            cx,
        );
        cx.emit(HitChatsChanged {
            query: self.query.clone(),
            chats: self.chat_hits.clone(),
        });
    }

    /// Searches every chat for `query` once typing rests; nothing for an
    /// empty one.
    pub fn set_query(&mut self, query: &str, cx: &mut Context<Self>) {
        let query = query.trim();
        if query == self.query {
            return;
        }
        query.clone_into(&mut self.query);
        self.run(cx);
    }

    fn run(&mut self, cx: &mut Context<Self>) {
        self.searched = false;
        if self.query.is_empty() {
            self.hits.clear();
            self.rows.clear();
            self.chat_hits.clear();
            self.searching = Task::ready(());
            cx.emit(HitChatsChanged {
                query: String::new(),
                chats: Vec::new(),
            });
            cx.notify();
            return;
        }
        let (query, case, kind, log) = (self.query.clone(), self.case, self.kind, self.log.clone());
        self.searching = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TYPING_REST).await;
            let Ok(searching) = this.update(cx, |_, cx| {
                log.read(cx).search(None, query, case, kind, MOST_HITS, cx)
            }) else {
                return;
            };
            let started = std::time::Instant::now();
            let found = searching.await;
            natizap_ui::log_note(&format!(
                "search: hits={} ms={}",
                found.len(),
                started.elapsed().as_millis()
            ));
            let _ = this.update(cx, |this, cx| {
                this.hits = found;
                this.searched = true;
                this.refresh_chat_hits(cx);
                this.scroll.scroll_to_item(0, gpui::ScrollStrategy::Top);
                cx.notify();
            });
        });
        cx.notify();
    }

    fn toggle_case(&mut self, cx: &mut Context<Self>) {
        self.case = match self.case {
            Case::Insensitive => Case::Sensitive,
            Case::Sensitive => Case::Insensitive,
        };
        self.run(cx);
    }

    /// Chips choosing the kind of message looked among.
    fn kind_chips(&self, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .flex_none()
            .px_4()
            .pb_1()
            .flex()
            .gap_1()
            .children(Kind::ALL.into_iter().map(|kind| {
                Button::new(SharedString::from(format!("search-kind-{}", kind.label())))
                    .label(cx.tr(kind.label()))
                    .variant(ButtonVariant::Ghost)
                    .selected(self.kind == kind)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.kind = kind;
                        this.run(cx);
                    }))
            }))
    }

    fn title(&self, chat: &ChatId) -> SharedString {
        self.titles.get(chat).cloned().unwrap_or_else(|| {
            chat.phone_number()
                .unwrap_or_else(|| chat.as_str().to_owned())
                .into()
        })
    }
}

impl Render for MessageSearch {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let status = match (self.searched, self.rows.len()) {
            (false, _) => cx.tr("Searching…").to_owned(),
            (true, 0) => cx.tr("No messages").to_owned(),
            (true, count) if count >= MOST_HITS => {
                fill(cx.tr("Newest {count}"), &[("count", &count.to_string())])
            }
            (true, count) => format!("{count}"),
        };
        // Cached rows (fix409): cloning SharedStrings for the
        // uniform list, no snippet parsing per render.
        let rows: Vec<HitRow> = self.rows.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .px_5()
                    .pt_2()
                    .pb_1()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.accent))
                            .child(cx.tr("Messages")),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(theme.muted))
                            .child(status),
                    )
                    .child(
                        Button::new("search-case")
                            .label("Aa")
                            .variant(ButtonVariant::Ghost)
                            .selected(self.case == Case::Sensitive)
                            .tooltip(cx.tr("Match case"))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_case(cx))),
                    ),
            )
            .child(self.kind_chips(cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(
                        uniform_list(
                            "message-hits",
                            rows.len(),
                            cx.processor(move |_, range: Range<usize>, _, cx| {
                                rows[range]
                                    .iter()
                                    .map(|row| row.render(cx))
                                    .collect::<Vec<_>>()
                            }),
                        )
                        .track_scroll(&self.scroll)
                        .flex_1()
                        .pb_2(),
                    )
                    .child(scrollbar(
                        "message-hits-scrollbar",
                        &self.scroll,
                        window,
                        cx,
                    )),
            )
    }
}

/// One hit as its row shows it.
#[derive(Clone)]
struct HitRow {
    opened: SearchHitOpened,
    /// A chat/contact note hit (fix463): pressing it opens the
    /// chat, there being no message to go to.
    note_chat: Option<NoteChatOpened>,
    title: SharedString,
    when: SharedString,
    /// Who wrote it, in groups, or "You".
    by: Option<SharedString>,
    by_seed: Option<SharedString>,
    by_me: bool,
    /// The line around the match, and where the match is in it.
    line: SharedString,
    found: Vec<Range<usize>>,
}

impl HitRow {
    fn of(
        message: &Message,
        title: &SharedString,
        names: &HashMap<ChatId, PersonName>,
        query: &str,
        case: Case,
        kind: Kind,
        cx: &App,
    ) -> Self {
        let (line, found) = snippet(message, query, case, kind, cx);
        let (by, by_seed, by_me) = writer(message, names, cx);
        Self {
            opened: SearchHitOpened {
                chat: message.chat.clone(),
                id: message.id.clone().into(),
                sent_at: message.sent_at,
            },
            note_chat: None,
            title: title.clone(),
            when: when(message.sent_at).into(),
            by,
            by_seed,
            by_me,
            line,
            found,
        }
    }

    /// A chat/contact note or tag hit (fix463): its name, and
    /// the field that answered with its words, underlined.
    fn note(
        title: SharedString,
        chat: ChatId,
        hit: natizap_chats::CrmHit,
        query: &str,
        case: Case,
        cx: &App,
    ) -> Self {
        let line = format!("{}: {}", cx.tr(hit.label), hit.line);
        let found = word_occurrences(&line, query, case);
        Self {
            opened: SearchHitOpened {
                chat: chat.clone(),
                id: SharedString::default(),
                sent_at: 0,
            },
            note_chat: Some(NoteChatOpened {
                chat,
                title: title.clone(),
            }),
            title,
            when: SharedString::default(),
            by: None,
            by_seed: None,
            by_me: false,
            line: line.into(),
            found,
        }
    }

    fn render(&self, cx: &mut Context<MessageSearch>) -> impl IntoElement + use<> {
        let theme = *cx.theme();
        let opened = self.opened.clone();
        let note_chat = self.note_chat.clone();
        let line = found_line(self.line.clone(), &self.found, theme);
        div().w_full().px_2().child(
            div()
                .id(SharedString::from(match &self.note_chat {
                    Some(note) => format!("note-hit-{}", note.chat.as_str()),
                    None => format!("hit-{}", self.opened.id),
                }))
                .h(px(ROW_HEIGHT))
                .px_3()
                .flex()
                .flex_col()
                .justify_center()
                .gap_0p5()
                .rounded_lg()
                .cursor_pointer()
                .hover(|row| row.bg(theme.hover))
                .on_click(cx.listener(move |_, _, _, cx| match &note_chat {
                    Some(note) => cx.emit(note.clone()),
                    None => cx.emit(opened.clone()),
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::MEDIUM)
                                .child(self.title.clone()),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(12.0))
                                .text_color(rgb(theme.muted))
                                .child(self.when.clone()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .min_w_0()
                        .text_size(px(13.5))
                        .text_color(rgb(theme.muted))
                        .children(self.by.clone().map(|by| {
                            let name = div()
                                .flex_none()
                                .max_w(px(140.0))
                                .truncate()
                                .child(format!("{by}: "));
                            // One blue for every sender name, the
                            // same accent "You:" wears (fix459).
                            match &self.by_seed {
                                Some(_) => name.text_color(rgb(theme.accent)),
                                None if self.by_me => name.text_color(rgb(theme.accent)),
                                None => name,
                            }
                        }))
                        .child(div().min_w_0().truncate().child(line)),
                ),
        )
    }
}

/// The chats `hits` are in, in the order their first hit comes, each with
/// that hit's line; the chats hidden from the hits are left out.
fn chat_hits(
    hits: &[Message],
    hidden: &HashSet<ChatId>,
    names: &HashMap<ChatId, PersonName>,
    query: &str,
    case: Case,
    kind: Kind,
    cx: &App,
) -> Vec<ChatHit> {
    let mut seen: HashSet<&ChatId> = HashSet::new();
    hits.iter()
        .filter(|message| !hidden.contains(&message.chat))
        .filter(|message| seen.insert(&message.chat))
        .map(|message| {
            let (line, found) = snippet(message, query, case, kind, cx);
            let (by, by_seed, by_me) = writer(message, names, cx);
            ChatHit {
                chat: message.chat.clone(),
                id: (!message.id.is_empty()).then(|| SharedString::from(message.id.clone())),
                sent_at: message.sent_at,
                line,
                found,
                by,
                by_seed,
                by_me,
            }
        })
        .collect()
}

/// The line around the match in `message`, and where the match is in it:
/// a little of the text before the match, so the match shows.
fn snippet(
    message: &Message,
    query: &str,
    case: Case,
    kind: Kind,
    cx: &App,
) -> (SharedString, Vec<Range<usize>>) {
    let text = Marked::parse(message.text.as_deref().unwrap_or_default()).text;
    // A file found by its name shows the name, its text not holding
    // what was looked for.
    let name = message
        .media
        .as_ref()
        .and_then(|media| media.file_name.as_deref());
    // A message found only by the local note beside it shows
    // the note, labelled, not its own text (fix458).
    let note = message.local_note.as_deref().filter(|note| {
        // Under Notes the note is why the row is here, even
        // when the message's own words also match (fix463).
        (kind == Kind::Notes
            || (!case.finds_words(&text, query)
                && !name.is_some_and(|name| case.finds_words(name, query))))
            && case.finds_words(note, query)
    });
    if let Some(note) = note {
        let flat = format!("{}: {}", cx.tr("Note"), note.replace('\n', " "));
        let found = word_occurrences(&flat, query, case);
        return (flat.into(), found);
    }
    let shown = match name {
        Some(name) if !case.finds_words(&text, query) => name,
        _ => text.as_str(),
    };
    // A photo found by the words read in it, its caption not holding
    // them, says so.
    let flat = if message.kind == ContentKind::Photo && !case.finds_words(shown, query) {
        cx.tr("Found in the photo's text").to_owned()
    } else {
        shown.replace('\n', " ")
    };
    // Starts a little before the first match, so the match shows.
    let first = word_occurrences(&flat, query, case)
        .first()
        .map_or(0, |range| range.start);
    let start = flat[..first]
        .char_indices()
        .rev()
        .nth(LEAD)
        .map_or(0, |(index, _)| index);
    let line = if start > 0 {
        format!("…{}", &flat[start..])
    } else {
        flat
    };
    let found = word_occurrences(&line, query, case);
    (line.into(), found)
}

/// Every word of `query` in `text`, left to right and not overlapping:
/// what the search underlines, since the words need not stand together
/// (fix353d).
fn word_occurrences(text: &str, query: &str, case: Case) -> Vec<Range<usize>> {
    let mut found: Vec<Range<usize>> = query
        .split_whitespace()
        .flat_map(|word| occurrences(text, word, case))
        .collect();
    found.sort_by_key(|range| range.start);
    let mut kept: Vec<Range<usize>> = Vec::with_capacity(found.len());
    for range in found {
        if kept.last().is_none_or(|last| range.start >= last.end) {
            kept.push(range);
        }
    }
    kept
}

/// Who wrote a hit, in groups, or "You", with the seed their
/// colour is picked by: saved, business, `~ chosen`,
/// `@username`, number, as the bubble and the chat list's
/// preview name them (fix437) — an unsaved sender with no
/// chosen name showed nothing here either.
fn writer(
    message: &Message,
    names: &HashMap<ChatId, PersonName>,
    cx: &App,
) -> (Option<SharedString>, Option<SharedString>, bool) {
    if message.from_me {
        return (Some(cx.tr("You").into()), None, true);
    }
    let Some(sender) = &message.sender else {
        return (message.author.clone().map(Into::into), None, false);
    };
    if !message.chat.is_group() {
        return (None, None, false);
    }
    let phone_address = message.sender_phone.as_ref().unwrap_or(sender);
    let known = PersonName::among(names, [sender, phone_address]);
    let name = known
        .saved
        .or(known.business)
        .or_else(|| {
            message
                .author
                .clone()
                .filter(|name| !name.trim().is_empty())
                .or(known.chosen)
                .map(|chosen| format!("~ {chosen}"))
        })
        .or_else(|| known.username.map(|username| format!("@{username}")))
        .or_else(|| phone_address.phone_number())
        .unwrap_or_else(|| sender.as_str().to_owned());
    (
        Some(name.into()),
        Some(sender.as_str().to_owned().into()),
        false,
    )
}

/// When a hit was sent: the time today, else the date.
fn when(sent_at: i64) -> String {
    let Some(sent) = Local.timestamp_opt(sent_at, 0).single() else {
        return String::new();
    };
    if sent.date_naive() == Local::now().date_naive() {
        sent.format("%H:%M").to_string()
    } else {
        sent.format("%d/%m/%Y").to_string()
    }
}
