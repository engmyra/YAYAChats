//! Tasks on disk in `tasks.db`, one store per account.

use std::path::Path;

use natizap_protocol::ChatId;
use rusqlite::{Connection, params};

use crate::book::{ChecklistItem, NewTask, Priority, Status, Task};

const MIGRATIONS: &[&str] = &["CREATE TABLE tasks (
        id INTEGER PRIMARY KEY,
        title TEXT NOT NULL,
        assignee TEXT NOT NULL DEFAULT '',
        due_at INTEGER,
        priority INTEGER NOT NULL DEFAULT 1,
        status INTEGER NOT NULL DEFAULT 0,
        chat TEXT,
        message_id TEXT,
        checklist TEXT NOT NULL DEFAULT '',
        created_at INTEGER NOT NULL,
        reminded INTEGER NOT NULL DEFAULT 0
    );
    CREATE INDEX tasks_by_due ON tasks (status, due_at);"];

pub(crate) struct Store {
    connection: Connection,
}

impl Store {
    pub(crate) fn open(path: &Path) -> rusqlite::Result<Self> {
        Self::init(Connection::open(path)?)
    }

    pub(crate) fn in_memory() -> rusqlite::Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(connection: Connection) -> rusqlite::Result<Self> {
        let version: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        let applied = usize::try_from(version).unwrap_or(0);
        for (from, migration) in MIGRATIONS.iter().enumerate().skip(applied) {
            connection.execute_batch(&format!(
                "BEGIN; {migration} PRAGMA user_version = {}; COMMIT;",
                from + 1
            ))?;
        }
        connection.pragma_update(None, "journal_mode", "WAL")?;
        Ok(Self { connection })
    }

    pub(crate) fn all(&self) -> rusqlite::Result<Vec<Task>> {
        self.connection
            .prepare(
                "SELECT id, title, assignee, due_at, priority, status, chat,
                        message_id, checklist, created_at, reminded
                 FROM tasks
                 ORDER BY status, due_at IS NULL, due_at, priority DESC, id DESC",
            )?
            .query_map([], |row| {
                Ok(Task {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    assignee: row.get(2)?,
                    due_at: row.get(3)?,
                    priority: Priority::from_number(row.get(4)?),
                    status: Status::from_number(row.get(5)?),
                    chat: row
                        .get::<_, Option<String>>(6)?
                        .map(|chat| ChatId::new(&chat)),
                    message_id: row.get(7)?,
                    checklist: decode_checklist(&row.get::<_, String>(8)?),
                    created_at: row.get(9)?,
                    reminded: row.get::<_, i64>(10)? != 0,
                })
            })?
            .collect()
    }

    pub(crate) fn add(&self, task: &NewTask, created_at: i64) -> rusqlite::Result<i64> {
        self.connection.execute(
            "INSERT INTO tasks
                (title, assignee, due_at, priority, status, chat, message_id, checklist, created_at)
             VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6, ?7, ?8)",
            params![
                task.title,
                task.assignee,
                task.due_at,
                task.priority.number(),
                task.chat.as_ref().map(ChatId::as_str),
                task.message_id,
                encode_checklist(&task.checklist),
                created_at,
            ],
        )?;
        Ok(self.connection.last_insert_rowid())
    }

    pub(crate) fn save(&self, task: &Task) -> rusqlite::Result<()> {
        self.connection.execute(
            "UPDATE tasks SET title = ?2, assignee = ?3, due_at = ?4, priority = ?5,
                    status = ?6, checklist = ?7, reminded = ?8
             WHERE id = ?1",
            params![
                task.id,
                task.title,
                task.assignee,
                task.due_at,
                task.priority.number(),
                task.status.number(),
                encode_checklist(&task.checklist),
                i64::from(task.reminded),
            ],
        )?;
        Ok(())
    }

    pub(crate) fn remove(&self, id: i64) -> rusqlite::Result<()> {
        self.connection
            .execute("DELETE FROM tasks WHERE id = ?1", params![id])?;
        Ok(())
    }
}

/// One checklist line per row of text: `1` or `0`, a tab, then the words.
/// Tabs and new lines in the words become spaces, so a line never splits.
fn encode_checklist(items: &[ChecklistItem]) -> String {
    items
        .iter()
        .map(|item| {
            format!(
                "{}\t{}",
                i64::from(item.done),
                item.text.replace(['\t', '\n', '\r'], " ")
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn decode_checklist(text: &str) -> Vec<ChecklistItem> {
    text.lines()
        .filter_map(|line| {
            let (done, words) = line.split_once('\t')?;
            (!words.trim().is_empty()).then(|| ChecklistItem {
                text: words.to_owned(),
                done: done == "1",
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_migration_runs() {
        let store = Store::in_memory().expect("in-memory store");
        assert!(store.all().expect("tasks").is_empty());
    }

    #[test]
    fn a_task_round_trips() {
        let store = Store::in_memory().expect("in-memory store");
        let id = store
            .add(
                &NewTask {
                    title: "Send the quote".into(),
                    assignee: "Henry".into(),
                    due_at: Some(1_800_000_000),
                    priority: Priority::High,
                    chat: Some(ChatId::new("260900000000@s.whatsapp.net")),
                    message_id: Some("ABC".into()),
                    checklist: vec![
                        ChecklistItem {
                            text: "Prices".into(),
                            done: true,
                        },
                        ChecklistItem {
                            text: "Send\tit".into(),
                            done: false,
                        },
                    ],
                },
                42,
            )
            .expect("add");
        let tasks = store.all().expect("tasks");
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].id, id);
        assert_eq!(tasks[0].priority, Priority::High);
        assert_eq!(tasks[0].checklist.len(), 2);
        assert!(tasks[0].checklist[0].done);
        assert_eq!(tasks[0].checklist[1].text, "Send it");
    }
}
