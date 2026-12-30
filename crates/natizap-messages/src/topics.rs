//! Topics (fix466): named, colored collections of saved messages,
//! kept per account in `messages.db` beside the messages they name,
//! so a full backup carries them and log out clears them with the
//! account. A topic holds messages from any chat; saving one never
//! sends or changes anything on WhatsApp.

use std::path::{Path, PathBuf};

use chrono::{Local, TimeZone as _};
use gpui::prelude::*;
use gpui::{Context, Entity, EventEmitter, SharedString, Window, div, px, rgb, svg};
use natizap_protocol::ChatId;
use natizap_ui::theme::{ActiveTheme as _, LABEL_COLORS, Theme};
use natizap_ui::{Button, ButtonSize, ButtonVariant, Icon, Submitted, TextInput, Tr as _};
use rusqlite::{Connection, params};

/// One topic: its name and color, how many messages it holds, and
/// when the newest message saved in it was received (the message's
/// own time, not when it was saved) -- topics stand by that, newest
/// first, as chats stand by their last message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Topic {
    pub id: i64,
    pub name: String,
    /// A key of `natizap_ui::theme::LABEL_COLORS`.
    pub color: String,
    pub count: usize,
    pub last_received: Option<i64>,
    pub created_at: i64,
}

impl Topic {
    /// Its dot's color value.
    #[must_use]
    pub fn color_value(&self) -> u32 {
        LABEL_COLORS
            .iter()
            .find(|(key, _)| *key == self.color)
            .map_or(LABEL_COLORS[0].1, |(_, value)| *value)
    }
}

/// One message saved in a topic, with what its card shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopicEntry {
    pub topic_id: i64,
    pub chat: ChatId,
    pub message_id: String,
    pub sent_at: i64,
    pub from_me: bool,
    pub sender: Option<String>,
    pub author: Option<String>,
    pub kind: String,
    pub text: Option<String>,
    pub local_note: Option<String>,
    /// The note written on this saved item in this topic (fix482):
    /// the same message in another topic carries its own.
    pub topic_note: Option<String>,
    pub deleted: bool,
    /// A file post's name and its copy on disk, when downloaded
    /// (fix475): the card opens it direct, no trip to the post.
    pub file_name: Option<String>,
    pub file_path: Option<String>,
}

/// The topics of one account, in `messages.db`.
pub struct TopicBook {
    path: PathBuf,
    topics: Vec<Topic>,
    /// The topic open in the right pane, shared by the list pane
    /// and the detail pane (fix474).
    open_topic: Option<i64>,
}

impl std::fmt::Debug for TopicBook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TopicBook")
            .field("topics", &self.topics.len())
            .finish_non_exhaustive()
    }
}

fn open(path: &Path) -> Option<Connection> {
    let db = Connection::open(path).ok()?;
    db.busy_timeout(std::time::Duration::from_millis(500))
        .ok()?;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS topics (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL,
            color TEXT NOT NULL,
            created_at INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS topic_messages (
            topic_id INTEGER NOT NULL,
            chat TEXT NOT NULL,
            message_id TEXT NOT NULL,
            saved_at INTEGER NOT NULL,
            note TEXT,
            PRIMARY KEY (topic_id, chat, message_id)
         );
         CREATE INDEX IF NOT EXISTS topic_messages_by_message
            ON topic_messages (chat, message_id);",
    )
    .ok()?;
    // fix482: topic items gained their own note; older stores
    // add the column once, keeping every saved item.
    let has_note = db
        .prepare("PRAGMA table_info(topic_messages)")
        .and_then(|mut statement| {
            statement
                .query_map([], |row| row.get::<_, String>(1))?
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .is_ok_and(|columns| columns.iter().any(|column| column == "note"));
    if !has_note {
        let _ = db.execute("ALTER TABLE topic_messages ADD COLUMN note TEXT", []);
    }
    Some(db)
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

impl TopicBook {
    /// Opens the topics kept in the message store at `path`.
    #[must_use]
    pub fn new(path: PathBuf) -> Self {
        let mut book = Self {
            path,
            topics: Vec::new(),
            open_topic: None,
        };
        book.reload();
        book
    }

    /// Every topic, by last saved message received, newest first;
    /// a topic holding nothing yet stands after, newest made first.
    #[must_use]
    pub fn topics(&self) -> &[Topic] {
        &self.topics
    }

    /// The topic open in the right pane, if one is.
    #[must_use]
    pub fn open_topic(&self) -> Option<i64> {
        self.open_topic
    }

    /// Opens a topic in the right pane, or closes it with `None`.
    pub fn set_open_topic(&mut self, id: Option<i64>, cx: &mut Context<Self>) {
        self.open_topic = id;
        cx.notify();
    }

    fn reload(&mut self) {
        let Some(db) = open(&self.path) else {
            return;
        };
        let Ok(mut statement) = db.prepare(
            "SELECT t.id, t.name, t.color, t.created_at,
                    COUNT(tm.message_id), MAX(m.sent_at)
             FROM topics t
             LEFT JOIN topic_messages tm ON tm.topic_id = t.id
             LEFT JOIN messages m ON m.chat = tm.chat AND m.id = tm.message_id
             GROUP BY t.id
             ORDER BY MAX(m.sent_at) IS NULL, MAX(m.sent_at) DESC,
                      t.created_at DESC, t.id DESC",
        ) else {
            return;
        };
        if let Ok(rows) = statement.query_map([], |row| {
            Ok(Topic {
                id: row.get(0)?,
                name: row.get(1)?,
                color: row.get(2)?,
                created_at: row.get(3)?,
                count: usize::try_from(row.get::<_, i64>(4)?).unwrap_or(0),
                last_received: row.get(5)?,
            })
        }) {
            self.topics = rows.filter_map(Result::ok).collect();
        }
    }

    /// Makes a topic; `None` when the name is empty or already used.
    pub fn create(&mut self, name: &str, color: &str, cx: &mut Context<Self>) -> Option<i64> {
        let name = name.trim();
        if name.is_empty()
            || self
                .topics
                .iter()
                .any(|topic| topic.name.eq_ignore_ascii_case(name))
        {
            return None;
        }
        let db = open(&self.path)?;
        db.execute(
            "INSERT INTO topics (name, color, created_at) VALUES (?1, ?2, ?3)",
            params![name, color, now()],
        )
        .ok()?;
        let id = db.last_insert_rowid();
        self.reload();
        cx.notify();
        Some(id)
    }

    /// Renames a topic; refused when the name is empty or taken.
    pub fn rename(&mut self, id: i64, name: &str, cx: &mut Context<Self>) -> bool {
        let name = name.trim();
        if name.is_empty()
            || self
                .topics
                .iter()
                .any(|topic| topic.id != id && topic.name.eq_ignore_ascii_case(name))
        {
            return false;
        }
        let Some(db) = open(&self.path) else {
            return false;
        };
        if db
            .execute(
                "UPDATE topics SET name = ?2 WHERE id = ?1",
                params![id, name],
            )
            .is_err()
        {
            return false;
        }
        self.reload();
        cx.notify();
        true
    }

    /// Gives a topic another color.
    pub fn set_color(&mut self, id: i64, color: &str, cx: &mut Context<Self>) {
        if let Some(db) = open(&self.path) {
            let _ = db.execute(
                "UPDATE topics SET color = ?2 WHERE id = ?1",
                params![id, color],
            );
        }
        self.reload();
        cx.notify();
    }

    /// Deletes a topic and its saved list; the messages themselves
    /// stay in their chats, untouched.
    pub fn delete(&mut self, id: i64, cx: &mut Context<Self>) {
        if let Some(mut db) = open(&self.path)
            && let Ok(tx) = db.transaction()
        {
            let _ = tx.execute("DELETE FROM topic_messages WHERE topic_id = ?1", [id]);
            let _ = tx.execute("DELETE FROM topics WHERE id = ?1", [id]);
            let _ = tx.commit();
        }
        self.reload();
        cx.notify();
    }

    /// Saves messages into a topic (already-saved ones stay once).
    pub fn save(
        &mut self,
        topic_id: i64,
        chat: &ChatId,
        message_ids: &[String],
        cx: &mut Context<Self>,
    ) {
        if let Some(mut db) = open(&self.path)
            && let Ok(tx) = db.transaction()
        {
            for id in message_ids {
                let _ = tx.execute(
                    "INSERT OR IGNORE INTO topic_messages
                        (topic_id, chat, message_id, saved_at)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![topic_id, chat.as_str(), id, now()],
                );
            }
            let _ = tx.commit();
        }
        self.reload();
        cx.notify();
    }

    /// Takes messages out of a topic.
    pub fn remove(
        &mut self,
        topic_id: i64,
        chat: &ChatId,
        message_ids: &[String],
        cx: &mut Context<Self>,
    ) {
        if let Some(mut db) = open(&self.path)
            && let Ok(tx) = db.transaction()
        {
            for id in message_ids {
                let _ = tx.execute(
                    "DELETE FROM topic_messages
                     WHERE topic_id = ?1 AND chat = ?2 AND message_id = ?3",
                    params![topic_id, chat.as_str(), id],
                );
            }
            let _ = tx.commit();
        }
        self.reload();
        cx.notify();
    }

    /// Writes, changes or clears (empty/`None`) the note on one
    /// saved item in one topic (fix482).
    pub fn set_entry_note(
        &mut self,
        topic_id: i64,
        chat: &ChatId,
        message_id: &str,
        note: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let note = note.map(str::trim).filter(|note| !note.is_empty());
        if let Some(db) = open(&self.path) {
            let _ = db.execute(
                "UPDATE topic_messages SET note = ?4
                 WHERE topic_id = ?1 AND chat = ?2 AND message_id = ?3",
                params![topic_id, chat.as_str(), message_id, note],
            );
        }
        self.reload();
        cx.notify();
    }

    /// Which topics hold every one of `message_ids` in `chat`.
    #[must_use]
    pub fn holding(&self, chat: &ChatId, message_ids: &[String]) -> Vec<i64> {
        if message_ids.is_empty() {
            return Vec::new();
        }
        let Some(db) = open(&self.path) else {
            return Vec::new();
        };
        self.topics
            .iter()
            .filter(|topic| {
                message_ids.iter().all(|id| {
                    db.query_row(
                        "SELECT 1 FROM topic_messages
                         WHERE topic_id = ?1 AND chat = ?2 AND message_id = ?3",
                        params![topic.id, chat.as_str(), id],
                        |_| Ok(()),
                    )
                    .is_ok()
                })
            })
            .map(|topic| topic.id)
            .collect()
    }

    /// A topic's saved messages, newest received first, with the
    /// bubble's own data read from the message store.
    #[must_use]
    pub fn entries(&self, topic_id: i64) -> Vec<TopicEntry> {
        let Some(db) = open(&self.path) else {
            return Vec::new();
        };
        let Ok(mut statement) = db.prepare(
            "SELECT tm.chat, tm.message_id, m.sent_at, m.from_me, m.sender,
                    m.author, m.kind, m.text, m.local_note, m.deleted, m.media_name, m.media_file,
                    tm.note
             FROM topic_messages tm
             JOIN messages m ON m.chat = tm.chat AND m.id = tm.message_id
             WHERE tm.topic_id = ?1
             ORDER BY m.sent_at DESC, m.id DESC",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = statement.query_map([topic_id], |row| {
            Ok(TopicEntry {
                topic_id,
                chat: ChatId::new(&row.get::<_, String>(0)?),
                message_id: row.get(1)?,
                sent_at: row.get(2)?,
                from_me: row.get(3)?,
                sender: row.get(4)?,
                author: row.get(5)?,
                kind: row.get(6)?,
                text: row.get(7)?,
                local_note: row.get(8)?,
                deleted: row.get(9)?,
                file_name: row.get(10)?,
                file_path: row.get(11)?,
                topic_note: row.get(12)?,
            })
        }) else {
            return Vec::new();
        };
        rows.filter_map(Result::ok).collect()
    }
}

/// A saved message's arrow was pressed: open its chat at that bubble.
#[derive(Debug, Clone)]
pub struct TopicMessageOpened {
    pub chat: ChatId,
    pub message_id: String,
    pub sent_at: i64,
}

/// The Topics place: search at the top, topics by last saved
/// message received, and one topic's saved messages.
pub struct TopicsPane {
    book: Entity<TopicBook>,
    search: Entity<TextInput>,
    adding: Entity<TextInput>,
    renaming: Entity<TextInput>,
    /// The topic item note being written (fix482), and which
    /// saved item it belongs to: chat and message id.
    note_input: Entity<TextInput>,
    note_for: Option<(ChatId, String)>,
    /// True for the right pane: it shows the open topic's saved
    /// messages; the left pane always shows the topic list.
    detail_only: bool,
    /// The topic being renamed, its name in `renaming`.
    rename_for: Option<i64>,
    /// The topic asking to be deleted.
    delete_for: Option<i64>,
    /// The topic whose colors show.
    colors_for: Option<i64>,
    /// The saved post asking to be removed: chat and message id.
    /// Removing asks first (fix476); the post stays in its chat.
    remove_for: Option<(ChatId, String)>,
    /// Multi-select in the open topic (fix477): marked posts,
    /// and whether removing them all is being confirmed.
    selecting: bool,
    selected: std::collections::HashSet<(ChatId, String)>,
    remove_selected: bool,
    /// Chat titles, for a saved message's card.
    titles: std::collections::HashMap<ChatId, SharedString>,
}

impl std::fmt::Debug for TopicsPane {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TopicsPane")
            .field("detail_only", &self.detail_only)
            .finish_non_exhaustive()
    }
}

impl EventEmitter<TopicMessageOpened> for TopicsPane {}

impl TopicsPane {
    /// Shows `book`'s topics.
    pub fn new(book: Entity<TopicBook>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::with_role(book, false, window, cx)
    }

    /// The right pane: the open topic's saved messages.
    pub fn detail(
        book: Entity<TopicBook>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::with_role(book, true, window, cx)
    }

    fn with_role(
        book: Entity<TopicBook>,
        detail_only: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&book, |_, _, cx| cx.notify()).detach();
        let search = cx.new(|cx| TextInput::new("Search topics and saved messages", cx));
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        let adding = cx.new(|cx| TextInput::new("New topic name", cx));
        cx.subscribe_in(&adding, window, |pane, _, Submitted(text), window, cx| {
            pane.add_topic(text.clone(), window, cx);
        })
        .detach();
        let renaming = cx.new(|cx| TextInput::new("Topic name", cx));
        cx.subscribe_in(&renaming, window, |pane, _, Submitted(text), window, cx| {
            pane.submit_rename(text.clone(), window, cx);
        })
        .detach();
        let note_input = cx.new(|cx| TextInput::new("Note on this item", cx));
        cx.subscribe_in(&note_input, window, |pane, _, Submitted(text), window, cx| {
            pane.submit_note(text.clone(), window, cx);
        })
        .detach();
        Self {
            book,
            search,
            adding,
            renaming,
            note_input,
            note_for: None,
            detail_only,
            rename_for: None,
            delete_for: None,
            colors_for: None,
            remove_for: None,
            selecting: false,
            selected: std::collections::HashSet::new(),
            remove_selected: false,
            titles: std::collections::HashMap::new(),
        }
    }

    /// What chats are called, for the saved cards.
    pub fn set_titles(
        &mut self,
        titles: std::collections::HashMap<ChatId, SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.titles = titles;
        cx.notify();
    }

    fn add_topic(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let color = LABEL_COLORS[self.book.read(cx).topics().len() % LABEL_COLORS.len()].0;
        if self
            .book
            .update(cx, |book, cx| book.create(&name, color, cx))
            .is_some()
        {
            self.adding.update(cx, |input, cx| input.clear(window, cx));
        }
        cx.notify();
    }

    fn submit_rename(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.rename_for
            && self.book.update(cx, |book, cx| book.rename(id, &name, cx))
        {
            self.rename_for = None;
            self.renaming
                .update(cx, |input, cx| input.clear(window, cx));
        }
        cx.notify();
    }

    fn submit_note(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        if let (Some(topic_id), Some((chat, message_id))) =
            (self.book.read(cx).open_topic(), self.note_for.clone())
        {
            self.book.update(cx, |book, cx| {
                book.set_entry_note(topic_id, &chat, &message_id, Some(&text), cx)
            });
        }
        self.note_for = None;
        self.note_input
            .update(cx, |input, cx| input.clear(window, cx));
        cx.notify();
    }

    fn query(&self, cx: &Context<Self>) -> String {
        self.search.read(cx).text().trim().to_lowercase()
    }

    fn topic_row(
        &self,
        topic: &Topic,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let id = topic.id;
        let renaming = self.rename_for == Some(id);
        let mut row = div()
            .id(SharedString::from(format!("topic-{id}")))
            .mx_2()
            .px_3()
            .py_2()
            .flex()
            .flex_col()
            .gap_1()
            .rounded(px(14.0))
            .cursor_pointer()
            .hover(|row| row.bg(theme.hover))
            .when(self.book.read(cx).open_topic() == Some(id), |row| {
                row.bg(rgb(theme.raised))
            })
            .on_click(cx.listener(move |pane, _, _, cx| {
                pane.book
                    .update(cx, |book, cx| book.set_open_topic(Some(id), cx));
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .size(px(12.0))
                            .flex_none()
                            .rounded_full()
                            .bg(rgb(topic.color_value())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(15.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.text))
                            .child(topic.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(theme.muted))
                            .child(topic.count.to_string()),
                    ),
            )
            .when(topic.last_received.is_some(), |row| {
                row.child(
                    div()
                        .pl(px(20.0))
                        .text_size(px(12.0))
                        .text_color(rgb(theme.muted))
                        .child(format!(
                            "{} {}",
                            cx.tr("Last saved message"),
                            stamp(topic.last_received.unwrap_or_default())
                        )),
                )
            });
        if renaming {
            row = row.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(self.renaming.clone()))
                    .child(
                        Button::new(SharedString::from(format!("topic-rename-save-{id}")))
                            .label(cx.tr("Save"))
                            .size(ButtonSize::Small)
                            .variant(ButtonVariant::Primary)
                            .on_click(cx.listener(move |pane, _, window, cx| {
                                cx.stop_propagation();
                                let name = pane.renaming.read(cx).text().to_owned();
                                pane.submit_rename(name, window, cx);
                            })),
                    )
                    .child(
                        Button::new(SharedString::from(format!("topic-rename-cancel-{id}")))
                            .label(cx.tr("Cancel"))
                            .size(ButtonSize::Small)
                            .variant(ButtonVariant::Ghost)
                            .on_click(cx.listener(|pane, _, _, cx| {
                                cx.stop_propagation();
                                pane.rename_for = None;
                                cx.notify();
                            })),
                    ),
            );
        }
        // Rename, color and delete stand under the name, always
        // reachable without a right click.
        row = row.child(
            div()
                .pl(px(20.0))
                .flex()
                .items_center()
                .gap_1()
                .child(
                    Button::new(SharedString::from(format!("topic-rename-{id}")))
                        .icon(Icon::Edit)
                        .label(cx.tr("Rename"))
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Ghost)
                        .on_click(cx.listener(move |pane, _, window, cx| {
                            cx.stop_propagation();
                            pane.rename_for = Some(id);
                            let name = pane
                                .book
                                .read(cx)
                                .topics()
                                .iter()
                                .find(|topic| topic.id == id)
                                .map_or_else(String::new, |topic| topic.name.clone());
                            pane.renaming
                                .update(cx, |input, cx| input.set_text(&name, window, cx));
                            cx.notify();
                        })),
                )
                .child(
                    Button::new(SharedString::from(format!("topic-color-{id}")))
                        .icon(Icon::Palette)
                        .label(cx.tr("Color"))
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Ghost)
                        .selected(self.colors_for == Some(id))
                        .on_click(cx.listener(move |pane, _, _, cx| {
                            cx.stop_propagation();
                            pane.colors_for = (pane.colors_for != Some(id)).then_some(id);
                            cx.notify();
                        })),
                )
                .child(
                    Button::new(SharedString::from(format!("topic-delete-{id}")))
                        .icon(Icon::Trash)
                        .label(cx.tr("Delete"))
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Ghost)
                        .on_click(cx.listener(move |pane, _, _, cx| {
                            cx.stop_propagation();
                            pane.delete_for = Some(id);
                            cx.notify();
                        })),
                ),
        );
        if self.colors_for == Some(id) {
            let mut colors = div().pl(px(20.0)).flex().items_center().gap_2().py_1();
            for (key, value) in LABEL_COLORS {
                let key = *key;
                colors = colors.child(
                    div()
                        .id(SharedString::from(format!("topic-{id}-color-{key}")))
                        .size(px(22.0))
                        .rounded_full()
                        .cursor_pointer()
                        .bg(rgb(*value))
                        .when(topic.color == key, |dot| {
                            dot.border_2().border_color(rgb(theme.text))
                        })
                        .on_click(cx.listener(move |pane, _, _, cx| {
                            cx.stop_propagation();
                            pane.book.update(cx, |book, cx| book.set_color(id, key, cx));
                            pane.colors_for = None;
                            cx.notify();
                        })),
                );
            }
            row = row.child(colors);
        }
        if self.delete_for == Some(id) {
            row = row.child(
                div()
                    .pl(px(20.0))
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(12.5))
                            .text_color(rgb(theme.alert))
                            .child(cx.tr("Delete this topic? Its messages stay in their chats.")),
                    )
                    .child(
                        Button::new(SharedString::from(format!("topic-delete-yes-{id}")))
                            .label(cx.tr("Delete"))
                            .size(ButtonSize::Small)
                            .variant(ButtonVariant::Danger)
                            .on_click(cx.listener(move |pane, _, _, cx| {
                                cx.stop_propagation();
                                pane.book.update(cx, |book, cx| book.delete(id, cx));
                                pane.delete_for = None;
                                if pane.book.read(cx).open_topic() == Some(id) {
                                    pane.book
                                        .update(cx, |book, cx| book.set_open_topic(None, cx));
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(SharedString::from(format!("topic-delete-no-{id}")))
                            .label(cx.tr("Cancel"))
                            .size(ButtonSize::Small)
                            .variant(ButtonVariant::Ghost)
                            .on_click(cx.listener(|pane, _, _, cx| {
                                cx.stop_propagation();
                                pane.delete_for = None;
                                cx.notify();
                            })),
                    ),
            );
        }
        row
    }
}

impl TopicsPane {
    fn entry_card(
        &self,
        topic: &Topic,
        entry: &TopicEntry,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let chat_title = self
            .titles
            .get(&entry.chat)
            .map_or_else(|| entry.chat.as_str().to_owned(), |t| t.to_string());
        let sender = if entry.from_me {
            cx.tr("You").to_owned()
        } else if let Some(author) = &entry.author {
            author.clone()
        } else if let Some(sender) = &entry.sender {
            sender.split('@').next().unwrap_or(sender).to_owned()
        } else {
            chat_title.clone()
        };
        let body = if entry.deleted {
            cx.tr("This message was deleted").to_owned()
        } else if let Some(text) = entry.text.as_deref().filter(|t| !t.trim().is_empty()) {
            text.to_owned()
        } else {
            entry.kind.clone()
        };
        let opened = TopicMessageOpened {
            chat: entry.chat.clone(),
            message_id: entry.message_id.clone(),
            sent_at: entry.sent_at,
        };
        let (topic_id, chat, message_id) = (topic.id, entry.chat.clone(), entry.message_id.clone());
        div()
            .mx_2()
            .px_3()
            .py_2()
            .flex()
            .flex_col()
            .gap_1()
            .rounded(px(14.0))
            .bg(rgb(theme.raised))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .size(px(10.0))
                            .flex_none()
                            .rounded_full()
                            .bg(rgb(topic.color_value())),
                    )
                    .when(self.selecting, |head| {
                        let key = (entry.chat.clone(), entry.message_id.clone());
                        let marked = self.selected.contains(&key);
                        head.child(
                            Button::new(SharedString::from(format!(
                                "topic-entry-mark-{}",
                                entry.message_id
                            )))
                            .icon(if marked { Icon::Check } else { Icon::Plus })
                            .variant(if marked {
                                ButtonVariant::Primary
                            } else {
                                ButtonVariant::Ghost
                            })
                            .round()
                            .tooltip(cx.tr("Select"))
                            .on_click(cx.listener(move |pane, _, _, cx| {
                                if !pane.selected.remove(&key) {
                                    pane.selected.insert(key.clone());
                                }
                                cx.notify();
                            })),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.5))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.accent))
                            .child(sender),
                    )
                    .child(
                        Button::new(SharedString::from(format!(
                            "topic-entry-remove-{message_id}"
                        )))
                        .icon(Icon::Close)
                        .variant(ButtonVariant::Ghost)
                        .round()
                        .tooltip(cx.tr("Remove from topic"))
                        .on_click(cx.listener(move |pane, _, _, cx| {
                            pane.remove_for = Some((chat.clone(), message_id.clone()));
                            cx.notify();
                        })),
                    )
                    .child(
                        Button::new(SharedString::from(format!(
                            "topic-entry-go-{}",
                            opened.message_id
                        )))
                        .icon(Icon::ChevronRight)
                        .variant(ButtonVariant::Secondary)
                        .round()
                        .tooltip(cx.tr("Go to message"))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(opened.clone());
                        })),
                    ),
            )
            .when(
                self.remove_for
                    .as_ref()
                    .is_some_and(|(chat, id)| *chat == entry.chat && *id == entry.message_id),
                |card| {
                    let (chat, message_id) = (entry.chat.clone(), entry.message_id.clone());
                    card.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(12.5))
                                    .text_color(rgb(theme.alert))
                                    .child(cx.tr(
                                        "Remove from this topic? The message stays in its chat.",
                                    )),
                            )
                            .child(
                                Button::new(SharedString::from(format!(
                                    "topic-entry-remove-yes-{message_id}"
                                )))
                                .label(cx.tr("Remove"))
                                .size(ButtonSize::Small)
                                .variant(ButtonVariant::Danger)
                                .on_click(cx.listener(move |pane, _, _, cx| {
                                    pane.book.update(cx, |book, cx| {
                                        book.remove(
                                            topic_id,
                                            &chat,
                                            &[message_id.clone()],
                                            cx,
                                        )
                                    });
                                    pane.remove_for = None;
                                    cx.notify();
                                })),
                            )
                            .child(
                                Button::new("topic-entry-remove-no")
                                    .label(cx.tr("Cancel"))
                                    .size(ButtonSize::Small)
                                    .variant(ButtonVariant::Ghost)
                                    .on_click(cx.listener(|pane, _, _, cx| {
                                        pane.remove_for = None;
                                        cx.notify();
                                    })),
                            ),
                    )
                },
            )
            .child(
                div()
                    .text_size(px(14.5))
                    .line_height(px(20.0))
                    .text_color(rgb(theme.text))
                    .child(body),
            )
            .when_some(entry.file_name.clone(), |card, name| {
                let path = entry
                    .file_path
                    .clone()
                    .map(PathBuf::from)
                    .filter(|path| path.exists());
                card.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            svg()
                                .path(Icon::File.path())
                                .size(px(16.0))
                                .flex_none()
                                .text_color(rgb(theme.accent)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(13.5))
                                .text_color(rgb(theme.text))
                                .child(name),
                        )
                        .when_some(path, |row, path| {
                            row.child(
                                Button::new(SharedString::from(format!(
                                    "topic-entry-open-file-{}",
                                    entry.message_id
                                )))
                                .icon(Icon::PopOut)
                                .label(cx.tr("Open file"))
                                .size(ButtonSize::Small)
                                .variant(ButtonVariant::Secondary)
                                .on_click(move |_, _, cx| {
                                    cx.open_with_system(&path);
                                }),
                            )
                        })
                        .when(entry.file_path.is_none(), |row| {
                            row.child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(rgb(theme.muted))
                                    .child(cx.tr("Not downloaded yet")),
                            )
                        }),
                )
            })
            .when_some(entry.local_note.clone(), |card, note| {
                card.child(
                    div()
                        .text_size(px(12.5))
                        .text_color(rgb(theme.muted))
                        .child(format!("{}: {note}", cx.tr("Note"))),
                )
            })
            // The note on this item in this topic (fix482):
            // shown with Edit/Remove, or Add note when none.
            .child(self.entry_note_row(topic, entry, theme, cx))
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(rgb(theme.muted))
                    .child(format!("{chat_title} · {}", stamp(entry.sent_at))),
            )
    }

    fn entry_note_row(
        &self,
        topic: &Topic,
        entry: &TopicEntry,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let editing = self
            .note_for
            .as_ref()
            .is_some_and(|(chat, id)| *chat == entry.chat && *id == entry.message_id);
        if editing {
            return div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().flex_1().min_w_0().child(self.note_input.clone()))
                .child(
                    Button::new(SharedString::from(format!(
                        "topic-note-save-{}",
                        entry.message_id
                    )))
                    .label(cx.tr("Save"))
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Primary)
                    .on_click(cx.listener(|pane, _, window, cx| {
                        let text = pane.note_input.read(cx).text().to_owned();
                        pane.submit_note(text, window, cx);
                    })),
                )
                .child(
                    Button::new(SharedString::from(format!(
                        "topic-note-cancel-{}",
                        entry.message_id
                    )))
                    .label(cx.tr("Cancel"))
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Ghost)
                    .on_click(cx.listener(|pane, _, _, cx| {
                        pane.note_for = None;
                        cx.notify();
                    })),
                );
        }
        let (topic_id, chat, message_id) = (topic.id, entry.chat.clone(), entry.message_id.clone());
        let existing = entry.topic_note.clone();
        let mut row = div().flex().items_center().gap_2();
        if let Some(note) = &existing {
            row = row.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(13.0))
                    .text_color(rgb(theme.text))
                    .child(format!("{}: {note}", cx.tr("Topic note"))),
            );
        } else {
            row = row.child(div().flex_1());
        }
        let edit_chat = chat.clone();
        let edit_id = message_id.clone();
        let edit_note = existing.clone().unwrap_or_default();
        row = row.child(
            Button::new(SharedString::from(format!(
                "topic-note-edit-{message_id}"
            )))
            .icon(Icon::Edit)
            .label(if existing.is_some() {
                cx.tr("Edit note")
            } else {
                cx.tr("Add note")
            })
            .size(ButtonSize::Small)
            .variant(ButtonVariant::Ghost)
            .on_click(cx.listener(move |pane, _, window, cx| {
                pane.note_for = Some((edit_chat.clone(), edit_id.clone()));
                pane.note_input
                    .update(cx, |input, cx| input.set_text(&edit_note, window, cx));
                cx.notify();
            })),
        );
        if existing.is_some() {
            row = row.child(
                Button::new(SharedString::from(format!(
                    "topic-note-remove-{message_id}"
                )))
                .icon(Icon::Trash)
                .label(cx.tr("Remove note"))
                .size(ButtonSize::Small)
                .variant(ButtonVariant::Ghost)
                .on_click(cx.listener(move |pane, _, _, cx| {
                    pane.book.update(cx, |book, cx| {
                        book.set_entry_note(topic_id, &chat, &message_id, None, cx)
                    });
                    cx.notify();
                })),
            );
        }
        row
    }

    fn detail_panel(&self, topic: &Topic, theme: Theme, cx: &mut Context<Self>) -> gpui::Div {
        let query = self.query(cx);
        let entries: Vec<TopicEntry> = self
            .book
            .read(cx)
            .entries(topic.id)
            .into_iter()
            .filter(|entry| {
                query.is_empty()
                    || entry
                        .text
                        .as_deref()
                        .unwrap_or_default()
                        .to_lowercase()
                        .contains(&query)
                    || entry
                        .author
                        .as_deref()
                        .unwrap_or_default()
                        .to_lowercase()
                        .contains(&query)
                    || entry
                        .topic_note
                        .as_deref()
                        .unwrap_or_default()
                        .to_lowercase()
                        .contains(&query)
                    || entry
                        .local_note
                        .as_deref()
                        .unwrap_or_default()
                        .to_lowercase()
                        .contains(&query)
                    || self
                        .titles
                        .get(&entry.chat)
                        .is_some_and(|title| title.to_lowercase().contains(&query))
            })
            .collect();
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(theme.panel))
            .child(
                div()
                    .px_3()
                    .pt_3()
                    .pb_2()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Button::new("topic-back")
                                    .icon(Icon::ChevronLeft)
                                    .variant(ButtonVariant::Ghost)
                                    .round()
                                    .tooltip(cx.tr("Topics"))
                                    .on_click(cx.listener(|pane, _, _, cx| {
                                        pane.book
                                            .update(cx, |book, cx| book.set_open_topic(None, cx));
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .size(px(14.0))
                                    .flex_none()
                                    .rounded_full()
                                    .bg(rgb(topic.color_value())),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(20.0))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(theme.text))
                                    .child(topic.name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(rgb(theme.muted))
                                    .child(topic.count.to_string()),
                            )
                            .child(
                                Button::new("topic-select-toggle")
                                    .label(if self.selecting {
                                        cx.tr("Done")
                                    } else {
                                        cx.tr("Select")
                                    })
                                    .size(ButtonSize::Small)
                                    .variant(ButtonVariant::Secondary)
                                    .on_click(cx.listener(|pane, _, _, cx| {
                                        pane.selecting = !pane.selecting;
                                        if !pane.selecting {
                                            pane.selected.clear();
                                            pane.remove_selected = false;
                                        }
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .px_3()
                            .h(px(36.0))
                            .flex()
                            .items_center()
                            .gap_2()
                            .rounded_full()
                            .bg(rgb(theme.raised))
                            .child(
                                svg()
                                    .path(Icon::Search.path())
                                    .size(px(16.0))
                                    .flex_none()
                                    .text_color(rgb(theme.muted)),
                            )
                            .child(div().flex_1().min_w_0().child(self.search.clone())),
                    ),
            )
            .when(self.selecting, |pane| {
                let count = self.selected.len();
                let others: Vec<Topic> = self
                    .book
                    .read(cx)
                    .topics()
                    .iter()
                    .filter(|other| other.id != topic.id)
                    .cloned()
                    .collect();
                pane.child(
                    div()
                        .px_3()
                        .pb_2()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .text_size(px(13.0))
                                        .text_color(rgb(theme.text))
                                        .child(format!("{count} {}", cx.tr("selected"))),
                                )
                                .child(
                                    Button::new("topic-selected-remove")
                                        .label(cx.tr("Remove selected"))
                                        .size(ButtonSize::Small)
                                        .variant(ButtonVariant::Danger)
                                        .on_click(cx.listener(|pane, _, _, cx| {
                                            if !pane.selected.is_empty() {
                                                pane.remove_selected = true;
                                            }
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("topic-selected-clear")
                                        .label(cx.tr("Clear"))
                                        .size(ButtonSize::Small)
                                        .variant(ButtonVariant::Ghost)
                                        .on_click(cx.listener(|pane, _, _, cx| {
                                            pane.selected.clear();
                                            pane.remove_selected = false;
                                            cx.notify();
                                        })),
                                ),
                        )
                        .when(!others.is_empty() && count > 0, |bar| {
                            bar.child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .text_color(rgb(theme.muted))
                                            .child(cx.tr("Copy selected to:")),
                                    )
                                    .children(others.iter().map(|other| {
                                        let other_id = other.id;
                                        Button::new(SharedString::from(format!(
                                            "topic-copy-selected-{other_id}"
                                        )))
                                        .label(other.name.clone())
                                        .size(ButtonSize::Small)
                                        .variant(ButtonVariant::Secondary)
                                        .on_click(cx.listener(move |pane, _, _, cx| {
                                            let marked: Vec<(ChatId, String)> =
                                                pane.selected.iter().cloned().collect();
                                            pane.book.update(cx, |book, cx| {
                                                for (chat, id) in &marked {
                                                    book.save(
                                                        other_id,
                                                        chat,
                                                        std::slice::from_ref(id),
                                                        cx,
                                                    );
                                                }
                                            });
                                            pane.selected.clear();
                                            cx.notify();
                                        }))
                                    })),
                            )
                        })
                        .when(self.remove_selected, |bar| {
                            let topic_id = topic.id;
                            bar.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .text_size(px(12.5))
                                            .text_color(rgb(theme.alert))
                                            .child(cx.tr(
                                                "Remove the selected posts from this topic? They stay in their chats.",
                                            )),
                                    )
                                    .child(
                                        Button::new("topic-selected-remove-yes")
                                            .label(cx.tr("Remove"))
                                            .size(ButtonSize::Small)
                                            .variant(ButtonVariant::Danger)
                                            .on_click(cx.listener(move |pane, _, _, cx| {
                                                let marked: Vec<(ChatId, String)> =
                                                    pane.selected.iter().cloned().collect();
                                                pane.book.update(cx, |book, cx| {
                                                    for (chat, id) in &marked {
                                                        book.remove(
                                                            topic_id,
                                                            chat,
                                                            std::slice::from_ref(id),
                                                            cx,
                                                        );
                                                    }
                                                });
                                                pane.selected.clear();
                                                pane.remove_selected = false;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("topic-selected-remove-no")
                                            .label(cx.tr("Cancel"))
                                            .size(ButtonSize::Small)
                                            .variant(ButtonVariant::Ghost)
                                            .on_click(cx.listener(|pane, _, _, cx| {
                                                pane.remove_selected = false;
                                                cx.notify();
                                            })),
                                    ),
                            )
                        }),
                )
            })
            .child(
                div()
                    .id("topic-entries")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .pb_3()
                    .when(entries.is_empty(), |list| {
                        list.child(
                            div()
                                .px_4()
                                .py_3()
                                .text_size(px(13.5))
                                .text_color(rgb(theme.muted))
                                .child(cx.tr(
                                    "Nothing saved here yet. Right-click a bubble and choose Save to topic.",
                                )),
                        )
                    })
                    .children(
                        entries
                            .iter()
                            .map(|entry| self.entry_card(topic, entry, theme, cx)),
                    ),
            )
    }
}

fn stamp(at: i64) -> String {
    Local
        .timestamp_opt(at, 0)
        .single()
        .map_or_else(String::new, |moment| {
            moment.format("%d %b %Y %H:%M").to_string()
        })
}

impl Render for TopicsPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        if self.detail_only {
            if let Some(topic) = self.book.read(cx).open_topic().and_then(|id| {
                self.book
                    .read(cx)
                    .topics()
                    .iter()
                    .find(|topic| topic.id == id)
                    .cloned()
            }) {
                return self.detail_panel(&topic, theme, cx).into_any_element();
            }
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb(theme.panel))
                .child(
                    div()
                        .px_4()
                        .text_size(px(14.0))
                        .text_color(rgb(theme.muted))
                        .child(cx.tr("Pick a topic on the left to see its saved messages.")),
                )
                .into_any_element();
        }
        let query = self.query(cx);
        let topics: Vec<Topic> = self
            .book
            .read(cx)
            .topics()
            .iter()
            .filter(|topic| {
                query.is_empty()
                    || topic.name.to_lowercase().contains(&query)
                    || self.book.read(cx).entries(topic.id).iter().any(|entry| {
                        entry
                            .text
                            .as_deref()
                            .unwrap_or_default()
                            .to_lowercase()
                            .contains(&query)
                            || entry
                                .author
                                .as_deref()
                                .unwrap_or_default()
                                .to_lowercase()
                                .contains(&query)
                            || entry
                                .topic_note
                                .as_deref()
                                .unwrap_or_default()
                                .to_lowercase()
                                .contains(&query)
                            || entry
                                .local_note
                                .as_deref()
                                .unwrap_or_default()
                                .to_lowercase()
                                .contains(&query)
                            || self
                                .titles
                                .get(&entry.chat)
                                .is_some_and(|title| title.to_lowercase().contains(&query))
                    })
            })
            .cloned()
            .collect();
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(theme.panel))
            .child(
                div()
                    .px_3()
                    .pt_3()
                    .pb_2()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(20.0))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(theme.text))
                            .child(cx.tr("Topics")),
                    )
                    // Search stands at the top, over the topics.
                    .child(
                        div()
                            .px_3()
                            .h(px(36.0))
                            .flex()
                            .items_center()
                            .gap_2()
                            .rounded_full()
                            .bg(rgb(theme.raised))
                            .child(
                                svg()
                                    .path(Icon::Search.path())
                                    .size(px(16.0))
                                    .flex_none()
                                    .text_color(rgb(theme.muted)),
                            )
                            .child(div().flex_1().min_w_0().child(self.search.clone())),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().flex_1().min_w_0().child(self.adding.clone()))
                            .child(
                                Button::new("topic-add")
                                    .icon(Icon::Plus)
                                    .label(cx.tr("Add topic"))
                                    .variant(ButtonVariant::Primary)
                                    .on_click(cx.listener(|pane, _, window, cx| {
                                        let name = pane.adding.read(cx).text().to_owned();
                                        pane.add_topic(name, window, cx);
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .id("topics-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .pb_3()
                    .when(topics.is_empty(), |list| {
                        list.child(
                            div()
                                .px_4()
                                .py_3()
                                .text_size(px(13.5))
                                .text_color(rgb(theme.muted))
                                .child(cx.tr(
                                    "No topics yet. Add one, then save messages to it from a bubble's right-click menu.",
                                )),
                        )
                    })
                    .children(
                        topics
                            .iter()
                            .map(|topic| self.topic_row(topic, theme, cx)),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topics_stand_by_last_saved_message_received() {
        let dir = std::env::temp_dir().join(format!("yaya-topics-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("messages.db");
        let _ = std::fs::remove_file(&path);
        let db = Connection::open(&path).unwrap();
        db.execute_batch(
            "CREATE TABLE messages (chat TEXT, id TEXT, from_me INTEGER,
                sender TEXT, author TEXT, sent_at INTEGER, kind TEXT,
                text TEXT, local_note TEXT, deleted INTEGER, media_name TEXT, media_file TEXT);
             INSERT INTO messages VALUES
                ('1@s.whatsapp.net','A',0,NULL,'Ann',100,'text','old',NULL,0,NULL,NULL),
                ('1@s.whatsapp.net','B',0,NULL,'Ann',300,'text','new',NULL,0,NULL,NULL);",
        )
        .unwrap();
        drop(db);
        // Book logic without a gpui context: the same SQL the
        // entity methods run, through a fresh book each time.
        let mut book = TopicBook::new(path.clone());
        let db = open(&path).unwrap();
        db.execute(
            "INSERT INTO topics (name, color, created_at) VALUES ('Old','blue',1),('New','red',2)",
            [],
        )
        .unwrap();
        db.execute(
            "INSERT INTO topic_messages (topic_id, chat, message_id, saved_at, note)
             VALUES (1,'1@s.whatsapp.net','A',999,'check the pole'),
             (2,'1@s.whatsapp.net','B',1,NULL)",
            [],
        )
        .unwrap();
        drop(db);
        book.reload();
        let names: Vec<&str> = book.topics().iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["New", "Old"], "received time, not saved time");
        assert_eq!(book.entries(2)[0].text.as_deref(), Some("new"));
        assert_eq!(
            book.entries(1)[0].topic_note.as_deref(),
            Some("check the pole"),
            "the item note rides on its saved item (fix482)"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
