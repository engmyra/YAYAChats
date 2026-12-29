//! The calendar on disk in `calendar.db`: its events, and the plans the
//! user already answered, so a suggestion taken or turned down does not
//! come back.

use std::path::Path;

use chrono::{NaiveDate, NaiveTime};
use natizap_protocol::ChatId;
use rusqlite::{Connection, OptionalExtension as _, params};

use crate::When;
use crate::detect::Suggestion;

/// Schema history: `MIGRATIONS[n]` upgrades a store from version `n` to
/// `n + 1`. Stores are migrated, never rebuilt.
const MIGRATIONS: &[&str] = &["CREATE TABLE events (
        id INTEGER PRIMARY KEY,
        title TEXT NOT NULL,
        day TEXT NOT NULL,
        time TEXT,
        chat TEXT,
        people TEXT NOT NULL,
        proposal TEXT
    );
    CREATE INDEX events_by_day ON events (day);
    CREATE TABLE answered (proposal TEXT PRIMARY KEY);
    CREATE TABLE waiting (
        proposal TEXT PRIMARY KEY,
        agreement TEXT NOT NULL,
        chat TEXT NOT NULL,
        title TEXT NOT NULL,
        day TEXT NOT NULL,
        time TEXT,
        people TEXT NOT NULL
    );",
    // fix403: a scheduled call kept on the calendar carries its
    // join link and window, and whether its Join prompt was
    // answered or snoozed, so the prompt rings once.
    "ALTER TABLE events ADD COLUMN call_link TEXT;
     ALTER TABLE events ADD COLUMN call_end INTEGER;
     ALTER TABLE events ADD COLUMN call_video INTEGER NOT NULL DEFAULT 0;
     ALTER TABLE events ADD COLUMN approval_required INTEGER NOT NULL DEFAULT 0;
     ALTER TABLE events ADD COLUMN prompt_done INTEGER NOT NULL DEFAULT 0;
     ALTER TABLE events ADD COLUMN snooze_until INTEGER;"];

const DAY: &str = "%Y-%m-%d";
const TIME: &str = "%H:%M";

/// Something on the calendar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    /// Its key in the store.
    pub id: i64,
    /// What it is.
    pub title: String,
    /// When it happens.
    pub when: When,
    /// The chat it was planned in, if it came from one.
    pub chat: Option<ChatId>,
    /// The people it is with.
    pub people: Vec<ChatId>,
    /// The scheduled call to join, when this event is one (fix403).
    pub call: Option<CallInvite>,
    /// Its Join prompt was answered (joined or dismissed).
    pub prompt_done: bool,
    /// Its Join prompt waits until this Unix time.
    pub snooze_until: Option<i64>,
}

/// A scheduled call kept on the calendar (fix403).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallInvite {
    pub link: String,
    /// When it ends, Unix seconds; the prompt window closes then.
    pub end: Option<i64>,
    pub video: bool,
    pub approval_required: bool,
}

/// An event before it is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewEvent {
    /// What it is.
    pub title: String,
    /// When it happens.
    pub when: When,
    /// The chat it was planned in, if any.
    pub chat: Option<ChatId>,
    /// The people it is with.
    pub people: Vec<ChatId>,
    /// The id of the message proposing it, when it came from a chat.
    pub proposal: Option<String>,
    /// The scheduled call to join, when this event is one (fix403).
    pub call: Option<CallInvite>,
}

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

    /// Keeps `event`, marking the plan it came from answered.
    pub(crate) fn add(&mut self, event: &NewEvent) -> rusqlite::Result<i64> {
        let tx = self.connection.transaction()?;
        tx.execute(
            "INSERT INTO events (title, day, time, chat, people, proposal,
                    call_link, call_end, call_video, approval_required)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                event.title,
                event.when.date.format(DAY).to_string(),
                event.when.time.map(|time| time.format(TIME).to_string()),
                event.chat.as_ref().map(ChatId::as_str),
                join(&event.people),
                event.proposal,
                event.call.as_ref().map(|call| call.link.as_str()),
                event.call.as_ref().and_then(|call| call.end),
                event.call.as_ref().is_some_and(|call| call.video),
                event
                    .call
                    .as_ref()
                    .is_some_and(|call| call.approval_required),
            ],
        )?;
        let id = tx.last_insert_rowid();
        if let Some(proposal) = &event.proposal {
            tx.execute(
                "INSERT OR IGNORE INTO answered VALUES (?1)",
                params![proposal],
            )?;
            tx.execute("DELETE FROM waiting WHERE proposal = ?1", params![proposal])?;
        }
        tx.commit()?;
        Ok(id)
    }

    /// Points event `id` at the addresses it is known by now: its own
    /// chat and the people it is with, after a chat moved address.
    pub(crate) fn set_addresses(
        &self,
        id: i64,
        chat: Option<&ChatId>,
        people: &[ChatId],
    ) -> rusqlite::Result<()> {
        self.connection.execute(
            "UPDATE events SET chat = ?2, people = ?3 WHERE id = ?1",
            params![id, chat.map(ChatId::as_str), join(people)],
        )?;
        Ok(())
    }

    /// Takes event `id` off the calendar.
    pub(crate) fn remove(&self, id: i64) -> rusqlite::Result<()> {
        self.connection
            .execute("DELETE FROM events WHERE id = ?1", params![id])?;
        Ok(())
    }

    /// Remembers the plan proposed in message `proposal` as answered.
    pub(crate) fn answer(&mut self, proposal: &str) -> rusqlite::Result<()> {
        let tx = self.connection.transaction()?;
        tx.execute(
            "INSERT OR IGNORE INTO answered VALUES (?1)",
            params![proposal],
        )?;
        tx.execute("DELETE FROM waiting WHERE proposal = ?1", params![proposal])?;
        tx.commit()
    }

    /// Keeps `suggestion` waiting for the user's answer.
    pub(crate) fn wait(&self, suggestion: &Suggestion) -> rusqlite::Result<()> {
        self.connection.execute(
            "INSERT OR REPLACE INTO waiting VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                suggestion.proposal,
                suggestion.agreement,
                suggestion.chat.as_str(),
                suggestion.title,
                suggestion.when.date.format(DAY).to_string(),
                suggestion
                    .when
                    .time
                    .map(|time| time.format(TIME).to_string()),
                join(&suggestion.people),
            ],
        )?;
        Ok(())
    }

    /// The suggestions waiting for an answer, for days from `from` on;
    /// those for days gone are dropped.
    pub(crate) fn waiting(&self, from: NaiveDate) -> rusqlite::Result<Vec<Suggestion>> {
        let from = from.format(DAY).to_string();
        self.connection
            .execute("DELETE FROM waiting WHERE day < ?1", params![from])?;
        self.connection
            .prepare("SELECT * FROM waiting ORDER BY rowid")?
            .query_map([], |row| {
                Ok(Suggestion {
                    proposal: row.get("proposal")?,
                    agreement: row.get("agreement")?,
                    chat: ChatId::new(&row.get::<_, String>("chat")?),
                    title: row.get("title")?,
                    when: when(&row.get::<_, String>("day")?, row.get("time")?),
                    people: split(&row.get::<_, String>("people")?),
                })
            })?
            .collect()
    }

    /// Whether the plan proposed in message `proposal` was answered.
    pub(crate) fn answered(&self, proposal: &str) -> rusqlite::Result<bool> {
        Ok(self
            .connection
            .query_row(
                "SELECT 1 FROM answered WHERE proposal = ?1",
                params![proposal],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// Marks event `id`'s Join prompt answered for good (fix403).
    pub(crate) fn prompt_done(&self, id: i64) -> rusqlite::Result<()> {
        self.connection.execute(
            "UPDATE events SET prompt_done = 1 WHERE id = ?1",
            params![id],
        )?;
        Ok(())
    }

    /// Holds event `id`'s Join prompt until `until` (fix403).
    pub(crate) fn snooze_prompt(&self, id: i64, until: i64) -> rusqlite::Result<()> {
        self.connection.execute(
            "UPDATE events SET snooze_until = ?2 WHERE id = ?1",
            params![id, until],
        )?;
        Ok(())
    }

    /// The events from `from` on, soonest first.
    pub(crate) fn from(&self, from: NaiveDate) -> rusqlite::Result<Vec<Event>> {
        self.connection
            .prepare(
                "SELECT id, title, day, time, chat, people, call_link, call_end,
                        call_video, approval_required, prompt_done, snooze_until
                 FROM events
                    WHERE day >= ?1 ORDER BY day, time IS NOT NULL, time",
            )?
            .query_map(params![from.format(DAY).to_string()], |row| {
                Ok(Event {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    when: when(&row.get::<_, String>(2)?, row.get(3)?),
                    chat: row
                        .get::<_, Option<String>>(4)?
                        .map(|chat| ChatId::new(&chat)),
                    people: split(&row.get::<_, String>(5)?),
                    call: row.get::<_, Option<String>>(6)?.map(|link| CallInvite {
                        link,
                        end: row.get(7).unwrap_or_default(),
                        video: row.get(8).unwrap_or_default(),
                        approval_required: row.get(9).unwrap_or_default(),
                    }),
                    prompt_done: row.get(10).unwrap_or_default(),
                    snooze_until: row.get(11).unwrap_or_default(),
                })
            })?
            .collect()
    }
}

fn when(day: &str, time: Option<String>) -> When {
    When {
        date: NaiveDate::parse_from_str(day, DAY).unwrap_or_default(),
        time: time.and_then(|time| NaiveTime::parse_from_str(&time, TIME).ok()),
    }
}

fn join(people: &[ChatId]) -> String {
    people
        .iter()
        .map(ChatId::as_str)
        .collect::<Vec<_>>()
        .join("\n")
}

fn split(people: &str) -> Vec<ChatId> {
    people
        .lines()
        .filter(|line| !line.is_empty())
        .map(ChatId::new)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_migration_runs() -> rusqlite::Result<()> {
        // A fresh store applies every migration: a broken one fails
        // here instead of silently dropping the feature to memory.
        let store = Store::in_memory()?;
        let version: i64 = store
            .connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))?;
        assert_eq!(version, MIGRATIONS.len() as i64);
        Ok(())
    }

    fn day(text: &str) -> NaiveDate {
        text.parse().unwrap_or_default()
    }

    fn event(
        title: &str,
        date: &str,
        time: Option<(u32, u32)>,
        proposal: Option<&str>,
    ) -> NewEvent {
        NewEvent {
            title: title.into(),
            when: When {
                date: day(date),
                time: time.and_then(|(hour, minute)| NaiveTime::from_hms_opt(hour, minute, 0)),
            },
            chat: Some(ChatId::new("group@g.us")),
            people: vec![ChatId::new("ana@lid"), ChatId::new("bia@lid")],
            proposal: proposal.map(str::to_owned),
            call: None,
        }
    }

    #[test]
    fn keeps_events_soonest_first_and_the_plans_answered() -> rusqlite::Result<()> {
        let mut store = Store::in_memory()?;
        store.add(&event("Jantar", "2026-12-03", Some((20, 0)), Some("p1")))?;
        store.add(&event("Feriado", "2026-12-03", None, None))?;
        let gone = store.add(&event("Ontem", "2026-11-30", None, None))?;
        store.add(&event("Café", "2026-12-02", Some((9, 30)), None))?;
        store.answer("p2")?;

        let titles: Vec<String> = store
            .from(day("2026-12-01"))?
            .into_iter()
            .map(|event| event.title)
            .collect();
        assert_eq!(titles, ["Café", "Feriado", "Jantar"]);
        assert!(store.answered("p1")? && store.answered("p2")? && !store.answered("p3")?);

        let waiting = Suggestion {
            chat: ChatId::new("group@g.us"),
            title: "Cinema".into(),
            when: event("", "2026-12-05", Some((19, 0)), None).when,
            people: vec![ChatId::new("ana@lid")],
            proposal: "p4".into(),
            agreement: "a4".into(),
        };
        store.wait(&waiting)?;
        assert_eq!(
            store.waiting(day("2026-12-01"))?,
            std::slice::from_ref(&waiting)
        );
        store.answer("p4")?;
        assert_eq!(store.waiting(day("2026-12-01"))?.len(), 0);
        store.wait(&waiting)?;
        assert!(
            store.waiting(day("2026-12-06"))?.is_empty(),
            "its day is gone"
        );

        let first = store.from(day("2026-11-01"))?;
        assert_eq!(first[0].id, gone);
        assert_eq!(first[0].people.len(), 2);
        store.remove(gone)?;
        assert_eq!(store.from(day("2026-11-01"))?.len(), 3);
        Ok(())
    }
}
