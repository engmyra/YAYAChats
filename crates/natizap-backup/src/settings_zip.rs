//! The settings alone in one plain zip, to carry to another computer:
//! the `.conf` files, the user's own themes, and the local chat state
//! that lives in databases (snoozes, per-chat and per-channel download
//! rules, locked and blurred chats, scheduled messages, reminders and
//! quick replies), read out of them as JSON.
//!
//! Never in it, by an allowlist rather than a denylist: the link's keys
//! (`session.db` and every other database), the app lock's password hash
//! (the rest of `lock.conf` — blur and timing — goes, and importing
//! keeps the password already here), and `mcp.conf`, which is a grant
//! to AI agents and stays this computer's own. A zip holding anything
//! outside the allowlist is refused whole.
//!
//! Importing stages the files where a full restore waits
//! (`restore.pending`), so they take their place at the next start,
//! before any store opens; [`apply_state`] then writes the chat state
//! back into the databases. The zip is stored uncompressed, as a chat
//! export's is: settings are small and a zip writer is not worth a
//! dependency. Reading also takes deflated entries, so a zip re-saved
//! by another tool still imports.

use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::BackupError;
use crate::archive::{PENDING, UNPACKING};
use crate::zipfile::{unzip, zip_bytes};

/// The entry marking a zip as a settings export, and saying when and by
/// what it was made.
const MANIFEST: &str = "yayachats-settings.json";
/// Where the chat state waits in a staged restore, beside the files.
pub(crate) const STATE: &str = "yayachats-settings-state.json";
/// The format of the zips this version writes.
const FORMAT: u32 = 1;
/// The settings files an export carries, at the top of the data folder
/// and of each account's folder in it. `lock.conf` goes without its
/// password line; `mcp.conf` and the databases never go.
const CONFS: &[&str] = &[
    "account.conf",
    "autodownload.conf",
    "backup.conf",
    "calls.conf",
    "channels.conf",
    "conversation.conf",
    "focus.conf",
    "crm.conf",
    "focus.conf",
    "labels.conf",
    "layout.conf",
    "lock.conf",
    "notifications.conf",
    "themes.conf",
    "tray.conf",
];

/// What an export holds, for the confirm step and the report after.
#[derive(Debug, Clone, Default)]
pub(crate) struct Summary {
    /// When the zip was made, seconds since the epoch (0 while making).
    pub(crate) created_at: i64,
    pub(crate) files: usize,
    pub(crate) themes: usize,
    pub(crate) chats: usize,
    pub(crate) scheduled: usize,
    pub(crate) reminders: usize,
    /// Topics, their saved items and message notes inside
    /// (fix491), so the status says they are included.
    pub(crate) topics: usize,
    pub(crate) topic_items: usize,
    pub(crate) notes: usize,
}

#[derive(Debug, Serialize, Deserialize)]
struct Manifest {
    app: String,
    format: u32,
    created_at: i64,
    version: String,
}

/// The local chat state read out of the databases, per account folder
/// (`""` for the first account, `accounts/<n>` for the rest).
#[derive(Debug, Default, Serialize, Deserialize)]
struct State {
    accounts: Vec<AccountState>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct AccountState {
    dir: String,
    chats: Vec<ChatState>,
    scheduled: Vec<Scheduled>,
    reminders: Vec<Reminder>,
    quick_replies: Vec<(String, String)>,
    channels: Vec<(String, String)>,
    /// Local notes beside messages (fix471); absent in older zips.
    #[serde(default)]
    message_notes: Vec<MessageNote>,
    /// Topics and their saved messages (fix471).
    #[serde(default)]
    topics: Vec<TopicState>,
    #[serde(default)]
    topic_messages: Vec<TopicMessageState>,
}

#[derive(Debug, Serialize, Deserialize)]
struct MessageNote {
    chat: String,
    message_id: String,
    note: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct TopicState {
    id: i64,
    name: String,
    color: String,
    created_at: i64,
    #[serde(default)]
    archived: bool,
    /// Pinned to the top of the wallet list (fix509).
    #[serde(default)]
    pinned: bool,
}

#[derive(Debug, Serialize, Deserialize)]
struct TopicMessageState {
    topic_id: i64,
    chat: String,
    message_id: String,
    saved_at: i64,
    /// The note on this saved item (fix482); absent in older zips.
    #[serde(default)]
    note: Option<String>,
    /// When this item's reminder rings (fix484).
    #[serde(default)]
    remind_at: Option<i64>,
    /// The album this photo belongs to in the wallet
    /// (fix508): the album head's message id.
    #[serde(default)]
    album_group: Option<String>,
}

/// One chat's local-only marks.
#[derive(Debug, Serialize, Deserialize)]
struct ChatState {
    id: String,
    snoozed_until: Option<i64>,
    auto_download: Option<i64>,
    locked: i64,
    blurred: i64,
}

#[derive(Debug, Serialize, Deserialize)]
struct Scheduled {
    id: String,
    chat: String,
    text: String,
    at: i64,
    repeat: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Reminder {
    message_id: String,
    chat: String,
    summary: String,
    at: i64,
    repeat: Option<String>,
}

/// The account folders in `data_dir`: itself first, then `accounts/<n>`.
fn account_dirs(data_dir: &Path) -> Vec<(String, PathBuf)> {
    let mut dirs = vec![(String::new(), data_dir.to_owned())];
    if let Ok(entries) = fs::read_dir(data_dir.join("accounts")) {
        let mut rest: Vec<(String, PathBuf)> = entries
            .filter_map(Result::ok)
            .filter(|entry| entry.path().is_dir())
            .map(|entry| {
                (
                    format!("accounts/{}", entry.file_name().to_string_lossy()),
                    entry.path(),
                )
            })
            .collect();
        rest.sort();
        dirs.extend(rest);
    }
    dirs
}

/// Writes the settings of `data_dir` as one zip at `out`.
pub(crate) fn export(data_dir: &Path, out: &Path) -> Result<Summary, BackupError> {
    let (summary, entries) = collect(data_dir)?;
    let bytes = zip_bytes(&entries).ok_or(BackupError::Damaged)?;
    fs::write(out, bytes).map_err(|error| BackupError::io(out, error))?;
    Ok(summary)
}

/// The settings of `data_dir` as named entries: what the plain zip
/// carries, and what the sealed settings backup packs. Allowlisted
/// only — no databases, no login keys, no lock password, no `mcp.conf`.
pub(crate) fn collect(data_dir: &Path) -> Result<(Summary, Vec<(String, Vec<u8>)>), BackupError> {
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    let mut summary = Summary {
        created_at: crate::keeper::now(),
        ..Summary::default()
    };
    let mut state = State::default();
    for (prefix, dir) in account_dirs(data_dir) {
        let at = |name: &str| {
            if prefix.is_empty() {
                name.to_owned()
            } else {
                format!("{prefix}/{name}")
            }
        };
        for conf in CONFS {
            // Only the first account keeps the shared settings; the rest
            // keep their own beside them, laid out the same.
            let path = dir.join(*conf);
            let Ok(mut bytes) = fs::read(&path) else {
                continue;
            };
            if *conf == "lock.conf" {
                bytes = without_password(&bytes);
            }
            entries.push((at(*conf), bytes));
        }
        if prefix.is_empty() {
            if let Ok(bytes) = fs::read(dir.join("spelling.txt")) {
                entries.push(("spelling.txt".into(), bytes));
            }
            // The user's own themes, one file each.
            if let Ok(themes) = fs::read_dir(dir.join("themes")) {
                for theme in themes.filter_map(Result::ok) {
                    if theme.path().is_file()
                        && let Ok(bytes) = fs::read(theme.path())
                    {
                        summary.themes += 1;
                        entries.push((
                            format!("themes/{}", theme.file_name().to_string_lossy()),
                            bytes,
                        ));
                    }
                }
            }
        }
        let account = read_state(&prefix, &dir);
        summary.chats += account.chats.len();
        summary.scheduled += account.scheduled.len();
        summary.reminders += account.reminders.len();
        summary.topics += account.topics.len();
        summary.topic_items += account.topic_messages.len();
        summary.notes += account.message_notes.len()
            + account
                .topic_messages
                .iter()
                .filter(|item| item.note.is_some())
                .count();
        state.accounts.push(account);
    }
    let manifest = Manifest {
        app: "yayachats-settings".into(),
        format: FORMAT,
        created_at: summary.created_at,
        version: env!("CARGO_PKG_VERSION").into(),
    };
    entries.push((MANIFEST.into(), json(&manifest)?));
    entries.push((STATE.into(), json(&state)?));
    summary.files = entries.len();
    Ok((summary, entries))
}

/// `lock.conf` without its password hash: the blur and timing are
/// settings, the hash is a credential.
fn without_password(bytes: &[u8]) -> Vec<u8> {
    String::from_utf8_lossy(bytes)
        .lines()
        .filter(|line| !line.trim_start().starts_with("password="))
        .map(|line| format!("{line}\n"))
        .collect::<String>()
        .into_bytes()
}

/// An imported `lock.conf`'s bytes with this computer's lock password
/// kept: the blur and timing come from the import, the password never
/// travels.
pub(crate) fn with_this_lock_password(bytes: &[u8], data_dir: &Path) -> Vec<u8> {
    let mut kept = without_password(bytes);
    if let Ok(current) = fs::read_to_string(data_dir.join("lock.conf"))
        && let Some(password) = current
            .lines()
            .find(|line| line.trim_start().starts_with("password="))
    {
        kept.extend_from_slice(format!("{password}\n").as_bytes());
    }
    kept
}

fn json<T: Serialize>(value: &T) -> Result<Vec<u8>, BackupError> {
    serde_json::to_vec_pretty(value).map_err(|_| BackupError::Damaged)
}

/// One account's local chat state, read from its databases read-only.
/// A database or table that is not there yet reads as empty.
fn read_state(prefix: &str, dir: &Path) -> AccountState {
    let mut account = AccountState {
        dir: prefix.to_owned(),
        ..AccountState::default()
    };
    if let Ok(db) = open_read_only(&dir.join("chats.db"))
        && let Ok(mut statement) = db.prepare(
            "SELECT id, snoozed_until, auto_download, locked, blurred FROM chats \
             WHERE snoozed_until IS NOT NULL OR auto_download IS NOT NULL \
             OR locked != 0 OR blurred != 0",
        )
        && let Ok(rows) = statement.query_map([], |row| {
            Ok(ChatState {
                id: row.get(0)?,
                snoozed_until: row.get(1)?,
                auto_download: row.get(2)?,
                locked: row.get(3)?,
                blurred: row.get(4)?,
            })
        })
    {
        account.chats = rows.filter_map(Result::ok).collect();
    }
    if let Ok(db) = open_read_only(&dir.join("messages.db")) {
        if let Ok(mut statement) = db.prepare("SELECT id, chat, text, at, repeat FROM scheduled")
            && let Ok(rows) = statement.query_map([], |row| {
                Ok(Scheduled {
                    id: row.get(0)?,
                    chat: row.get(1)?,
                    text: row.get(2)?,
                    at: row.get(3)?,
                    repeat: row.get(4)?,
                })
            })
        {
            account.scheduled = rows.filter_map(Result::ok).collect();
        }
        if let Ok(mut statement) =
            db.prepare("SELECT message_id, chat, summary, at, repeat FROM reminders")
            && let Ok(rows) = statement.query_map([], |row| {
                Ok(Reminder {
                    message_id: row.get(0)?,
                    chat: row.get(1)?,
                    summary: row.get(2)?,
                    at: row.get(3)?,
                    repeat: row.get(4)?,
                })
            })
        {
            account.reminders = rows.filter_map(Result::ok).collect();
        }
        account.quick_replies = pairs(&db, "SELECT word, text FROM quick_replies");
        // Local message notes and topics ride too (fix471): the
        // chat/contact notes already travel in crm.conf, these
        // lived only in messages.db and a settings move lost them.
        if let Ok(mut statement) = db.prepare(
            "SELECT chat, id, local_note FROM messages WHERE local_note IS NOT NULL",
        ) && let Ok(rows) = statement.query_map([], |row| {
            Ok(MessageNote {
                chat: row.get(0)?,
                message_id: row.get(1)?,
                note: row.get(2)?,
            })
        }) {
            account.message_notes = rows.filter_map(Result::ok).collect();
        }
        let topics = db
            .prepare("SELECT id, name, color, created_at, archived, pinned FROM topics")
            .and_then(|mut statement| {
                statement
                    .query_map([], |row| {
                        Ok(TopicState {
                            id: row.get(0)?,
                            name: row.get(1)?,
                            color: row.get(2)?,
                            created_at: row.get(3)?,
                            archived: row.get::<_, i64>(4)? != 0,
                            pinned: row.get::<_, i64>(5)? != 0,
                        })
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()
            })
            .or_else(|_| {
                db.prepare("SELECT id, name, color, created_at FROM topics")
                    .and_then(|mut statement| {
                        statement
                            .query_map([], |row| {
                                Ok(TopicState {
                                    id: row.get(0)?,
                                    name: row.get(1)?,
                                    color: row.get(2)?,
                                    created_at: row.get(3)?,
                                    archived: false,
                                    pinned: false,
                                })
                            })?
                            .collect::<rusqlite::Result<Vec<_>>>()
                    })
            });
        if let Ok(rows) = topics {
            account.topics = rows;
        }
        // fix482: item notes ride; a store from before them has
        // no note column, so fall back to the plain list.
        let with_notes = db
            .prepare("SELECT topic_id, chat, message_id, saved_at, note, remind_at, album_group FROM topic_messages")
            .and_then(|mut statement| {
                statement
                    .query_map([], |row| {
                        Ok(TopicMessageState {
                            topic_id: row.get(0)?,
                            chat: row.get(1)?,
                            message_id: row.get(2)?,
                            saved_at: row.get(3)?,
                            note: row.get(4)?,
                            remind_at: row.get(5)?,
                            album_group: row.get(6)?,
                        })
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()
            });
        match with_notes {
            Ok(rows) => account.topic_messages = rows,
            Err(_) => {
                // fix597: a store with item notes but before
                // reminders/albums (fix484/fix508) failed the
                // full query and the plain fallback dropped the
                // notes. Try note-only before plain.
                let note_only = db
                    .prepare(
                        "SELECT topic_id, chat, message_id, saved_at, note FROM topic_messages",
                    )
                    .and_then(|mut statement| {
                        statement
                            .query_map([], |row| {
                                Ok(TopicMessageState {
                                    topic_id: row.get(0)?,
                                    chat: row.get(1)?,
                                    message_id: row.get(2)?,
                                    saved_at: row.get(3)?,
                                    note: row.get(4)?,
                                    remind_at: None,
                                    album_group: None,
                                })
                            })?
                            .collect::<rusqlite::Result<Vec<_>>>()
                    });
                match note_only {
                    Ok(rows) => account.topic_messages = rows,
                    Err(_) => {
                        if let Ok(mut statement) = db.prepare(
                            "SELECT topic_id, chat, message_id, saved_at FROM topic_messages",
                        ) && let Ok(rows) = statement.query_map([], |row| {
                            Ok(TopicMessageState {
                                topic_id: row.get(0)?,
                                chat: row.get(1)?,
                                message_id: row.get(2)?,
                                saved_at: row.get(3)?,
                                note: None,
                                remind_at: None,
                                album_group: None,
                            })
                        }) {
                            account.topic_messages =
                                rows.filter_map(Result::ok).collect();
                        }
                    }
                }
            }
        }
    }
    if let Ok(db) = open_read_only(&dir.join("channels.db")) {
        account.channels = pairs(
            &db,
            "SELECT id, auto_download FROM channels WHERE auto_download IS NOT NULL",
        );
    }
    account
}

fn open_read_only(path: &Path) -> Result<rusqlite::Connection, rusqlite::Error> {
    let connection = rusqlite::Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    if path.file_name().is_some_and(|n| n == "messages.db") {
        crate::archive::apply_key(&connection, path)?;
    }
    Ok(connection)
}

fn pairs(db: &rusqlite::Connection, sql: &str) -> Vec<(String, String)> {
    db.prepare(sql)
        .and_then(|mut statement| {
            statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<Result<Vec<_>, _>>()
        })
        .unwrap_or_default()
}

/// Reads and checks the settings zip at `path`: its manifest, and every
/// entry on the allowlist. Returns what it holds and its entries.
pub(crate) fn inspect(path: &Path) -> Result<(Summary, Vec<(String, Vec<u8>)>), BackupError> {
    let bytes = fs::read(path).map_err(|error| BackupError::io(path, error))?;
    let entries = unzip(&bytes).ok_or(BackupError::NotABackup)?;
    let manifest = entries
        .iter()
        .find(|(name, _)| name == MANIFEST)
        .and_then(|(_, bytes)| serde_json::from_slice::<Manifest>(bytes).ok())
        .filter(|manifest| manifest.app == "yayachats-settings" && manifest.format <= FORMAT)
        .ok_or(BackupError::NotABackup)?;
    if entries.iter().any(|(name, _)| !allowed(name)) {
        return Err(BackupError::NotABackup);
    }
    let state = entries
        .iter()
        .find(|(name, _)| name == STATE)
        .and_then(|(_, bytes)| serde_json::from_slice::<State>(bytes).ok())
        .unwrap_or_default();
    let summary = Summary {
        created_at: manifest.created_at,
        files: entries.len(),
        themes: entries
            .iter()
            .filter(|(name, _)| name.starts_with("themes/"))
            .count(),
        chats: state.accounts.iter().map(|a| a.chats.len()).sum(),
        scheduled: state.accounts.iter().map(|a| a.scheduled.len()).sum(),
        reminders: state.accounts.iter().map(|a| a.reminders.len()).sum(),
        topics: state.accounts.iter().map(|a| a.topics.len()).sum(),
        topic_items: state
            .accounts
            .iter()
            .map(|a| a.topic_messages.len())
            .sum(),
        notes: state
            .accounts
            .iter()
            .map(|a| {
                a.message_notes.len()
                    + a.topic_messages
                        .iter()
                        .filter(|item| item.note.is_some())
                        .count()
            })
            .sum(),
    };
    Ok((summary, entries))
}

/// Whether `name` may ride in a settings zip: the manifest, the state,
/// an allowlisted conf (the first account's or another's), the spelling
/// words, or one of the user's themes. Nothing else, and no way out of
/// the data folder.
pub(crate) fn allowed(name: &str) -> bool {
    if name == MANIFEST || name == STATE || name == "spelling.txt" {
        return true;
    }
    let path = Path::new(name);
    if path
        .components()
        .any(|part| !matches!(part, Component::Normal(_)))
    {
        return false;
    }
    let parts: Vec<&str> = name.split('/').collect();
    match parts.as_slice() {
        [conf] => CONFS.contains(conf),
        ["themes", file] => !file.is_empty(),
        ["accounts", _, conf] => CONFS.contains(conf),
        _ => false,
    }
}

/// Stages checked `entries` where a restore waits for the next start,
/// keeping this computer's app-lock password: an imported `lock.conf`
/// brings the blur and timing, never a password.
pub(crate) fn stage(data_dir: &Path, entries: &[(String, Vec<u8>)]) -> Result<(), BackupError> {
    let unpacking = data_dir.join(UNPACKING);
    let _ = fs::remove_dir_all(&unpacking);
    fs::create_dir_all(&unpacking).map_err(|error| BackupError::io(&unpacking, error))?;
    let staged = (|| {
        for (name, bytes) in entries {
            if name == MANIFEST {
                continue;
            }
            let mut bytes = bytes.clone();
            if name == "lock.conf" {
                bytes = with_this_lock_password(&bytes, data_dir);
            }
            let to = unpacking.join(name);
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent).map_err(|error| BackupError::io(parent, error))?;
            }
            fs::write(&to, bytes).map_err(|error| BackupError::io(&to, error))?;
        }
        // The marker a staged restore carries, as a full backup's does.
        let marker = format!("format=1\ndata_dir={}\n", data_dir.display());
        let marker_at = unpacking.join("natizap-backup");
        fs::write(&marker_at, marker).map_err(|error| BackupError::io(&marker_at, error))
    })();
    if let Err(error) = staged {
        let _ = fs::remove_dir_all(&unpacking);
        return Err(error);
    }
    let pending = data_dir.join(PENDING);
    let _ = fs::remove_dir_all(&pending);
    fs::rename(&unpacking, &pending).map_err(|error| BackupError::io(&pending, error))
}

/// Writes a staged settings import's chat state back into the
/// databases under `data_dir`, once its files are in place. Chats and
/// channels this computer does not have are passed over; scheduled
/// messages, reminders and quick replies are put in by their keys.
pub(crate) fn apply_state(data_dir: &Path) -> Result<bool, BackupError> {
    let at = data_dir.join(STATE);
    let Ok(bytes) = fs::read(&at) else {
        return Ok(false);
    };
    let _ = fs::remove_file(&at);
    let state: State = serde_json::from_slice(&bytes).map_err(|_| BackupError::Damaged)?;
    for account in &state.accounts {
        // The folder came from the zip: keep it inside the data folder.
        if !account.dir.is_empty()
            && !(account.dir.starts_with("accounts/")
                && Path::new(&account.dir)
                    .components()
                    .all(|part| matches!(part, Component::Normal(_))))
        {
            continue;
        }
        let dir = data_dir.join(&account.dir);
        // fix597: open only stores that are there — Connection::open
        // creates an empty database (and apply_key a key file for
        // messages.db), so a settings restore into a fresh folder
        // planted empty stores a light backup never carried.
        if dir.join("chats.db").exists()
            && let Ok(db) = rusqlite::Connection::open(dir.join("chats.db"))
        {
            for chat in &account.chats {
                let _ = db.execute(
                    "UPDATE chats SET snoozed_until = ?1, auto_download = ?2, \
                     locked = ?3, blurred = ?4 WHERE id = ?5",
                    rusqlite::params![
                        chat.snoozed_until,
                        chat.auto_download,
                        chat.locked,
                        chat.blurred,
                        chat.id
                    ],
                );
            }
        }
        if dir.join("messages.db").exists()
            && let Ok(db) = rusqlite::Connection::open(dir.join("messages.db"))
            && crate::archive::apply_key(&db, &dir.join("messages.db")).is_ok()
        {
            for scheduled in &account.scheduled {
                let _ = db.execute(
                    "INSERT OR REPLACE INTO scheduled (id, chat, text, at, repeat) \
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    rusqlite::params![
                        scheduled.id,
                        scheduled.chat,
                        scheduled.text,
                        scheduled.at,
                        scheduled.repeat
                    ],
                );
            }
            for reminder in &account.reminders {
                let _ = db.execute(
                    "INSERT OR REPLACE INTO reminders \
                     (message_id, chat, summary, at, repeat) VALUES (?1, ?2, ?3, ?4, ?5)",
                    rusqlite::params![
                        reminder.message_id,
                        reminder.chat,
                        reminder.summary,
                        reminder.at,
                        reminder.repeat
                    ],
                );
            }
            for note in &account.message_notes {
                let _ = db.execute(
                    "UPDATE messages SET local_note = ?3 WHERE chat = ?1 AND id = ?2",
                    rusqlite::params![note.chat, note.message_id, note.note],
                );
            }
            // Topics by name: an id here may already be another
            // topic's, so a restored topic joins the same-named
            // one or is made, and its messages follow that id.
            let _ = db.execute_batch(
                "CREATE TABLE IF NOT EXISTS topics (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    name TEXT NOT NULL, color TEXT NOT NULL,
                    created_at INTEGER NOT NULL,
                    archived INTEGER NOT NULL DEFAULT 0,
                    pinned INTEGER NOT NULL DEFAULT 0);
                 CREATE TABLE IF NOT EXISTS topic_messages (
                    topic_id INTEGER NOT NULL, chat TEXT NOT NULL,
                    message_id TEXT NOT NULL, saved_at INTEGER NOT NULL,
                    note TEXT, remind_at INTEGER, album_group TEXT,
                    PRIMARY KEY (topic_id, chat, message_id));",
            );
            // An older store's table may lack the note column.
            let _ = db.execute("ALTER TABLE topic_messages ADD COLUMN note TEXT", []);
            let _ = db.execute(
                "ALTER TABLE topic_messages ADD COLUMN remind_at INTEGER",
                [],
            );
            let _ = db.execute(
                "ALTER TABLE topics ADD COLUMN archived INTEGER NOT NULL DEFAULT 0",
                [],
            );
            let _ = db.execute(
                "ALTER TABLE topics ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0",
                [],
            );
            let _ = db.execute(
                "ALTER TABLE topic_messages ADD COLUMN album_group TEXT",
                [],
            );
            let mut restored: std::collections::HashMap<i64, i64> =
                std::collections::HashMap::new();
            for topic in &account.topics {
                let existing: Option<i64> = db
                    .query_row(
                        "SELECT id FROM topics WHERE lower(name) = lower(?1)",
                        [&topic.name],
                        |row| row.get(0),
                    )
                    .ok();
                let id = match existing {
                    Some(id) => {
                        let _ = db.execute(
                            "UPDATE topics SET pinned = ?2 WHERE id = ?1",
                            rusqlite::params![id, i64::from(topic.pinned)],
                        );
                        id
                    }
                    None => {
                        let _ = db.execute(
                            "INSERT INTO topics (name, color, created_at, archived, pinned)
                             VALUES (?1, ?2, ?3, ?4, ?5)",
                            rusqlite::params![
                                topic.name,
                                topic.color,
                                topic.created_at,
                                i64::from(topic.archived),
                                i64::from(topic.pinned)
                            ],
                        );
                        db.last_insert_rowid()
                    }
                };
                restored.insert(topic.id, id);
            }
            for saved in &account.topic_messages {
                if let Some(id) = restored.get(&saved.topic_id) {
                    // fix482: the item note rides; an item already
                    // here takes the zip's note when it has one.
                    let _ = db.execute(
                        "INSERT INTO topic_messages
                            (topic_id, chat, message_id, saved_at, note, remind_at, album_group)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                         ON CONFLICT(topic_id, chat, message_id)
                         DO UPDATE SET note = COALESCE(excluded.note, topic_messages.note),
                            remind_at = COALESCE(excluded.remind_at, topic_messages.remind_at),
                            album_group = COALESCE(excluded.album_group, topic_messages.album_group)",
                        rusqlite::params![
                            id,
                            saved.chat,
                            saved.message_id,
                            saved.saved_at,
                            saved.note,
                            saved.remind_at,
                            saved.album_group
                        ],
                    );
                }
            }
            // A restored topic reminder rings again (fix484):
            // its row goes back into the reminders the clock reads.
            for saved in &account.topic_messages {
                if let Some(at) = saved.remind_at {
                    let summary = saved
                        .note
                        .clone()
                        .unwrap_or_else(|| "Wallet reminder".to_owned());
                    let _ = db.execute(
                        "INSERT OR REPLACE INTO reminders
                            (message_id, chat, summary, at, repeat)
                         VALUES (?1, ?2, ?3, ?4, NULL)",
                        rusqlite::params![saved.message_id, saved.chat, summary, at],
                    );
                }
            }
            for (word, text) in &account.quick_replies {
                let _ = db.execute(
                    "INSERT OR REPLACE INTO quick_replies (word, text) VALUES (?1, ?2)",
                    [word, text],
                );
            }
        }
        if dir.join("channels.db").exists()
            && let Ok(db) = rusqlite::Connection::open(dir.join("channels.db"))
        {
            for (id, rule) in &account.channels {
                let _ = db.execute(
                    "UPDATE channels SET auto_download = ?1 WHERE id = ?2",
                    [rule, id],
                );
            }
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_export_round_trips_without_credentials() -> Result<(), Box<dyn std::error::Error>> {
        let root = std::env::temp_dir().join(format!("natizap-settings-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (old, new) = (root.join("old"), root.join("new"));
        fs::create_dir_all(old.join("themes"))?;
        fs::create_dir_all(&new)?;
        fs::write(old.join("crm.conf"), b"notes")?;
        fs::write(
            old.join("lock.conf"),
            b"after=5\nblur=names\npassword=hash\n",
        )?;
        fs::write(old.join("mcp.conf"), b"agents=yes\n")?;
        fs::write(old.join("session.db"), b"keys")?;
        fs::write(old.join("themes").join("mine.toml"), b"name='Mine'")?;
        let chats = rusqlite::Connection::open(old.join("chats.db"))?;
        chats.execute_batch(
            "CREATE TABLE chats (id TEXT PRIMARY KEY, snoozed_until INTEGER, \
             auto_download INTEGER, locked INTEGER, blurred INTEGER);\
             INSERT INTO chats VALUES ('1@s.whatsapp.net', 99, 0, 1, 0);\
             INSERT INTO chats VALUES ('2@s.whatsapp.net', NULL, NULL, 0, 0);",
        )?;
        drop(chats);
        let messages = rusqlite::Connection::open(old.join("messages.db"))?;
        messages.execute_batch(
            "CREATE TABLE scheduled (id TEXT PRIMARY KEY, chat TEXT, text TEXT, \
             at INTEGER, repeat TEXT);\
             INSERT INTO scheduled VALUES ('s1', '1@s.whatsapp.net', 'hi\nthere', 7, 'daily');\
             CREATE TABLE reminders (message_id TEXT PRIMARY KEY, chat TEXT, \
             summary TEXT, at INTEGER, repeat TEXT);\
             CREATE TABLE quick_replies (word TEXT PRIMARY KEY, text TEXT);\
             CREATE TABLE messages (chat TEXT, id TEXT, local_note TEXT);\
             INSERT INTO messages VALUES ('1@s.whatsapp.net', 'M1', 'site checked');\
             CREATE TABLE topics (id INTEGER PRIMARY KEY, name TEXT, color TEXT, created_at INTEGER);\
             INSERT INTO topics VALUES (7, 'Sites', 'blue', 5);\
             CREATE TABLE topic_messages (topic_id INTEGER, chat TEXT, message_id TEXT, saved_at INTEGER, note TEXT);\
             INSERT INTO topic_messages VALUES (7, '1@s.whatsapp.net', 'M1', 9, 'pole photo');",
        )?;
        drop(messages);

        let zip = root.join("settings.zip");
        let summary = export(&old, &zip)?;
        assert_eq!(
            (summary.chats, summary.scheduled, summary.themes),
            (1, 1, 1)
        );
        let (seen, entries) = inspect(&zip)?;
        assert_eq!(seen.files, summary.files);
        let names: Vec<&str> = entries.iter().map(|(name, _)| name.as_str()).collect();
        assert!(names.contains(&"crm.conf") && names.contains(&"themes/mine.toml"));
        assert!(
            !names
                .iter()
                .any(|name| name.ends_with(".db") || *name == "mcp.conf")
        );
        let lock = entries
            .iter()
            .find(|(name, _)| name == "lock.conf")
            .map(|(_, bytes)| String::from_utf8_lossy(bytes).into_owned())
            .unwrap_or_default();
        assert!(lock.contains("blur=names") && !lock.contains("password"));

        // A zip smuggling a session in is refused whole.
        let mut smuggled = entries.clone();
        smuggled.push(("session.db".into(), b"keys".to_vec()));
        let bad = root.join("bad.zip");
        fs::write(&bad, zip_bytes(&smuggled).ok_or("zip")?)?;
        assert!(matches!(inspect(&bad), Err(BackupError::NotABackup)));

        // Staged, put in place by the restore finisher, state applied;
        // this computer's password survives.
        fs::write(new.join("lock.conf"), b"after=0\nblur=off\npassword=mine\n")?;
        let chats = rusqlite::Connection::open(new.join("chats.db"))?;
        chats.execute_batch(
            "CREATE TABLE chats (id TEXT PRIMARY KEY, snoozed_until INTEGER, \
             auto_download INTEGER, locked INTEGER, blurred INTEGER);\
             INSERT INTO chats VALUES ('1@s.whatsapp.net', NULL, NULL, 0, 0);",
        )?;
        drop(chats);
        let messages = rusqlite::Connection::open(new.join("messages.db"))?;
        messages.execute_batch(
            "CREATE TABLE scheduled (id TEXT PRIMARY KEY, chat TEXT, text TEXT, \
             at INTEGER, repeat TEXT);\
             CREATE TABLE reminders (message_id TEXT PRIMARY KEY, chat TEXT, \
             summary TEXT, at INTEGER, repeat TEXT);\
             CREATE TABLE quick_replies (word TEXT PRIMARY KEY, text TEXT);\
             CREATE TABLE messages (chat TEXT, id TEXT, local_note TEXT);\
             INSERT INTO messages VALUES ('1@s.whatsapp.net', 'M1', NULL);",
        )?;
        drop(messages);
        stage(&new, &entries)?;
        assert!(crate::archive::finish(&new)?);
        assert_eq!(fs::read(new.join("crm.conf"))?, b"notes");
        let lock = fs::read_to_string(new.join("lock.conf"))?;
        assert!(lock.contains("blur=names") && lock.contains("password=mine"));
        let snoozed: Option<i64> = rusqlite::Connection::open(new.join("chats.db"))?.query_row(
            "SELECT snoozed_until FROM chats",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(snoozed, Some(99));
        let text: String = rusqlite::Connection::open(new.join("messages.db"))?.query_row(
            "SELECT text FROM scheduled",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(text, "hi\nthere");
        let restored = rusqlite::Connection::open(new.join("messages.db"))?;
        let note: Option<String> =
            restored.query_row("SELECT local_note FROM messages", [], |row| row.get(0))?;
        assert_eq!(note.as_deref(), Some("site checked"));
        let topic: String = restored.query_row(
            "SELECT topics.name FROM topics \
             JOIN topic_messages ON topic_messages.topic_id = topics.id \
             WHERE topic_messages.message_id = 'M1'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(topic, "Sites");
        let item_note: Option<String> = restored.query_row(
            "SELECT note FROM topic_messages WHERE message_id = 'M1'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(item_note.as_deref(), Some("pole photo"));
        assert!(!new.join(STATE).exists());
        let _ = fs::remove_dir_all(&root);
        Ok(())
    }
}
