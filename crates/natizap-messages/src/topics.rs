//! Topics (fix466): named, colored collections of saved messages,
//! kept per account in `messages.db` beside the messages they name,
//! so a full backup carries them and log out clears them with the
//! account. A topic holds messages from any chat; saving one never
//! sends or changes anything on WhatsApp.

use std::path::{Path, PathBuf};

use chrono::{Local, TimeZone as _};
use gpui::prelude::*;
use gpui::{
    App, ClipboardItem, Context, Entity, EventEmitter, ObjectFit, PathPromptOptions, Pixels, Point,
    SharedString,
    Window, div, img, px, rgb, rgba, svg,
};
use natizap_protocol::ChatId;
use natizap_ui::theme::{ActiveTheme as _, LABEL_COLORS, Theme};
use natizap_ui::{
    Button, ButtonSize, ButtonVariant, DateTimePicker, DragChip, Icon, Submitted, TextInput,
    Tooltip, Tr as _,
};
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
    /// Archived topics hide from the list (fix490) until shown.
    pub archived: bool,
    /// Pinned wallets stand at the top (fix509), above the
    /// last-message order; pinned ones keep that order among
    /// themselves.
    pub pinned: bool,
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
    /// When this item's reminder rings (fix484), if one waits.
    pub remind_at: Option<i64>,
    pub deleted: bool,
    /// A file post's name and its copy on disk, when downloaded
    /// (fix475): the card opens it direct, no trip to the post.
    pub file_name: Option<String>,
    pub file_path: Option<String>,
    /// Every picture/video of the album this item heads
    /// (fix508), oldest first; empty for a single message.
    /// An album saved to a wallet is ONE item holding all
    /// its photos, not one card per photo.
    pub album: Vec<TopicAlbumItem>,
}

/// One picture or video inside a saved album item (fix508).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopicAlbumItem {
    pub message_id: String,
    pub kind: String,
    pub file_name: Option<String>,
    pub file_path: Option<String>,
}

impl TopicEntry {
    /// Whether this item is an album of several photos/videos.
    #[must_use]
    pub fn is_album(&self) -> bool {
        self.album.len() > 1
    }

    /// Every message id this item stands for: the album's
    /// photos, or just itself.
    #[must_use]
    pub fn message_ids(&self) -> Vec<String> {
        if self.album.is_empty() {
            vec![self.message_id.clone()]
        } else {
            self.album.iter().map(|item| item.message_id.clone()).collect()
        }
    }
}

/// Saved items being dragged from a topic card to a topic row
/// on the left (fix496): dropping moves them there. When the
/// dragged card was marked in multi-select, every marked item
/// travels; otherwise just that card.
#[derive(Debug, Clone)]
struct DraggedTopicItems {
    from_topic: i64,
    items: Vec<(ChatId, String)>,
    label: SharedString,
}

impl DraggedTopicItems {
    fn chip(&self, grip: Point<Pixels>, _: &mut Window, cx: &mut App) -> Entity<DragChip> {
        DragChip::new(self.label.clone(), grip, cx)
    }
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
    crate::store::ensure_encrypted(path).ok()?;
    let db = Connection::open(path).ok()?;
    crate::store::apply_key(&db, path).ok()?;
    db.busy_timeout(std::time::Duration::from_millis(500))
        .ok()?;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS topics (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL,
            color TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            archived INTEGER NOT NULL DEFAULT 0,
            pinned INTEGER NOT NULL DEFAULT 0
         );
         CREATE TABLE IF NOT EXISTS topic_messages (
            topic_id INTEGER NOT NULL,
            chat TEXT NOT NULL,
            message_id TEXT NOT NULL,
            saved_at INTEGER NOT NULL,
            note TEXT,
            remind_at INTEGER,
            album_group TEXT,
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
    let has_remind = db
        .prepare("PRAGMA table_info(topic_messages)")
        .and_then(|mut statement| {
            statement
                .query_map([], |row| row.get::<_, String>(1))?
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .is_ok_and(|columns| columns.iter().any(|column| column == "remind_at"));
    let has_archived = db
        .prepare("PRAGMA table_info(topics)")
        .and_then(|mut statement| {
            statement
                .query_map([], |row| row.get::<_, String>(1))?
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .is_ok_and(|columns| columns.iter().any(|column| column == "archived"));
    if !has_archived {
        let _ = db.execute(
            "ALTER TABLE topics ADD COLUMN archived INTEGER NOT NULL DEFAULT 0",
            [],
        );
    }
    // fix509: pinned wallets stand at the top of the list.
    let has_pinned = db
        .prepare("PRAGMA table_info(topics)")
        .and_then(|mut statement| {
            statement
                .query_map([], |row| row.get::<_, String>(1))?
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .is_ok_and(|columns| columns.iter().any(|column| column == "pinned"));
    if !has_pinned {
        let _ = db.execute(
            "ALTER TABLE topics ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0",
            [],
        );
    }
    if !has_remind {
        let _ = db.execute(
            "ALTER TABLE topic_messages ADD COLUMN remind_at INTEGER",
            [],
        );
    }
    // fix508: an album saved as one wallet item marks every
    // photo row with the album head's id in `album_group`.
    let has_album = db
        .prepare("PRAGMA table_info(topic_messages)")
        .and_then(|mut statement| {
            statement
                .query_map([], |row| row.get::<_, String>(1))?
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .is_ok_and(|columns| columns.iter().any(|column| column == "album_group"));
    if !has_album {
        let _ = db.execute(
            "ALTER TABLE topic_messages ADD COLUMN album_group TEXT",
            [],
        );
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
                    COUNT(DISTINCT COALESCE(tm.album_group, tm.message_id)), MAX(m.sent_at), t.archived, t.pinned
             FROM topics t
             LEFT JOIN topic_messages tm ON tm.topic_id = t.id
             LEFT JOIN messages m ON m.chat = tm.chat AND m.id = tm.message_id
             GROUP BY t.id
             ORDER BY t.pinned DESC,
                      MAX(m.sent_at) IS NULL, MAX(m.sent_at) DESC,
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
                archived: row.get::<_, i64>(6)? != 0,
                pinned: row.get::<_, i64>(7)? != 0,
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

    /// Archives or unarchives a topic (fix490): it hides from
    /// the list, nothing is deleted.
    pub fn set_archived(&mut self, id: i64, archived: bool, cx: &mut Context<Self>) {
        if let Some(db) = open(&self.path) {
            let _ = db.execute(
                "UPDATE topics SET archived = ?2 WHERE id = ?1",
                params![id, i64::from(archived)],
            );
        }
        self.reload();
        cx.notify();
    }

    /// Pins or unpins a wallet (fix509): pinned wallets stand
    /// at the top, newest last message first among themselves.
    pub fn set_pinned(&mut self, id: i64, pinned: bool, cx: &mut Context<Self>) {
        if let Some(db) = open(&self.path) {
            let _ = db.execute(
                "UPDATE topics SET pinned = ?2 WHERE id = ?1",
                params![id, i64::from(pinned)],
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
        let groups: Vec<Vec<String>> =
            message_ids.iter().map(|id| vec![id.clone()]).collect();
        self.save_groups(topic_id, chat, &groups, cx);
    }

    /// Saves groups of messages into a topic (fix508): a group
    /// of several is one album bubble, saved as ONE wallet
    /// item -- every photo row carries the head's id as its
    /// album group, so the card, note, reminder, export and
    /// forward all treat the album as one thing.
    pub fn save_groups(
        &mut self,
        topic_id: i64,
        chat: &ChatId,
        groups: &[Vec<String>],
        cx: &mut Context<Self>,
    ) {
        if let Some(mut db) = open(&self.path)
            && let Ok(tx) = db.transaction()
        {
            for group in groups {
                let album_group = (group.len() > 1).then(|| group[0].clone());
                for id in group {
                    let _ = tx.execute(
                        "INSERT INTO topic_messages
                            (topic_id, chat, message_id, saved_at, album_group)
                         VALUES (?1, ?2, ?3, ?4, ?5)
                         ON CONFLICT(topic_id, chat, message_id)
                         DO UPDATE SET album_group =
                            COALESCE(excluded.album_group, topic_messages.album_group)",
                        params![topic_id, chat.as_str(), id, now(), album_group],
                    );
                }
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
                // An album item's head id removes every photo
                // of the album with it (fix508).
                let _ = tx.execute(
                    "DELETE FROM topic_messages
                     WHERE topic_id = ?1 AND chat = ?2
                       AND (message_id = ?3 OR album_group = ?3)",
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

    /// Sets, snoozes or clears (`None`, done) one item's reminder
    /// (fix484) and tells the app, which rings it through the
    /// same reminder clock and notification as a message's.
    pub fn set_entry_reminder(
        &mut self,
        topic_id: i64,
        chat: &ChatId,
        message_id: &str,
        summary: String,
        at: Option<i64>,
        cx: &mut Context<Self>,
    ) {
        if let Some(db) = open(&self.path) {
            let _ = db.execute(
                "UPDATE topic_messages SET remind_at = ?4
                 WHERE topic_id = ?1 AND chat = ?2 AND message_id = ?3",
                params![topic_id, chat.as_str(), message_id, at],
            );
        }
        cx.emit(TopicReminderSet {
            chat: chat.clone(),
            message_id: message_id.to_owned(),
            summary,
            at,
        });
        self.reload();
        cx.notify();
    }

    /// Moves saved items to another topic (fix485), carrying
    /// each item's note and reminder with it.
    pub fn move_entries(
        &mut self,
        from_topic: i64,
        to_topic: i64,
        marked: &[(ChatId, String)],
        cx: &mut Context<Self>,
    ) {
        if from_topic != to_topic
            && let Some(mut db) = open(&self.path)
            && let Ok(tx) = db.transaction()
        {
            for (chat, id) in marked {
                // An album moves whole (fix508): its head id
                // carries every photo row, note and reminder.
                let _ = tx.execute(
                    "INSERT INTO topic_messages
                        (topic_id, chat, message_id, saved_at, note, remind_at, album_group)
                     SELECT ?2, chat, message_id, saved_at, note, remind_at, album_group
                     FROM topic_messages
                     WHERE topic_id = ?1 AND chat = ?3
                       AND (message_id = ?4 OR album_group = ?4)
                     ON CONFLICT(topic_id, chat, message_id)
                     DO UPDATE SET
                        note = COALESCE(excluded.note, topic_messages.note),
                        remind_at = COALESCE(excluded.remind_at, topic_messages.remind_at),
                        album_group = COALESCE(excluded.album_group, topic_messages.album_group)",
                    params![from_topic, to_topic, chat.as_str(), id],
                );
                let _ = tx.execute(
                    "DELETE FROM topic_messages
                     WHERE topic_id = ?1 AND chat = ?2
                       AND (message_id = ?3 OR album_group = ?3)",
                    params![from_topic, chat.as_str(), id],
                );
            }
            let _ = tx.commit();
        }
        self.reload();
        cx.notify();
    }

    /// Copies saved items to another topic (fix508), albums
    /// whole, carrying each item's note and reminder.
    pub fn copy_entries(
        &mut self,
        from_topic: i64,
        to_topic: i64,
        marked: &[(ChatId, String)],
        cx: &mut Context<Self>,
    ) {
        if from_topic != to_topic
            && let Some(db) = open(&self.path)
        {
            for (chat, id) in marked {
                let _ = db.execute(
                    "INSERT INTO topic_messages
                        (topic_id, chat, message_id, saved_at, note, remind_at, album_group)
                     SELECT ?2, chat, message_id, saved_at, note, remind_at, album_group
                     FROM topic_messages
                     WHERE topic_id = ?1 AND chat = ?3
                       AND (message_id = ?4 OR album_group = ?4)
                     ON CONFLICT(topic_id, chat, message_id)
                     DO UPDATE SET
                        note = COALESCE(excluded.note, topic_messages.note),
                        remind_at = COALESCE(excluded.remind_at, topic_messages.remind_at),
                        album_group = COALESCE(excluded.album_group, topic_messages.album_group)",
                    params![from_topic, to_topic, chat.as_str(), id],
                );
            }
        }
        self.reload();
        cx.notify();
    }

    /// Which topics hold every one of `message_ids` in `chat`.
    #[must_use]
    pub fn holding(&self, chat: &ChatId, message_ids: &[String]) -> Vec<i64> {
        // Exact message only (fix561): a blank id is no
        // identity, so it must never match a saved row and
        // call every such message already saved.
        if message_ids.is_empty()
            || message_ids.iter().any(|id| id.trim().is_empty())
        {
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
    /// bubble's own data read from the message store. An album
    /// stands as ONE entry holding all its photos (fix508):
    /// rows saved with an album group, and -- for albums saved
    /// before grouping -- photo/video rows that fold together
    /// in the chat (same sender, under a minute apart, caption
    /// only on the last) fold here the same way.
    #[must_use]
    pub fn entries(&self, topic_id: i64) -> Vec<TopicEntry> {
        let Some(db) = open(&self.path) else {
            return Vec::new();
        };
        let Ok(mut statement) = db.prepare(
            "SELECT tm.chat, tm.message_id, m.sent_at, m.from_me, m.sender,
                    m.author, m.kind, m.text, m.local_note, m.deleted, m.media_name, m.media_file,
                    tm.note, tm.remind_at, tm.album_group
             FROM topic_messages tm
             JOIN messages m ON m.chat = tm.chat AND m.id = tm.message_id
             WHERE tm.topic_id = ?1
             ORDER BY m.sent_at DESC, m.id DESC",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = statement.query_map([topic_id], |row| {
            Ok((
                TopicEntry {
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
                    remind_at: row.get(13)?,
                    album: Vec::new(),
                },
                row.get::<_, Option<String>>(14)?,
            ))
        }) else {
            return Vec::new();
        };
        let rows: Vec<(TopicEntry, Option<String>)> = rows.filter_map(Result::ok).collect();
        fold_albums(rows)
    }
}

/// Folds album rows into one entry each (fix508). Rows are
/// newest first; a folded entry stands at its newest photo,
/// heads with its oldest, and carries the caption, note and
/// reminder found on any of its photos.
fn fold_albums(rows: Vec<(TopicEntry, Option<String>)>) -> Vec<TopicEntry> {
    // Oldest first, so an album run reads in sending order.
    let mut oldest: Vec<(TopicEntry, Option<String>)> = rows.into_iter().rev().collect();
    let mut groups: Vec<Vec<TopicEntry>> = Vec::new();
    let mut index = 0;
    while index < oldest.len() {
        let group = oldest[index].1.clone();
        if let Some(group) = group {
            let chat = oldest[index].0.chat.clone();
            let mut members = Vec::new();
            let mut rest = Vec::new();
            for (entry, entry_group) in oldest.drain(..) {
                if entry.chat == chat && entry_group.as_deref() == Some(group.as_str()) {
                    members.push(entry);
                } else {
                    rest.push((entry, entry_group));
                }
            }
            oldest = rest;
            groups.push(members);
            continue;
        }
        // No group marked: fold a chat album run (fix508), the
        // same rule the chat folds by -- photos/videos from one
        // sender under a minute apart, caption only on the last.
        let foldable = |entry: &TopicEntry| {
            matches!(entry.kind.as_str(), "Photo" | "Video") && !entry.deleted
        };
        if foldable(&oldest[index].0) {
            let mut end = index + 1;
            while end < oldest.len()
                && oldest[end].1.is_none()
                && oldest[end - 1].0.text.as_deref().is_none_or(|t| t.trim().is_empty())
                && foldable(&oldest[end].0)
                && oldest[end].0.chat == oldest[index].0.chat
                && oldest[end].0.from_me == oldest[index].0.from_me
                && oldest[end].0.sender == oldest[index].0.sender
                && (0..=60).contains(&(oldest[end].0.sent_at - oldest[end - 1].0.sent_at))
            {
                end += 1;
            }
            if end - index >= 2 {
                let members: Vec<TopicEntry> =
                    oldest.drain(index..end).map(|(entry, _)| entry).collect();
                groups.push(members);
                continue;
            }
        }
        groups.push(vec![oldest.remove(index).0]);
    }
    let mut entries: Vec<TopicEntry> = groups
        .into_iter()
        .map(|members| {
            if members.len() == 1 {
                return members.into_iter().next().unwrap_or_else(|| unreachable!());
            }
            let mut head = members[0].clone();
            head.sent_at = members.last().map_or(head.sent_at, |last| last.sent_at);
            head.text = members
                .iter()
                .rev()
                .find_map(|member| {
                    member
                        .text
                        .clone()
                        .filter(|text| !text.trim().is_empty())
                })
                .or(head.text);
            head.topic_note = members
                .iter()
                .find_map(|member| member.topic_note.clone())
                .or(head.topic_note);
            head.local_note = members
                .iter()
                .find_map(|member| member.local_note.clone())
                .or(head.local_note);
            head.remind_at = members
                .iter()
                .find_map(|member| member.remind_at)
                .or(head.remind_at);
            head.kind = "Album".to_owned();
            head.album = members
                .iter()
                .map(|member| TopicAlbumItem {
                    message_id: member.message_id.clone(),
                    kind: member.kind.clone(),
                    file_name: member.file_name.clone(),
                    file_path: member.file_path.clone(),
                })
                .collect();
            head
        })
        .collect();
    entries.sort_by(|a, b| b.sent_at.cmp(&a.sent_at).then(b.message_id.cmp(&a.message_id)));
    entries
}

/// A topic item's reminder was set, snoozed or done (fix484):
/// ring it at `at`, or forget it when `at` is `None`.
#[derive(Debug, Clone)]
pub struct TopicReminderSet {
    pub chat: ChatId,
    pub message_id: String,
    pub summary: String,
    pub at: Option<i64>,
}

impl EventEmitter<TopicReminderSet> for TopicBook {}

/// A saved message's arrow was pressed: open its chat at that bubble.
#[derive(Debug, Clone)]
pub struct TopicMessageOpened {
    pub chat: ChatId,
    pub message_id: String,
    pub sent_at: i64,
}

/// A wallet item's Forward button was pressed (fix501):
/// forward the original message through the chat picker.
#[derive(Debug, Clone)]
pub struct TopicItemForward {
    pub chat: ChatId,
    /// Every message to forward: an album's photos all go in
    /// one picker (fix508).
    pub message_ids: Vec<String>,
}

/// A wallet item's Preview was pressed (fix508): open it in
/// the same viewer a chat opens -- an album as its own
/// carousel with strip, reply, forward and go-to-message, a
/// file as its bubble would open it.
#[derive(Debug, Clone)]
pub struct TopicPreviewOpened {
    pub chat: ChatId,
    /// The album's photos, or the one file message.
    pub message_ids: Vec<String>,
    /// Which of them stands open first.
    pub at: String,
}

/// Share a topic summary to chats the app picks (fix489).
#[derive(Debug, Clone)]
pub struct TopicSummaryShare {
    pub text: String,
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
    /// The item whose reminder is being set (fix484), and the
    /// typed custom date/time for it.
    remind_for: Option<(ChatId, String)>,
    remind_input: Entity<TextInput>,
    /// Small calendar with minutes for the reminder (fix497).
    remind_picker: Entity<DateTimePicker>,
    remind_bad: bool,
    /// The item whose file preview shows (fix487), and the
    /// PDF/Excel text read for it.
    /// (fix508: Preview opens the normal chat viewer, so no
    /// inline preview state stands here any more.)
    /// Search filters in the open topic (fix488): kind, how
    /// recent, and a sender name typed beside the search.
    filter_kind: &'static str,
    filter_days: Option<i64>,
    sender_input: Entity<TextInput>,
    /// Archived topics shown in the list (fix490).
    show_archived: bool,
    /// Date filter beside the search box (fix492): whole days,
    /// both included, only while `date_filter` is on.
    date_filter: bool,
    date_from: Entity<DateTimePicker>,
    date_to: Entity<DateTimePicker>,
    /// True for the right pane: it shows the open topic's saved
    /// messages; the left pane always shows the topic list.
    detail_only: bool,
    /// The topic being renamed, its name in `renaming`.
    rename_for: Option<i64>,
    /// The topic asking to be deleted.
    delete_for: Option<i64>,
    /// The topic whose colors show.
    colors_for: Option<i64>,
    /// The topic whose Rename/Color/Delete/Archive menu stands
    /// open under its three dots (fix504).
    actions_for: Option<i64>,
    /// The saved item whose note Copy/Edit/Remove menu stands
    /// open under its three dots (fix505).
    note_actions_for: Option<(ChatId, String)>,
    /// The saved item whose other options (Remove, Add note,
    /// Remind me) stand open under its three dots (fix507);
    /// Copy, Forward, Open and Go to message stay as icons.
    entry_actions_for: Option<(ChatId, String)>,
    /// The saved post asking to be removed: chat and message id.
    /// Removing asks first (fix476); the post stays in its chat.
    remove_for: Option<(ChatId, String)>,
    /// Multi-select in the open topic (fix477): marked posts,
    /// and whether removing them all is being confirmed.
    selecting: bool,
    /// Export row open, its scope, and its last result (fix483).
    exporting: bool,
    /// Main Wallet export row open (fix500): every wallet.
    main_exporting: bool,
    export_selected_only: bool,
    export_note: Option<String>,
    selected: std::collections::HashSet<(ChatId, String)>,
    remove_selected: bool,
    /// Which selected-items drop list stands open (fix495):
    /// `Some(false)` copy, `Some(true)` move, one at a time.
    drop_list: Option<bool>,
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
impl EventEmitter<TopicSummaryShare> for TopicsPane {}
impl EventEmitter<TopicItemForward> for TopicsPane {}
impl EventEmitter<TopicPreviewOpened> for TopicsPane {}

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
        cx.observe(&book, |pane, book, cx| {
            // Items dragged or moved out of the open topic leave
            // the marked set too (fix496), so the count never
            // names posts that are no longer here.
            if pane.detail_only && !pane.selected.is_empty() {
                if let Some(open) = book.read(cx).open_topic() {
                    let here: std::collections::HashSet<(ChatId, String)> = book
                        .read(cx)
                        .entries(open)
                        .into_iter()
                        .map(|entry| (entry.chat, entry.message_id))
                        .collect();
                    pane.selected.retain(|key| here.contains(key));
                    if pane.selected.is_empty() {
                        pane.drop_list = None;
                    }
                }
            }
            cx.notify();
        })
        .detach();
        let search = cx.new(|cx| TextInput::new("Search wallet and saved messages", cx));
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        let adding = cx.new(|cx| TextInput::new("New wallet name", cx));
        cx.subscribe_in(&adding, window, |pane, _, Submitted(text), window, cx| {
            pane.add_topic(text.clone(), window, cx);
        })
        .detach();
        let renaming = cx.new(|cx| TextInput::new("Wallet name", cx));
        cx.subscribe_in(&renaming, window, |pane, _, Submitted(text), window, cx| {
            pane.submit_rename(text.clone(), window, cx);
        })
        .detach();
        let today = chrono::Local::now().date_naive();
        let date_from = cx.new(|_| DateTimePicker::small_date(today - chrono::Duration::days(30)));
        let date_to = cx.new(|_| DateTimePicker::small_date(today));
        cx.observe(&date_from, |_, _, cx| cx.notify()).detach();
        cx.observe(&date_to, |_, _, cx| cx.notify()).detach();
        let sender_input = cx.new(|cx| TextInput::new("Sender", cx));
        cx.observe(&sender_input, |_, _, cx| cx.notify()).detach();
        let remind_input = cx.new(|cx| TextInput::new("2026-12-31 09:00", cx));
        let remind_picker = cx.new(|_| DateTimePicker::small_datetime());
        cx.observe(&remind_picker, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&remind_input, window, |pane, _, Submitted(text), window, cx| {
            pane.submit_reminder(text.clone(), window, cx);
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
            remind_for: None,
            remind_input,
            remind_picker,
            remind_bad: false,

            filter_kind: "All",
            filter_days: None,
            sender_input,
            show_archived: false,
            date_filter: false,
            date_from,
            date_to,
            detail_only,
            rename_for: None,
            delete_for: None,
            colors_for: None,
            actions_for: None,
            note_actions_for: None,
            entry_actions_for: None,
            remove_for: None,
            selecting: false,
            exporting: false,
            main_exporting: false,
            export_selected_only: false,
            export_note: None,
            selected: std::collections::HashSet::new(),
            remove_selected: false,
            drop_list: None,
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

    fn reminder_summary(&self, topic: &Topic, entry: &TopicEntry) -> String {
        let body = entry
            .topic_note
            .clone()
            .or_else(|| entry.text.clone())
            .or_else(|| entry.file_name.clone())
            .unwrap_or_else(|| entry.kind.clone());
        format!("Wallet {}: {body}", topic.name)
    }

    fn set_reminder(
        &mut self,
        topic: &Topic,
        entry: &TopicEntry,
        at: Option<i64>,
        cx: &mut Context<Self>,
    ) {
        let summary = self.reminder_summary(topic, entry);
        let (topic_id, chat, message_id) =
            (topic.id, entry.chat.clone(), entry.message_id.clone());
        self.book.update(cx, |book, cx| {
            book.set_entry_reminder(topic_id, &chat, &message_id, summary, at, cx)
        });
        self.remind_for = None;
        self.remind_bad = false;
        cx.notify();
    }

    fn submit_reminder(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(topic) = self.book.read(cx).open_topic().and_then(|id| {
            self.book
                .read(cx)
                .topics()
                .iter()
                .find(|topic| topic.id == id)
                .cloned()
        }) else {
            return;
        };
        let Some((chat, message_id)) = self.remind_for.clone() else {
            return;
        };
        let Some(entry) = self
            .book
            .read(cx)
            .entries(topic.id)
            .into_iter()
            .find(|entry| entry.chat == chat && entry.message_id == message_id)
        else {
            return;
        };
        match parse_reminder_time(text.trim()) {
            Some(at) => {
                self.set_reminder(&topic, &entry, Some(at), cx);
                self.remind_input
                    .update(cx, |input, cx| input.clear(window, cx));
            }
            None => {
                self.remind_bad = true;
                cx.notify();
            }
        }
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
            .px(px(10.0))
            .py(px(7.0))
            .flex()
            .flex_col()
            .gap(px(3.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(rgb(theme.line))
            .cursor_pointer()
            .hover(|row| row.bg(theme.hover))
            .when(self.book.read(cx).open_topic() == Some(id), |row| {
                row.bg(theme.hover).border_color(rgb(theme.accent))
            })
            .on_click(cx.listener(move |pane, _, _, cx| {
                pane.book
                    .update(cx, |book, cx| book.set_open_topic(Some(id), cx));
                cx.notify();
            }))
            // A saved card (or every marked card) dropped on this
            // row moves into this topic (fix496); the row lights
            // while the drag is over it.
            .drag_over::<DraggedTopicItems>(move |style, _, _, _| {
                style
                    .border_color(rgb(theme.accent))
                    .bg(rgba((theme.accent << 8) | 0x33))
            })
            .on_drop(cx.listener(move |pane, dragged: &DraggedTopicItems, _, cx| {
                if dragged.from_topic != id && !dragged.items.is_empty() {
                    let items = dragged.items.clone();
                    pane.book.update(cx, |book, cx| {
                        book.move_entries(dragged.from_topic, id, &items, cx)
                    });
                }
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .size(px(8.0))
                            .flex_none()
                            .rounded_full()
                            .bg(rgb(topic.color_value())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(14.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.text))
                            .child(topic.name.clone()),
                    )
                    .when(topic.pinned, |row| {
                        row.child(
                            svg()
                                .path(Icon::Pin.path())
                                .size(px(13.0))
                                .flex_none()
                                .text_color(rgb(theme.accent)),
                        )
                    })
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(theme.muted))
                            .child(topic.count.to_string()),
                    )
                    .child(
                        Button::new(SharedString::from(format!("topic-actions-{id}")))
                            .icon(Icon::More)
                            .size(ButtonSize::Small)
                            .variant(ButtonVariant::Ghost)
                            .selected(self.actions_for == Some(id))
                            .on_click(cx.listener(move |pane, _, _, cx| {
                                cx.stop_propagation();
                                pane.actions_for =
                                    (pane.actions_for != Some(id)).then_some(id);
                                cx.notify();
                            })),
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
        // Rename, color, delete and archive stand under the
        // row's three dots (fix504), not on the row itself.
        if self.actions_for == Some(id) {
        row = row.child(
            div()
                .pl(px(18.0))
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1()
                .child(
                    Button::new(SharedString::from(format!("topic-pin-{id}")))
                        .icon(Icon::Pin)
                        .label(if topic.pinned {
                            cx.tr("Unpin")
                        } else {
                            cx.tr("Pin to top")
                        })
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Ghost)
                        .on_click(cx.listener(move |pane, _, _, cx| {
                            cx.stop_propagation();
                            pane.actions_for = None;
                            let pinned = pane
                                .book
                                .read(cx)
                                .topics()
                                .iter()
                                .find(|topic| topic.id == id)
                                .is_some_and(|topic| topic.pinned);
                            pane.book
                                .update(cx, |book, cx| book.set_pinned(id, !pinned, cx));
                            cx.notify();
                        })),
                )
                .child(
                    Button::new(SharedString::from(format!("topic-rename-{id}")))
                        .icon(Icon::Edit)
                        .label(cx.tr("Rename"))
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Ghost)
                        .on_click(cx.listener(move |pane, _, window, cx| {
                            cx.stop_propagation();
                            pane.actions_for = None;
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
                            pane.actions_for = None;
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
                            pane.actions_for = None;
                            pane.delete_for = Some(id);
                            cx.notify();
                        })),
                )
                .child(
                    Button::new(SharedString::from(format!("topic-archive-{id}")))
                        .label(if topic.archived {
                            cx.tr("Unarchive")
                        } else {
                            cx.tr("Archive")
                        })
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Ghost)
                        .on_click(cx.listener(move |pane, _, _, cx| {
                            cx.stop_propagation();
                            pane.actions_for = None;
                            let archived = pane
                                .book
                                .read(cx)
                                .topics()
                                .iter()
                                .find(|topic| topic.id == id)
                                .is_some_and(|topic| topic.archived);
                            pane.book
                                .update(cx, |book, cx| book.set_archived(id, !archived, cx));
                            cx.notify();
                        })),
                ),
        );
        }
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
                            .child(cx.tr("Delete this wallet? Its messages stay in their chats.")),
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
        } else if entry.is_album() {
            format!("{} · {} {}", cx.tr("Album"), entry.album.len(), cx.tr("photos"))
        } else {
            entry.kind.clone()
        };
        let opened = TopicMessageOpened {
            chat: entry.chat.clone(),
            message_id: entry.message_id.clone(),
            sent_at: entry.sent_at,
        };
        let (topic_id, chat, message_id) = (topic.id, entry.chat.clone(), entry.message_id.clone());
        let query = self.query(cx);
        // Dragging this card by its grip moves it to the topic
        // row it is dropped on (fix496); a marked card drags
        // every marked item with it.
        let key = (entry.chat.clone(), entry.message_id.clone());
        let dragged_items: Vec<(ChatId, String)> =
            if self.selecting && self.selected.contains(&key) {
                self.selected.iter().cloned().collect()
            } else {
                vec![key]
            };
        let menu_open = self
            .entry_actions_for
            .as_ref()
            .is_some_and(|(c, id)| *c == entry.chat && *id == entry.message_id);
        let show_note = menu_open
            || entry.topic_note.is_some()
            || self
                .note_for
                .as_ref()
                .is_some_and(|(c, id)| *c == entry.chat && *id == entry.message_id);
        let show_reminder = menu_open
            || entry.remind_at.is_some()
            || self
                .remind_for
                .as_ref()
                .is_some_and(|(c, id)| *c == entry.chat && *id == entry.message_id);
        let dragged = DraggedTopicItems {
            from_topic: topic.id,
            label: if dragged_items.len() > 1 {
                SharedString::from(format!("{} {}", dragged_items.len(), cx.tr("selected")))
            } else {
                SharedString::from(body.clone())
            },
            items: dragged_items,
        };
        div()
            .mx_2()
            .px(px(10.0))
            .py(px(7.0))
            .flex()
            .flex_col()
            .gap(px(3.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.deep))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "topic-entry-drag-{}",
                                entry.message_id
                            )))
                            .flex_none()
                            .px(px(2.0))
                            .text_size(px(13.0))
                            .text_color(rgb(theme.muted))
                            .cursor_grab()
                            .tooltip(Tooltip::text("Drag to a wallet on the left"))
                            .child("\u{2807}")
                            .on_drag(dragged, DraggedTopicItems::chip),
                    )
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
                            .text_size(px(13.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.accent))
                            .child(sender),
                    )
                    .child(
                        Button::new(SharedString::from(format!(
                            "topic-entry-copy-{}",
                            entry.message_id
                        )))
                        .icon(Icon::Copy)
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Ghost)
                        .tooltip(cx.tr("Copy"))
                        .on_click({
                            let copied = entry
                                .text
                                .clone()
                                .filter(|text| !text.trim().is_empty())
                                .or_else(|| entry.file_name.clone())
                                .unwrap_or_else(|| entry.kind.clone());
                            move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    copied.clone(),
                                ));
                            }
                        }),
                    )
                    .child(
                        Button::new(SharedString::from(format!(
                            "topic-entry-forward-{}",
                            entry.message_id
                        )))
                        .icon(Icon::Forward)
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Ghost)
                        .tooltip(cx.tr("Forward"))
                        .on_click(cx.listener({
                            let forward = TopicItemForward {
                                chat: entry.chat.clone(),
                                message_ids: entry.message_ids(),
                            };
                            move |_, _, _, cx| cx.emit(forward.clone())
                        })),
                    )
                    .child(
                        Button::new(SharedString::from(format!(
                            "topic-entry-actions-{message_id}"
                        )))
                        .icon(Icon::More)
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Ghost)
                        .selected(menu_open)
                        .tooltip(cx.tr("More options"))
                        .on_click(cx.listener(move |pane, _, _, cx| {
                            let key = (chat.clone(), message_id.clone());
                            pane.entry_actions_for =
                                (pane.entry_actions_for.as_ref() != Some(&key)).then_some(key);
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
            .when(menu_open, |card| {
                let (chat, message_id) = (entry.chat.clone(), entry.message_id.clone());
                card.child(
                    div().flex().items_center().gap_1().child(
                        Button::new(SharedString::from(format!(
                            "topic-entry-remove-{message_id}"
                        )))
                        .icon(Icon::Trash)
                        .label(cx.tr("Remove from wallet"))
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Ghost)
                        .on_click(cx.listener(move |pane, _, _, cx| {
                            pane.entry_actions_for = None;
                            pane.remove_for = Some((chat.clone(), message_id.clone()));
                            cx.notify();
                        })),
                    ),
                )
            })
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
                                        "Remove from this wallet? The message stays in its chat.",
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
            .when(
                entry.is_album()
                    || entry.file_name.is_none()
                    || entry
                        .text
                        .as_deref()
                        .is_some_and(|text| !text.trim().is_empty()),
                |card| {
                    card.child(
                        div()
                            .text_size(px(13.5))
                            .line_height(px(18.0))
                            .text_color(rgb(theme.text))
                            .child(body),
                    )
                },
            )
            .when_some(entry.file_name.clone().filter(|_| !entry.is_album()), |card, name| {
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
                                .size(px(14.0))
                                .flex_none()
                                .text_color(rgb(theme.accent)),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .max_w(px(460.0))
                                .truncate()
                                .text_size(px(13.0))
                                .text_color(rgb(theme.text))
                                .child(name),
                        )
                        .child({
                            // Preview opens the same viewer a
                            // chat opens (fix508): carousel for
                            // photo/video, reader for documents.
                            let preview = TopicPreviewOpened {
                                chat: entry.chat.clone(),
                                message_ids: vec![entry.message_id.clone()],
                                at: entry.message_id.clone(),
                            };
                            Button::new(SharedString::from(format!(
                                "topic-entry-preview-{}",
                                entry.message_id
                            )))
                            .label(cx.tr("Preview"))
                            .size(ButtonSize::Small)
                            .variant(ButtonVariant::Ghost)
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(preview.clone());
                            }))
                        })
                        .child(div().flex_1())
                        .when_some(path, |row, path| {
                            row.child(
                                Button::new(SharedString::from(format!(
                                    "topic-entry-open-file-{}",
                                    entry.message_id
                                )))
                                .icon(Icon::PopOut)
                                .size(ButtonSize::Small)
                                .variant(ButtonVariant::Ghost)
                                .tooltip(cx.tr("Open file"))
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
            .when(entry.is_album(), |card| {
                card.child(self.album_grid(entry, theme, cx))
            })
            .when_some(entry.local_note.clone(), |card, note| {
                let copy = note.clone();
                card.child(
                    div()
                        .flex()
                        .items_start()
                        .gap_1()
                        .child(note_box(&note, &query, theme))
                        .child(
                            Button::new(SharedString::from(format!(
                                "topic-local-note-copy-{}",
                                entry.message_id
                            )))
                            .icon(Icon::Copy)
                            .size(ButtonSize::Small)
                            .variant(ButtonVariant::Ghost)
                            .tooltip(cx.tr("Copy"))
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                            }),
                        ),
                )
            })
            // The note on this item in this topic (fix482):
            // shown with Edit/Remove, or Add note when none.
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(150.0))
                            .truncate()
                            .text_size(px(11.5))
                            .text_color(rgb(theme.muted))
                            .child(format!("{chat_title} · {}", stamp(entry.sent_at))),
                    )
                    .when(show_note, |row| {
                        row.child(self.entry_note_row(topic, entry, theme, cx))
                    })
                    .when(show_reminder, |row| {
                        row.child(self.entry_reminder_row(topic, entry, theme, cx))
                    }),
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
                .w_full()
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
        if existing.is_none() {
            // No note yet: Add note stands direct, nothing to hide.
            let edit_chat = chat.clone();
            let edit_id = message_id.clone();
            return div().flex().items_center().child(
                Button::new(SharedString::from(format!(
                    "topic-note-edit-{message_id}"
                )))
                .icon(Icon::Edit)
                .label(cx.tr("Add note"))
                .size(ButtonSize::Small)
                .variant(ButtonVariant::Ghost)
                .on_click(cx.listener(move |pane, _, window, cx| {
                    pane.note_for = Some((edit_chat.clone(), edit_id.clone()));
                    pane.note_input
                        .update(cx, |input, cx| input.set_text("", window, cx));
                    cx.notify();
                })),
            );
        }
        let note = existing.unwrap_or_default();
        let query = self.query(cx);
        let menu_open = self
            .note_actions_for
            .as_ref()
            .is_some_and(|(c, id)| *c == chat && *id == message_id);
        let dots_chat = chat.clone();
        let dots_id = message_id.clone();
        let mut column = div().flex().flex_col().gap_1().child(
            div()
                .flex()
                .items_start()
                .gap_1()
                .child(note_box(&note, &query, theme))
                .child(
                    Button::new(SharedString::from(format!(
                        "topic-note-actions-{message_id}"
                    )))
                    .icon(Icon::More)
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Ghost)
                    .selected(menu_open)
                    .tooltip(cx.tr("Note actions"))
                    .on_click(cx.listener(move |pane, _, _, cx| {
                        let key = (dots_chat.clone(), dots_id.clone());
                        pane.note_actions_for =
                            (pane.note_actions_for.as_ref() != Some(&key)).then_some(key);
                        cx.notify();
                    })),
                ),
        );
        if menu_open {
            let copy = note.clone();
            let edit_chat = chat.clone();
            let edit_id = message_id.clone();
            let edit_note = note.clone();
            column = column.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        Button::new(SharedString::from(format!(
                            "topic-note-copy-{message_id}"
                        )))
                        .icon(Icon::Copy)
                        .label(cx.tr("Copy"))
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Ghost)
                        .on_click(cx.listener(move |pane, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                            pane.note_actions_for = None;
                            cx.notify();
                        })),
                    )
                    .child(
                        Button::new(SharedString::from(format!(
                            "topic-note-edit-{message_id}"
                        )))
                        .icon(Icon::Edit)
                        .label(cx.tr("Edit note"))
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Ghost)
                        .on_click(cx.listener(move |pane, _, window, cx| {
                            pane.note_actions_for = None;
                            pane.note_for = Some((edit_chat.clone(), edit_id.clone()));
                            pane.note_input
                                .update(cx, |input, cx| input.set_text(&edit_note, window, cx));
                            cx.notify();
                        })),
                    )
                    .child(
                        Button::new(SharedString::from(format!(
                            "topic-note-remove-{message_id}"
                        )))
                        .icon(Icon::Trash)
                        .label(cx.tr("Remove note"))
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Ghost)
                        .on_click(cx.listener(move |pane, _, _, cx| {
                            pane.note_actions_for = None;
                            pane.book.update(cx, |book, cx| {
                                book.set_entry_note(topic_id, &chat, &message_id, None, cx)
                            });
                            cx.notify();
                        })),
                    ),
            );
        }
        column
    }

    fn export_row(&self, topic: &Topic, theme: Theme, cx: &mut Context<Self>) -> gpui::Div {
        let selected_count = self.selected.len();
        let mut row = div()
            .px_2()
            .pb_1()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("Export:")),
            )
            .child(
                Button::new("topic-export-all")
                    .label(cx.tr("All"))
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Ghost)
                    .selected(!self.export_selected_only)
                    .on_click(cx.listener(|pane, _, _, cx| {
                        pane.export_selected_only = false;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("topic-export-selected")
                    .label(format!("{} ({selected_count})", cx.tr("Selected")))
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Ghost)
                    .selected(self.export_selected_only)
                    .on_click(cx.listener(|pane, _, _, cx| {
                        pane.export_selected_only = true;
                        pane.selecting = true;
                        cx.notify();
                    })),
            );
        for (label, format) in [
            ("PDF", TopicExport::Pdf),
            ("Excel", TopicExport::Excel),
            ("JSON", TopicExport::Json),
            ("ZIP with files", TopicExport::ZipFiles),
        ] {
            let topic = topic.clone();
            row = row.child(
                Button::new(SharedString::from(format!("topic-export-{label}")))
                    .label(cx.tr(label))
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Secondary)
                    .on_click(cx.listener(move |pane, _, _, cx| {
                        pane.run_topic_export(topic.clone(), format, cx);
                    })),
            );
        }
        if let Some(note) = &self.export_note {
            row = row.child(
                div()
                    .w_full()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(note.clone()),
            );
        }
        row
    }

    fn run_topic_export(
        &mut self,
        topic: Topic,
        format: TopicExport,
        cx: &mut Context<Self>,
    ) {
        let mut entries = self.book.read(cx).entries(topic.id);
        if self.export_selected_only {
            if self.selected.is_empty() {
                self.export_note = Some(
                    cx.tr("Select items first, or choose All to export.")
                        .to_owned(),
                );
                cx.notify();
                return;
            }
            entries.retain(|entry| {
                self.selected
                    .contains(&(entry.chat.clone(), entry.message_id.clone()))
            });
        }
        let titles = self.titles.clone();
        let picking = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(cx.tr("Export here").into()),
        });
        cx.spawn(async move |pane, cx| {
            let into = match picking.await {
                Ok(Ok(Some(mut paths))) if !paths.is_empty() => paths.swap_remove(0),
                _ => return,
            };
            let written = write_topic_export(&topic, &entries, &titles, format, &into);
            let _ = pane.update(cx, |pane, cx| {
                pane.export_note = Some(match &written {
                    Ok(path) => format!(
                        "{}: {}",
                        cx.tr("Exported"),
                        path.file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    ),
                    Err(error) => format!("{}: {error}", cx.tr("Export failed")),
                });
                cx.notify();
            });
            if let Ok(path) = written {
                cx.update(|cx| cx.reveal_path(&path));
            }
        })
        .detach();
    }

    /// Exports every wallet (archived too) in one format into
    /// a chosen folder, one file per wallet (fix500).
    fn run_wallet_export(&mut self, format: TopicExport, cx: &mut Context<Self>) {
        let wallets: Vec<(Topic, Vec<TopicEntry>)> = self
            .book
            .read(cx)
            .topics()
            .iter()
            .map(|topic| (topic.clone(), self.book.read(cx).entries(topic.id)))
            .collect();
        if wallets.is_empty() {
            self.export_note = Some(cx.tr("No wallets to export yet.").to_owned());
            cx.notify();
            return;
        }
        let titles = self.titles.clone();
        let picking = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(cx.tr("Export here").into()),
        });
        cx.spawn(async move |pane, cx| {
            let into = match picking.await {
                Ok(Ok(Some(mut paths))) if !paths.is_empty() => paths.swap_remove(0),
                _ => return,
            };
            let mut done = 0usize;
            let mut failed = 0usize;
            for (topic, entries) in &wallets {
                match write_topic_export(topic, entries, &titles, format, &into) {
                    Ok(_) => done += 1,
                    Err(_) => failed += 1,
                }
            }
            let _ = pane.update(cx, |pane, cx| {
                pane.export_note = Some(format!(
                    "{}: {done} {} ({failed} {})",
                    cx.tr("Exported"),
                    cx.tr("wallets"),
                    cx.tr("failed")
                ));
                cx.notify();
            });
            cx.update(|cx| cx.reveal_path(&into));
        })
        .detach();
    }

    fn entry_reminder_row(
        &self,
        topic: &Topic,
        entry: &TopicEntry,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let now = chrono::Local::now().timestamp();
        if let Some(at) = entry.remind_at {
            let due = at <= now;
            let (topic, entry) = (topic.clone(), entry.clone());
            let (topic2, entry2) = (topic.clone(), entry.clone());
            return div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    svg()
                        .path(Icon::Bell.path())
                        .size(px(15.0))
                        .flex_none()
                        .text_color(rgb(if due { theme.alert } else { theme.accent })),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(13.0))
                        .text_color(rgb(theme.text))
                        .child(if due {
                            format!("{} · {}", cx.tr("Reminder due"), stamp(at))
                        } else {
                            format!("{} {}", cx.tr("Reminder"), stamp(at))
                        }),
                )
                .child(
                    Button::new(SharedString::from(format!(
                        "topic-remind-snooze-{}",
                        entry.message_id
                    )))
                    .label(cx.tr("Snooze 1 hour"))
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Secondary)
                    .on_click(cx.listener(move |pane, _, _, cx| {
                        pane.set_reminder(
                            &topic,
                            &entry,
                            Some(chrono::Local::now().timestamp() + 3600),
                            cx,
                        );
                    })),
                )
                .child(
                    Button::new(SharedString::from(format!(
                        "topic-remind-done-{}",
                        entry2.message_id
                    )))
                    .label(cx.tr("Done"))
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Primary)
                    .on_click(cx.listener(move |pane, _, _, cx| {
                        pane.set_reminder(&topic2, &entry2, None, cx);
                    })),
                );
        }
        let choosing = self
            .remind_for
            .as_ref()
            .is_some_and(|(chat, id)| *chat == entry.chat && *id == entry.message_id);
        if !choosing {
            let (chat, message_id) = (entry.chat.clone(), entry.message_id.clone());
            return div().flex().child(
                Button::new(SharedString::from(format!(
                    "topic-remind-{}",
                    entry.message_id
                )))
                .icon(Icon::Bell)
                .label(cx.tr("Remind me"))
                .size(ButtonSize::Small)
                .variant(ButtonVariant::Ghost)
                .on_click(cx.listener(move |pane, _, _, cx| {
                    pane.remind_for = Some((chat.clone(), message_id.clone()));
                    pane.remind_bad = false;
                    cx.notify();
                })),
            );
        }
        let mut row = div().w_full().flex().flex_wrap().items_center().gap_1();
        for (label, at) in reminder_choices() {
            let (topic, entry) = (topic.clone(), entry.clone());
            row = row.child(
                Button::new(SharedString::from(format!(
                    "topic-remind-choice-{}-{label}",
                    entry.message_id
                )))
                .label(cx.tr(label))
                .size(ButtonSize::Small)
                .variant(ButtonVariant::Secondary)
                .on_click(cx.listener(move |pane, _, _, cx| {
                    pane.set_reminder(&topic, &entry, Some(at), cx);
                })),
            );
        }
        let (topic, entry) = (topic.clone(), entry.clone());
        let cancel_id = entry.message_id.clone();
        row.child(self.remind_picker.clone())
            .child(
                Button::new(SharedString::from(format!(
                    "topic-remind-custom-{}",
                    entry.message_id
                )))
                .label(cx.tr("Set"))
                .size(ButtonSize::Small)
                .variant(ButtonVariant::Primary)
                .on_click(cx.listener(move |pane, _, _, cx| {
                    match pane.remind_picker.read(cx).timestamp() {
                        Some(at) if at > chrono::Local::now().timestamp() => {
                            pane.set_reminder(&topic, &entry, Some(at), cx);
                        }
                        _ => {
                            pane.remind_bad = true;
                            cx.notify();
                        }
                    }
                })),
            )
            .child(
                Button::new(SharedString::from(format!(
                    "topic-remind-cancel-{cancel_id}"
                )))
                .label(cx.tr("Cancel"))
                .size(ButtonSize::Small)
                .variant(ButtonVariant::Ghost)
                .on_click(cx.listener(|pane, _, _, cx| {
                    pane.remind_for = None;
                    cx.notify();
                })),
            )
            .when(self.remind_bad, |row| {
                row.child(
                    div()
                        .w_full()
                        .text_size(px(12.5))
                        .text_color(rgb(theme.alert))
                        .child(cx.tr(
                            "Pick a future date and time on the calendar.",
                        )),
                )
            })
    }

    /// An album item's grid (fix508), as a chat bubble shows
    /// it: up to four tiles, "+N" on the last when more stand
    /// behind it, Preview beside the count. Pressing a tile
    /// or Preview opens the normal chat viewer on that photo,
    /// with the album as its strip.
    fn album_grid(
        &self,
        entry: &TopicEntry,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let ids = entry.message_ids();
        let shown = entry.album.len().min(4);
        let mut tiles = div().flex().flex_wrap().gap(px(3.0));
        for (index, item) in entry.album.iter().take(shown).enumerate() {
            let preview = TopicPreviewOpened {
                chat: entry.chat.clone(),
                message_ids: ids.clone(),
                at: item.message_id.clone(),
            };
            let path = item
                .file_path
                .clone()
                .map(PathBuf::from)
                .filter(|path| path.exists());
            let photo = item.kind == "Photo"
                || item
                    .file_name
                    .as_deref()
                    .is_some_and(|name| {
                        [".jpg", ".jpeg", ".png", ".gif", ".webp", ".bmp"]
                            .iter()
                            .any(|ext| name.to_lowercase().ends_with(ext))
                    });
            let mut tile = div()
                .id(SharedString::from(format!(
                    "topic-album-tile-{}",
                    item.message_id
                )))
                .relative()
                .w(px(118.0))
                .h(px(88.0))
                .rounded(px(8.0))
                .overflow_hidden()
                .bg(rgb(theme.panel))
                .cursor_pointer()
                .tooltip(Tooltip::text("Preview"))
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(preview.clone());
                }));
            tile = match (photo, path) {
                (true, Some(path)) => tile.child(
                    img(path)
                        .id(SharedString::from(format!(
                            "topic-album-photo-{}",
                            item.message_id
                        )))
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                ),
                _ => tile.child(
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(20.0))
                        .text_color(rgb(theme.muted))
                        .child(if item.kind == "Video" { "▶" } else { "▦" }),
                ),
            };
            if index == shown - 1 && entry.album.len() > shown {
                tile = tile.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(rgba(0x00000088))
                        .text_size(px(18.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(0xffffff))
                        .child(format!("+{}", entry.album.len() - shown)),
                );
            }
            tiles = tiles.child(tile);
        }
        let preview = TopicPreviewOpened {
            chat: entry.chat.clone(),
            message_ids: ids,
            at: entry.message_id.clone(),
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(tiles)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(theme.muted))
                            .child(format!(
                                "{} {}",
                                entry.album.len(),
                                cx.tr("photos")
                            )),
                    )
                    .child(
                        Button::new(SharedString::from(format!(
                            "topic-album-preview-{}",
                            entry.message_id
                        )))
                        .label(cx.tr("Preview"))
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Ghost)
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(preview.clone());
                        })),
                    ),
            )
    }

    fn entry_matches_filters(&self, entry: &TopicEntry, cx: &Context<Self>) -> bool {
        let kind_ok = match self.filter_kind {
            "Photos" => entry.kind == "Photo" || entry.is_album(),
            "Documents" => entry.kind == "Document",
            "Files" => entry.file_name.is_some() || entry.is_album(),
            "Links" => entry
                .text
                .as_deref()
                .is_some_and(|text| text.contains("http")),
            _ => true,
        };
        let date_ok = self.filter_days.is_none_or(|days| {
            entry.sent_at >= chrono::Local::now().timestamp() - days * 86_400
        }) && (!self.date_filter
            || (self
                .date_from
                .read(cx)
                .day_start_timestamp()
                .is_none_or(|from| entry.sent_at >= from)
                && self
                    .date_to
                    .read(cx)
                    .day_end_timestamp()
                    .is_none_or(|to| entry.sent_at <= to)));
        let sender = self.sender_input.read(cx).text().trim().to_lowercase();
        let sender_ok = sender.is_empty()
            || entry
                .author
                .as_deref()
                .unwrap_or_default()
                .to_lowercase()
                .contains(&sender)
            || entry
                .sender
                .as_deref()
                .unwrap_or_default()
                .to_lowercase()
                .contains(&sender)
            || self
                .titles
                .get(&entry.chat)
                .is_some_and(|title| title.to_lowercase().contains(&sender));
        kind_ok && date_ok && sender_ok
    }

    fn filter_row(&self, theme: Theme, cx: &mut Context<Self>) -> gpui::Div {
        let mut row = div()
            .px_2()
            .pb_1()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1();
        for kind in ["All", "Photos", "Documents", "Files", "Links"] {
            row = row.child(
                Button::new(SharedString::from(format!("topic-filter-{kind}")))
                    .label(cx.tr(kind))
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Ghost)
                    .selected(self.filter_kind == kind)
                    .on_click(cx.listener(move |pane, _, _, cx| {
                        pane.filter_kind = kind;
                        cx.notify();
                    })),
            );
        }
        for (label, days) in [
            ("Any date", None),
            ("Today", Some(1)),
            ("7 days", Some(7)),
            ("30 days", Some(30)),
        ] {
            row = row.child(
                Button::new(SharedString::from(format!("topic-filter-date-{label}")))
                    .label(cx.tr(label))
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Ghost)
                    .selected(self.filter_days == days)
                    .on_click(cx.listener(move |pane, _, _, cx| {
                        pane.filter_days = days;
                        cx.notify();
                    })),
            );
        }
        let _ = theme;
        row.child(div().w(px(130.0)).child(self.sender_input.clone()))
            .child(self.date_filter_row(cx))
    }

    /// Builds the summary text (selected items, else all) and
    /// asks the app to pick chats for it (fix489).
    fn share_summary(&mut self, cx: &mut Context<Self>) {
        let Some(topic) = self.book.read(cx).open_topic().and_then(|id| {
            self.book
                .read(cx)
                .topics()
                .iter()
                .find(|topic| topic.id == id)
                .cloned()
        }) else {
            return;
        };
        let mut entries = self.book.read(cx).entries(topic.id);
        if self.selecting && !self.selected.is_empty() {
            entries.retain(|entry| {
                self.selected
                    .contains(&(entry.chat.clone(), entry.message_id.clone()))
            });
        }
        let mut text = format!("Wallet: {} ({} item(s))", topic.name, entries.len());
        for entry in &entries {
            text.push_str(&format!(
                "\n\n{} | {} | {}",
                export_sender(entry, &self.titles),
                export_chat(entry, &self.titles),
                stamp(entry.sent_at)
            ));
            if let Some(body) = entry.text.as_deref().filter(|t| !t.trim().is_empty()) {
                text.push_str(&format!("\n{body}"));
            } else if entry.is_album() {
                text.push_str(&format!("\nAlbum: {} photos", entry.album.len()));
            } else if let Some(name) = &entry.file_name {
                text.push_str(&format!("\nFile: {name}"));
            }
            if let Some(note) = &entry.topic_note {
                text.push_str(&format!("\nNote: {note}"));
            }
            if let Some(note) = &entry.local_note {
                text.push_str(&format!("\nNote: {note}"));
            }
        }
        cx.emit(TopicSummaryShare { text });
    }

    /// The share finished: say how it went in the export row.
    pub fn share_done(&mut self, sent: usize, failed: usize, cx: &mut Context<Self>) {
        self.exporting = true;
        self.export_note = Some(if failed == 0 {
            format!("{} ({sent})", cx.tr("Summary shared"))
        } else {
            format!("{}: {sent}, {}: {failed}", cx.tr("Sent"), cx.tr("Failed"))
        });
        cx.notify();
    }

    fn date_filter_row(&self, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(
                Button::new("topic-date-filter")
                    .label(cx.tr("Date filter"))
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Ghost)
                    .selected(self.date_filter)
                    .on_click(cx.listener(|pane, _, _, cx| {
                        pane.date_filter = !pane.date_filter;
                        cx.notify();
                    })),
            )
            .when(self.date_filter, |row| {
                row.child(
                    div()
                        .text_size(px(12.5))
                        .child(cx.tr("From")),
                )
                .child(self.date_from.clone())
                .child(div().text_size(px(12.5)).child(cx.tr("To")))
                .child(self.date_to.clone())
            })
    }

    /// Copy/Move selected as a drop list (fix495): one button
    /// opens the other topics under it; pressing a topic does
    /// the copy or move and closes the list. Only one of the
    /// two lists stands open.
    fn topic_drop_list(
        &self,
        topic: &Topic,
        others: &[Topic],
        moving: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let open = self.drop_list == Some(moving);
        let from_id = topic.id;
        let mut list = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(theme.muted))
                            .child(if moving {
                                cx.tr("Move selected to:")
                            } else {
                                cx.tr("Copy selected to:")
                            }),
                    )
                    .child(
                        Button::new(if moving {
                            "topic-move-selected-open"
                        } else {
                            "topic-copy-selected-open"
                        })
                        .label(cx.tr("Choose wallet"))
                        .icon(Icon::ChevronDown)
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Secondary)
                        .selected(open)
                        .on_click(cx.listener(move |pane, _, _, cx| {
                            pane.drop_list = (pane.drop_list != Some(moving)).then_some(moving);
                            cx.notify();
                        })),
                    ),
            );
        if open {
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .p_1()
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(rgb(theme.line))
                    .bg(rgb(theme.deep))
                    .children(others.iter().map(|other| {
                        let other_id = other.id;
                        div()
                            .id(SharedString::from(format!(
                                "topic-{}-selected-{other_id}",
                                if moving { "move" } else { "copy" }
                            )))
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_2()
                            .py(px(4.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .hover(|row| row.bg(theme.hover))
                            .child(
                                div()
                                    .size(px(8.0))
                                    .flex_none()
                                    .rounded_full()
                                    .bg(rgb(other.color_value())),
                            )
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .text_color(rgb(theme.text))
                                    .child(other.name.clone()),
                            )
                            .on_click(cx.listener(move |pane, _, _, cx| {
                                let marked: Vec<(ChatId, String)> =
                                    pane.selected.iter().cloned().collect();
                                pane.book.update(cx, |book, cx| {
                                    if moving {
                                        book.move_entries(from_id, other_id, &marked, cx);
                                    } else {
                                        book.copy_entries(from_id, other_id, &marked, cx);
                                    }
                                });
                                pane.selected.clear();
                                pane.drop_list = None;
                                cx.notify();
                            }))
                    })),
            );
        }
        list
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
            .filter(|entry| self.entry_matches_filters(entry, cx))
            .collect();
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(theme.panel))
            .child(
                div()
                    .px_2()
                    .pt_2()
                    .pb_1()
                    .flex()
                    .flex_col()
                    .gap_1()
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
                                    .tooltip(cx.tr("Wallet"))
                                    .on_click(cx.listener(|pane, _, _, cx| {
                                        pane.book
                                            .update(cx, |book, cx| book.set_open_topic(None, cx));
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .size(px(10.0))
                                    .flex_none()
                                    .rounded_full()
                                    .bg(rgb(topic.color_value())),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(17.0))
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
                                Button::new("topic-share-summary")
                                    .label(cx.tr("Share"))
                                    .size(ButtonSize::Small)
                                    .variant(ButtonVariant::Secondary)
                                    .on_click(cx.listener(|pane, _, _, cx| {
                                        pane.share_summary(cx);
                                    })),
                            )
                            .child(
                                Button::new("topic-export-toggle")
                                    .label(cx.tr("Export"))
                                    .size(ButtonSize::Small)
                                    .variant(ButtonVariant::Secondary)
                                    .selected(self.exporting)
                                    .on_click(cx.listener(|pane, _, _, cx| {
                                        pane.exporting = !pane.exporting;
                                        cx.notify();
                                    })),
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
                            .px(px(10.0))
                            .h(px(32.0))
                            .flex()
                            .items_center()
                            .gap_2()
                            .rounded(px(10.0))
                            .border_1()
                            .border_color(rgb(theme.line))
                            .bg(rgb(theme.deep))
                            .child(
                                svg()
                                    .path(Icon::Search.path())
                                    .size(px(14.0))
                                    .flex_none()
                                    .text_color(rgb(theme.muted)),
                            )
                            .child(div().flex_1().min_w_0().child(self.search.clone())),
                    ),
            )
            .child(self.filter_row(theme, cx))
            .when(self.exporting, |pane| {
                pane.child(self.export_row(topic, theme, cx))
            })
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
                        .px_2()
                        .pb_1()
                        .flex()
                        .flex_col()
                        .gap_1()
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
                                            pane.drop_list = None;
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
                                    .gap_2()
                                    .child(self.topic_drop_list(topic, &others, false, theme, cx))
                                    .child(self.topic_drop_list(topic, &others, true, theme, cx)),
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
                                                "Remove the selected posts from this wallet? They stay in their chats.",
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
                    .gap_1()
                    .pb_2()
                    .when(entries.is_empty(), |list| {
                        list.child(
                            div()
                                .px_3()
                                .py_2()
                                .text_size(px(13.0))
                                .text_color(rgb(theme.muted))
                                .child(cx.tr(
                                    "Nothing saved here yet. Right-click a bubble and choose Save to wallet.",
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

/// A saved item's note as a yellow notepad box (fix503): no
/// label word, just the note on yellow with dark writing, so it
/// never reads as part of the message itself.
fn note_box(note: &str, query: &str, theme: Theme) -> gpui::Div {
    div()
        .flex_1()
        .min_w_0()
        .px(px(8.0))
        .py(px(5.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(rgb(0xd9_a4_41))
        .bg(rgb(0xf6_d8_60))
        .child(highlighted_note(note, query, theme))
}

/// A note's words, the ones the search asked for lit (fix494):
/// searching a note word shows exactly where it matched, on the
/// topic card as in the main search's Note snippet.
fn highlighted_note(note: &str, query: &str, theme: Theme) -> gpui::Div {
    let wanted: Vec<&str> = query.split_whitespace().collect();
    let mut row = div().flex_1().min_w_0().flex().flex_wrap().gap(px(1.0));
    for word in note.split_whitespace() {
        let plain = word
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase();
        let lit = wanted
            .iter()
            .any(|want| !want.is_empty() && plain.contains(want));
        row = row.child(
            div()
                .px(px(1.0))
                .rounded(px(3.0))
                .text_size(px(12.5))
                .when(lit, |word| {
                    word.bg(rgb(theme.accent))
                        .text_color(rgb(theme.accent_ink))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                })
                .when(!lit, |word| word.text_color(rgb(0x3a_2f_10)))
                .child(word.to_owned()),
        );
    }
    row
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
                        .child(cx.tr("Pick a wallet on the left to see its saved messages.")),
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
                (self.show_archived || !topic.archived || !query.is_empty())
                    && (query.is_empty()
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
                    }))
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
                    .px_2()
                    .pt_2()
                    .pb_1()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_size(px(17.0))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(theme.text))
                            .child(cx.tr("Wallet")),
                    )
                    // Search stands at the top, over the topics.
                    .child(
                        div()
                            .px(px(10.0))
                            .h(px(32.0))
                            .flex()
                            .items_center()
                            .gap_2()
                            .rounded(px(10.0))
                            .border_1()
                            .border_color(rgb(theme.line))
                            .bg(rgb(theme.deep))
                            .child(
                                svg()
                                    .path(Icon::Search.path())
                                    .size(px(14.0))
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
                                    .label(cx.tr("Add wallet"))
                                    .size(ButtonSize::Small)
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
                    .px_2()
                    .pb_1()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .child(
                        Button::new("wallet-export-main")
                            .label(cx.tr("Export"))
                            .size(ButtonSize::Small)
                            .variant(ButtonVariant::Secondary)
                            .selected(self.main_exporting)
                            .on_click(cx.listener(|pane, _, _, cx| {
                                pane.main_exporting = !pane.main_exporting;
                                cx.notify();
                            })),
                    )
                    .when(self.main_exporting, |row| {
                        let mut row = row;
                        for (label, format) in [
                            ("PDF", TopicExport::Pdf),
                            ("Excel", TopicExport::Excel),
                            ("JSON", TopicExport::Json),
                            ("ZIP with files", TopicExport::ZipFiles),
                        ] {
                            row = row.child(
                                Button::new(SharedString::from(format!(
                                    "wallet-export-{label}"
                                )))
                                .label(cx.tr(label))
                                .size(ButtonSize::Small)
                                .variant(ButtonVariant::Ghost)
                                .on_click(cx.listener(move |pane, _, _, cx| {
                                    pane.run_wallet_export(format, cx);
                                })),
                            );
                        }
                        row
                    })
                    .when_some(self.export_note.clone(), |row, note| {
                        row.child(
                            div()
                                .w_full()
                                .text_size(px(12.5))
                                .text_color(rgb(theme.muted))
                                .child(note),
                        )
                    }),
            )
            .child(
                div().px_2().pb_1().child(
                    Button::new("topics-show-archived")
                        .label(cx.tr("Show archived"))
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Ghost)
                        .selected(self.show_archived)
                        .on_click(cx.listener(|pane, _, _, cx| {
                            pane.show_archived = !pane.show_archived;
                            cx.notify();
                        })),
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
                    .pb_2()
                    .when(topics.is_empty(), |list| {
                        list.child(
                            div()
                                .px_3()
                                .py_2()
                                .text_size(px(13.0))
                                .text_color(rgb(theme.muted))
                                .child(cx.tr(
                                    "No wallets yet. Add one, then save messages to it from a bubble's right-click menu.",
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

    #[test]
    fn album_rows_fold_into_one_item() {
        let photo = |id: &str, sent_at: i64, text: Option<&str>| TopicEntry {
            topic_id: 1,
            chat: ChatId::new("1@s.whatsapp.net"),
            message_id: id.to_owned(),
            sent_at,
            from_me: false,
            sender: Some("1@s.whatsapp.net".to_owned()),
            author: None,
            kind: "Photo".to_owned(),
            text: text.map(str::to_owned),
            local_note: None,
        separate: false,
            topic_note: None,
            remind_at: None,
            deleted: false,
            file_name: Some(format!("{id}.jpg")),
            file_path: None,
            album: Vec::new(),
        };
        // Newest first, as entries() reads them: a marked album
        // of three and an older unmarked run of two.
        let rows = vec![
            (photo("C", 130, Some("caption")), Some("A".to_owned())),
            (photo("B", 120, None), Some("A".to_owned())),
            (photo("A", 110, None), Some("A".to_owned())),
            (photo("Y", 60, None), None),
            (photo("X", 50, None), None),
        ];
        let entries = fold_albums(rows);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].message_id, "A");
        assert_eq!(entries[0].album.len(), 3);
        assert_eq!(entries[0].text.as_deref(), Some("caption"));
        assert_eq!(entries[0].message_ids(), vec!["A", "B", "C"]);
        assert_eq!(entries[1].album.len(), 2);
    }
}

// ---- Topic export (fix483) -------------------------------------------
// PDF, Excel, JSON, or a ZIP holding the JSON beside the actual
// files. Every format carries the sender, chat, date, text, the
// message's local note and the note on the topic item (fix482).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TopicExport {
    Pdf,
    Excel,
    Json,
    ZipFiles,
}

fn export_sender(entry: &TopicEntry, titles: &std::collections::HashMap<ChatId, SharedString>) -> String {
    if entry.from_me {
        "You".to_owned()
    } else if let Some(author) = &entry.author {
        author.clone()
    } else if let Some(sender) = &entry.sender {
        sender.split('@').next().unwrap_or(sender).to_owned()
    } else {
        titles
            .get(&entry.chat)
            .map_or_else(|| entry.chat.as_str().to_owned(), |t| t.to_string())
    }
}

fn export_chat(entry: &TopicEntry, titles: &std::collections::HashMap<ChatId, SharedString>) -> String {
    titles
        .get(&entry.chat)
        .map_or_else(|| entry.chat.as_str().to_owned(), |t| t.to_string())
}

fn json_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if (ch as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out
}

fn json_string(value: Option<&str>) -> String {
    value.map_or_else(|| "null".to_owned(), |v| format!("\"{}\"", json_escape(v)))
}

fn topic_json(
    topic: &Topic,
    entries: &[TopicEntry],
    titles: &std::collections::HashMap<ChatId, SharedString>,
) -> String {
    let mut out = format!(
        "{{\n  \"topic\": {},\n  \"color\": {},\n  \"count\": {},\n  \"items\": [",
        json_string(Some(&topic.name)),
        json_string(Some(&topic.color)),
        entries.len()
    );
    for (index, entry) in entries.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            "\n    {{\"sender\": {}, \"chat\": {}, \"chat_id\": {}, \"date\": {}, \
             \"sent_at\": {}, \"kind\": {}, \"text\": {}, \"local_note\": {}, \
                          \"topic_note\": {}, \"file_name\": {}, \"message_id\": {}, \
             \"album_count\": {}, \"album_files\": [{}]}}",
            json_string(Some(&export_sender(entry, titles))),
            json_string(Some(&export_chat(entry, titles))),
            json_string(Some(entry.chat.as_str())),
            json_string(Some(&stamp(entry.sent_at))),
            entry.sent_at,
            json_string(Some(&entry.kind)),
            json_string(entry.text.as_deref()),
            json_string(entry.local_note.as_deref()),
            json_string(entry.topic_note.as_deref()),
            json_string(entry.file_name.as_deref()),
            json_string(Some(&entry.message_id)),
            entry.album.len(),
            entry
                .album
                .iter()
                .map(|item| json_string(item.file_name.as_deref()))
                .collect::<Vec<_>>()
                .join(", "),
        ));
    }
    out.push_str("\n  ]\n}\n");
    out
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn topic_xlsx(
    topic: &Topic,
    entries: &[TopicEntry],
    titles: &std::collections::HashMap<ChatId, SharedString>,
) -> std::io::Result<Vec<u8>> {
    let headers = [
        "Wallet", "Sender", "Chat", "Date", "Kind", "Text", "Local note", "Note",
        "File name",
    ];
    let mut rows = String::new();
    let mut row_xml = |number: usize, cells: &[String]| {
        rows.push_str(&format!("<row r=\"{number}\">"));
        for (index, cell) in cells.iter().enumerate() {
            let column = (b'A' + u8::try_from(index).unwrap_or(0)) as char;
            rows.push_str(&format!(
                "<c r=\"{column}{number}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>",
                xml_escape(cell)
            ));
        }
        rows.push_str("</row>");
    };
    row_xml(
        1,
        &headers.iter().map(|h| (*h).to_owned()).collect::<Vec<_>>(),
    );
    for (index, entry) in entries.iter().enumerate() {
        row_xml(
            index + 2,
            &[
                topic.name.clone(),
                export_sender(entry, titles),
                export_chat(entry, titles),
                stamp(entry.sent_at),
                entry.kind.clone(),
                entry.text.clone().unwrap_or_default(),
                entry.local_note.clone().unwrap_or_default(),
                entry.topic_note.clone().unwrap_or_default(),
                if entry.is_album() {
                    entry
                        .album
                        .iter()
                        .filter_map(|item| item.file_name.clone())
                        .collect::<Vec<_>>()
                        .join(", ")
                } else {
                    entry.file_name.clone().unwrap_or_default()
                },
            ],
        );
    }
    let sheet = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\
         <sheetData>{rows}</sheetData></worksheet>"
    );
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let parts: [(&str, &str); 4] = [
        (
            "[Content_Types].xml",
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
             <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
             <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
             <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
             <Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>\
             <Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/></Types>",
        ),
        (
            "_rels/.rels",
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
             <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
             <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>",
        ),
        (
            "xl/workbook.xml",
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
             <workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" \
             xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\
             <sheets><sheet name=\"Wallet\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>",
        ),
        (
            "xl/_rels/workbook.xml.rels",
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
             <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
             <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/></Relationships>",
        ),
    ];
    use std::io::Write as _;
    for (name, body) in parts {
        zip.start_file(name, options)?;
        zip.write_all(body.as_bytes())?;
    }
    zip.start_file("xl/worksheets/sheet1.xml", options)?;
    zip.write_all(sheet.as_bytes())?;
    Ok(zip.finish()?.into_inner())
}

fn topic_pdf(
    topic: &Topic,
    entries: &[TopicEntry],
    titles: &std::collections::HashMap<ChatId, SharedString>,
) -> Vec<u8> {
    let mut lines = vec![
        format!("Wallet: {}", topic.name),
        format!("{} item(s)", entries.len()),
        String::new(),
    ];
    for entry in entries {
        lines.push(format!(
            "{} | {} | {}",
            export_sender(entry, titles),
            export_chat(entry, titles),
            stamp(entry.sent_at)
        ));
        if let Some(text) = entry.text.as_deref().filter(|t| !t.trim().is_empty()) {
            lines.extend(wrap_line(text, 95));
        } else {
            lines.push(format!("[{}]", entry.kind));
        }
        if entry.is_album() {
            lines.push(format!("Album: {} photos", entry.album.len()));
            for item in &entry.album {
                if let Some(name) = &item.file_name {
                    lines.push(format!("File: {name}"));
                }
            }
        } else if let Some(name) = &entry.file_name {
            lines.push(format!("File: {name}"));
        }
        if let Some(note) = &entry.local_note {
            lines.push(format!("Note: {note}"));
        }
        if let Some(note) = &entry.topic_note {
            lines.push(format!("Note: {note}"));
        }
        lines.push(String::new());
    }
    // A plain text PDF: base Helvetica, one Tj per line. Letters
    // outside Latin-1 stand as '?'; JSON/Excel keep every letter.
    let pages: Vec<&[String]> = lines.chunks(45).collect();
    let page_count = pages.len().max(1);
    let mut objects: Vec<Vec<u8>> = Vec::new();
    objects.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
    let kids: Vec<String> = (0..page_count)
        .map(|index| format!("{} 0 R", 3 + index * 2))
        .collect();
    objects.push(
        format!(
            "<< /Type /Pages /Kids [{}] /Count {page_count} >>",
            kids.join(" ")
        )
        .into_bytes(),
    );
    for page in &pages {
        let content_id = objects.len() + 2;
        objects.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] \
                 /Resources << /Font << /F1 << /Type /Font /Subtype /Type1 \
                 /BaseFont /Helvetica >> >> >> /Contents {content_id} 0 R >>"
            )
            .into_bytes(),
        );
        let mut stream = String::from("BT /F1 11 Tf 40 800 Td 14 TL\n");
        for line in *page {
            let escaped: String = line
                .chars()
                .map(|ch| {
                    if (ch as u32) < 0x100 && !ch.is_control() {
                        ch
                    } else {
                        '?'
                    }
                })
                .collect::<String>()
                .replace('\\', "\\\\")
                .replace('(', "\\(")
                .replace(')', "\\)");
            stream.push_str(&format!("({escaped}) Tj T*\n"));
        }
        stream.push_str("ET");
        objects.push(
            format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len()).into_bytes(),
        );
    }
    if pages.is_empty() {
        objects.push(b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] >>".to_vec());
    }
    let mut pdf = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
        pdf.extend_from_slice(object);
        pdf.extend_from_slice(b"\nendobj\n");
    }
    let xref = pdf.len();
    pdf.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
    );
    for offset in offsets {
        pdf.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    pdf
}

fn wrap_line(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for part in text.lines() {
        let mut line = String::new();
        for word in part.split_whitespace() {
            if !line.is_empty() && line.chars().count() + 1 + word.chars().count() > width {
                lines.push(std::mem::take(&mut line));
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
        lines.push(line);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

fn safe_file_stem(name: &str) -> String {
    let stem: String = name
        .chars()
        .map(|ch| {
            if ch.is_alphanumeric() || matches!(ch, '-' | '_' | ' ') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let stem = stem.trim().to_owned();
    if stem.is_empty() {
        "topic".to_owned()
    } else {
        stem
    }
}

fn write_topic_export(
    topic: &Topic,
    entries: &[TopicEntry],
    titles: &std::collections::HashMap<ChatId, SharedString>,
    format: TopicExport,
    into: &Path,
) -> std::io::Result<PathBuf> {
    use std::io::Write as _;
    let stem = safe_file_stem(&topic.name);
    let extension = match format {
        TopicExport::Pdf => "pdf",
        TopicExport::Excel => "xlsx",
        TopicExport::Json => "json",
        TopicExport::ZipFiles => "zip",
    };
    let mut path = into.join(format!("{stem}.{extension}"));
    let mut number = 2;
    while path.exists() {
        path = into.join(format!("{stem} ({number}).{extension}"));
        number += 1;
    }
    let bytes = match format {
        TopicExport::Pdf => topic_pdf(topic, entries, titles),
        TopicExport::Excel => topic_xlsx(topic, entries, titles)?,
        TopicExport::Json => topic_json(topic, entries, titles).into_bytes(),
        TopicExport::ZipFiles => {
            let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            zip.start_file(format!("{stem}.json"), options)?;
            zip.write_all(topic_json(topic, entries, titles).as_bytes())?;
            let mut taken = std::collections::HashSet::new();
            let mut missing = Vec::new();
            // An album exports every photo file (fix508).
            let mut files: Vec<(Option<String>, Option<String>)> = Vec::new();
            for entry in entries {
                if entry.is_album() {
                    files.extend(
                        entry
                            .album
                            .iter()
                            .map(|item| (item.file_name.clone(), item.file_path.clone())),
                    );
                } else {
                    files.push((entry.file_name.clone(), entry.file_path.clone()));
                }
            }
            for (file_name, file_path) in &files {
                let Some(file_path) = file_path
                    .as_deref()
                    .map(Path::new)
                    .filter(|path| path.exists())
                else {
                    if let Some(name) = file_name {
                        missing.push(name.clone());
                    }
                    continue;
                };
                let name = file_name
                    .clone()
                    .or_else(|| {
                        file_path
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                    })
                    .unwrap_or_else(|| "file".to_owned());
                let mut unique = name.clone();
                let mut copy = 2;
                while !taken.insert(unique.clone()) {
                    unique = format!("{copy}-{name}");
                    copy += 1;
                }
                zip.start_file(format!("files/{unique}"), options)?;
                zip.write_all(&std::fs::read(file_path)?)?;
            }
            if !missing.is_empty() {
                zip.start_file("missing-files.txt", options)?;
                zip.write_all(
                    format!(
                        "Not downloaded yet, so not in this ZIP:\n{}\n",
                        missing.join("\n")
                    )
                    .as_bytes(),
                )?;
            }
            zip.finish()?.into_inner()
        }
    };
    std::fs::write(&path, bytes)?;
    Ok(path)
}

#[cfg(test)]
mod export_tests {
    use super::*;

    #[test]
    fn export_writes_every_format_with_notes() {
        let dir = std::env::temp_dir().join(format!("yaya-topic-export-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("pole.jpg");
        std::fs::write(&file, b"jpeg").unwrap();
        let topic = Topic {
            id: 1,
            name: "Sites".to_owned(),
            color: "blue".to_owned(),
            count: 1,
            last_received: Some(100),
            created_at: 1,
            archived: false,
            pinned: false,
        };
        let entry = TopicEntry {
            topic_id: 1,
            chat: ChatId::new("1@s.whatsapp.net"),
            message_id: "A".to_owned(),
            sent_at: 100,
            from_me: false,
            sender: None,
            author: Some("Ann".to_owned()),
            kind: "Photo".to_owned(),
            text: Some("pole".to_owned()),
            local_note: Some("checked".to_owned()),
            topic_note: Some("replace".to_owned()),
            remind_at: None,
            deleted: false,
            file_name: Some("pole.jpg".to_owned()),
            file_path: Some(file.to_string_lossy().into_owned()),
            album: Vec::new(),
        };
        let titles = std::collections::HashMap::new();
        for format in [
            TopicExport::Pdf,
            TopicExport::Excel,
            TopicExport::Json,
            TopicExport::ZipFiles,
        ] {
            let path =
                write_topic_export(&topic, std::slice::from_ref(&entry), &titles, format, &dir)
                    .unwrap();
            assert!(path.exists() && std::fs::metadata(&path).unwrap().len() > 50);
            if format == TopicExport::Json {
                let json = std::fs::read_to_string(&path).unwrap();
                assert!(json.contains("\"topic_note\": \"replace\""));
                assert!(json.contains("\"local_note\": \"checked\""));
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}


/// The reminder times offered on a topic item (fix484), as on a
/// message: in an hour, tonight at eight, tomorrow at nine.
fn reminder_choices() -> Vec<(&'static str, i64)> {
    use chrono::{Duration, NaiveTime, TimeZone as _};
    let now = chrono::Local::now();
    let at = |day: chrono::DateTime<chrono::Local>, hour: u32| {
        NaiveTime::from_hms_opt(hour, 0, 0)
            .and_then(|time| {
                chrono::Local
                    .from_local_datetime(&day.date_naive().and_time(time))
                    .earliest()
            })
            .map(|time| time.timestamp())
    };
    let mut choices = vec![("In 1 hour", (now + Duration::hours(1)).timestamp())];
    if let Some(tonight) = at(now, 20).filter(|tonight| *tonight - now.timestamp() > 3600) {
        choices.push(("Tonight at 20:00", tonight));
    }
    if let Some(tomorrow) = at(now + Duration::days(1), 9) {
        choices.push(("Tomorrow at 09:00", tomorrow));
    }
    choices
}

/// A typed future date/time: `2026-12-31 09:00` or `31/12/2026 09:00`.
fn parse_reminder_time(typed: &str) -> Option<i64> {
    use chrono::TimeZone as _;
    let naive = ["%Y-%m-%d %H:%M", "%d/%m/%Y %H:%M", "%Y-%m-%d %H:%M:%S"]
        .into_iter()
        .find_map(|format| chrono::NaiveDateTime::parse_from_str(typed, format).ok())?;
    let at = chrono::Local
        .from_local_datetime(&naive)
        .earliest()?
        .timestamp();
    (at > chrono::Local::now().timestamp()).then_some(at)
}
