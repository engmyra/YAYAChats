//! The call history on disk in `calls.db`, so it shows at once and offline.

use std::path::Path;

use natizap_protocol::{CallOutcome, CallRecord, ChatId, ScheduledCall};
use rusqlite::{Connection, params};

/// Schema history: `MIGRATIONS[n]` upgrades a store from version `n` to
/// `n + 1`. Stores are migrated, never rebuilt.
const MIGRATIONS: &[&str] = &[
    "CREATE TABLE calls (
        id TEXT PRIMARY KEY,
        peer TEXT NOT NULL,
        grp TEXT,
        incoming INTEGER NOT NULL,
        video INTEGER NOT NULL,
        outcome TEXT NOT NULL,
        at INTEGER NOT NULL,
        seconds INTEGER
    );
    CREATE INDEX calls_by_time ON calls (at);",
    // Calls that rang here were kept with the length WhatsApp sends when
    // one ends, in milliseconds, taken for seconds. Those kept from the
    // history the phone sends are in seconds, and nothing tells the two
    // apart; a length over three hours cannot be a call the history kept
    // (its longest run under two), so those are the ones made right.
    "UPDATE calls SET seconds = (seconds + 500) / 1000
        WHERE incoming = 1 AND seconds > 10800;",
    // fix382: a scheduled call's title, end and join link, tab-split
    // in one column; its start and camera are `at` and `video`.
    "ALTER TABLE calls ADD COLUMN scheduled TEXT;",
    // fix426: records the user removed from Calls. The phone syncs
    // its history again and a backlog replays, so a removed record
    // is remembered here and never kept again; an Upcoming call is
    // also remembered by its dedup key, as its other source (the
    // phone's record beside the invitation message, or the other
    // way round) carries a different id and may arrive later.
    "CREATE TABLE removed_calls (
        id TEXT PRIMARY KEY,
        upcoming_key TEXT,
        removed_at INTEGER NOT NULL
    );
    CREATE INDEX removed_calls_by_key ON removed_calls (upcoming_key);",
];

/// How many calls the history shows.
const SHOWN: i64 = 500;

pub(crate) struct CallStore {
    connection: Connection,
}

impl CallStore {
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

    /// Keeps `calls`; a call already kept takes the newer word on
    /// it. Returns the calls kept, for their chats to show: a
    /// removed call (fix426) is neither kept nor handed back, so a
    /// history sync or backlog replay cannot resurrect it in Calls
    /// or in its chat.
    pub(crate) fn keep(&mut self, calls: &[CallRecord]) -> rusqlite::Result<Vec<CallRecord>> {
        self.keep_inner(calls, true)
    }

    /// Keeps `calls` that are not kept yet, leaving those already
    /// kept as they are. Removed calls stay removed (fix426), as
    /// in [`CallStore::keep`].
    pub(crate) fn keep_new(&mut self, calls: &[CallRecord]) -> rusqlite::Result<Vec<CallRecord>> {
        self.keep_inner(calls, false)
    }

    fn keep_inner(
        &mut self,
        calls: &[CallRecord],
        replace: bool,
    ) -> rusqlite::Result<Vec<CallRecord>> {
        let tx = self.connection.transaction()?;
        let mut kept = Vec::new();
        {
            let mut removed = tx.prepare_cached(
                "SELECT 1 FROM removed_calls
                 WHERE id = ?1 OR (?2 IS NOT NULL AND upcoming_key = ?2)
                 LIMIT 1",
            )?;
            let verb = if replace {
                "INSERT OR REPLACE"
            } else {
                "INSERT OR IGNORE"
            };
            let mut insert = tx.prepare_cached(&format!(
                "{verb} INTO calls VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)"
            ))?;
            for call in calls {
                let key = upcoming_key(call);
                if removed.exists(params![call.id, key])? {
                    continue;
                }
                insert.execute(params![
                    call.id,
                    call.peer.as_str(),
                    call.group.as_ref().map(ChatId::as_str),
                    call.incoming,
                    call.video,
                    call.outcome.key(),
                    call.at,
                    call.seconds,
                    call.scheduled.as_ref().map(encode_scheduled),
                ])?;
                kept.push(call.clone());
            }
        }
        tx.commit()?;
        Ok(kept)
    }

    /// Removes the calls `ids` name for good (fix426), remembering
    /// them and their Upcoming dedup `keys` so no sync or replay
    /// brings them back. Returns how many records were deleted.
    pub(crate) fn remove(&mut self, ids: &[String], keys: &[String]) -> rusqlite::Result<usize> {
        let now = removed_now();
        let tx = self.connection.transaction()?;
        let mut deleted = 0;
        {
            let mut remember =
                tx.prepare_cached("INSERT OR IGNORE INTO removed_calls VALUES (?1, ?2, ?3)")?;
            let mut delete = tx.prepare_cached("DELETE FROM calls WHERE id = ?1")?;
            for id in ids {
                remember.execute(params![id, Option::<String>::None, now])?;
                deleted += delete.execute(params![id])?;
            }
            // A key alone remembers an Upcoming call whose other
            // source has not arrived yet; its row, if one is kept
            // under another id, goes too.
            for key in keys {
                remember.execute(params![format!("key:{key}"), key, now])?;
            }
            if !keys.is_empty() {
                let rows: Vec<CallRecord> = tx
                    .prepare("SELECT * FROM calls WHERE outcome = 'upcoming'")?
                    .query_map([], read_call)?
                    .collect::<rusqlite::Result<_>>()?;
                for call in rows {
                    if upcoming_key(&call).is_some_and(|key| keys.contains(&key)) {
                        remember.execute(params![call.id, Option::<String>::None, now])?;
                        deleted += delete.execute(params![call.id])?;
                    }
                }
            }
        }
        tx.commit()?;
        Ok(deleted)
    }

    /// Removes every kept call for good (fix426), remembering each
    /// one as [`CallStore::remove`] does, so the phone's next
    /// history sync does not refill Calls. Calls that happen
    /// afterwards carry new ids and show as usual. Returns how
    /// many records were deleted.
    pub(crate) fn clear(&mut self) -> rusqlite::Result<usize> {
        let now = removed_now();
        let tx = self.connection.transaction()?;
        let upcoming: Vec<CallRecord> = tx
            .prepare("SELECT * FROM calls WHERE outcome = 'upcoming'")?
            .query_map([], read_call)?
            .collect::<rusqlite::Result<_>>()?;
        tx.execute(
            "INSERT OR IGNORE INTO removed_calls (id, upcoming_key, removed_at)
             SELECT id, NULL, ?1 FROM calls",
            params![now],
        )?;
        {
            let mut remember =
                tx.prepare_cached("INSERT OR IGNORE INTO removed_calls VALUES (?1, ?2, ?3)")?;
            for call in &upcoming {
                if let Some(key) = upcoming_key(call) {
                    remember.execute(params![format!("key:{key}"), key, now])?;
                }
            }
        }
        let deleted = tx.execute("DELETE FROM calls", [])?;
        tx.commit()?;
        Ok(deleted)
    }

    /// The newest calls, newest first.
    pub(crate) fn recent(&self) -> rusqlite::Result<Vec<CallRecord>> {
        self.connection
            .prepare("SELECT * FROM calls ORDER BY at DESC LIMIT ?1")?
            .query_map(params![SHOWN], read_call)?
            .collect()
    }
}

/// One kept row as a call.
fn read_call(row: &rusqlite::Row<'_>) -> rusqlite::Result<CallRecord> {
    Ok(CallRecord {
        id: row.get("id")?,
        peer: ChatId::new(&row.get::<_, String>("peer")?),
        group: row
            .get::<_, Option<String>>("grp")?
            .map(|group| ChatId::new(&group)),
        incoming: row.get("incoming")?,
        video: row.get("video")?,
        outcome: CallOutcome::from_key(&row.get::<_, String>("outcome")?)
            .unwrap_or(CallOutcome::Missed),
        at: row.get("at")?,
        seconds: row.get("seconds")?,
        scheduled: row
            .get::<_, Option<String>>("scheduled")?
            .as_deref()
            .and_then(|stored| {
                decode_scheduled(stored, row.get("at").ok()?, row.get("video").ok()?)
            }),
    })
}

/// When a removal happened, in seconds; only kept for the record.
fn removed_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64)
}

/// What makes two Upcoming rows the same scheduled call (fix426):
/// its start and join link, or its start, peer and title when it
/// carries no link. The Calls pane shows one row per key, and a
/// removed key stays removed whichever source names it again.
/// `None` for a call that is not Upcoming.
pub(crate) fn upcoming_key(call: &CallRecord) -> Option<String> {
    if call.outcome != CallOutcome::Upcoming {
        return None;
    }
    let scheduled = call.scheduled.as_ref();
    Some(
        match scheduled.and_then(|scheduled| scheduled.join_link.clone()) {
            Some(link) => format!("{}\t{link}", call.at),
            None => format!(
                "{}\t{}:{}",
                call.at,
                call.peer.as_str(),
                scheduled.map_or("", |scheduled| scheduled.title.as_str())
            ),
        },
    )
}

/// A scheduled call as kept: title, description, end, join link,
/// canceled and (fix400, appended last so older rows still read)
/// approval, tab-split, the free text cleaned of tabs and newlines.
fn encode_scheduled(call: &ScheduledCall) -> String {
    let clean = |field: &str| field.replace(['\t', '\n', '\r'], " ");
    format!(
        "{}\t{}\t{}\t{}\t{}\t{}",
        clean(&call.title),
        clean(call.description.as_deref().unwrap_or_default()),
        call.end.map_or_else(String::new, |end| end.to_string()),
        clean(call.join_link.as_deref().unwrap_or_default()),
        u8::from(call.canceled),
        u8::from(call.approval_required),
    )
}

fn decode_scheduled(stored: &str, start: i64, video: bool) -> Option<ScheduledCall> {
    let fields: Vec<&str> = stored.split('\t').collect();
    // Five fields before fix400, six since: approval appended.
    let [title, description, end, join_link, canceled, rest @ ..] = fields.as_slice() else {
        return None;
    };
    if rest.len() > 1 {
        return None;
    }
    let filled = |field: &str| Some((*field).to_owned()).filter(|field| !field.is_empty());
    Some(ScheduledCall {
        title: (*title).to_owned(),
        description: filled(description),
        start,
        end: end.parse().ok(),
        video,
        join_link: filled(join_link),
        canceled: *canceled == "1",
        approval_required: rest.first() == Some(&"1"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_migration_runs() -> rusqlite::Result<()> {
        // A fresh store applies every migration: a broken one fails
        // here instead of silently dropping the feature to memory.
        let store = CallStore::in_memory()?;
        let version: i64 = store
            .connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))?;
        assert_eq!(version, MIGRATIONS.len() as i64);
        Ok(())
    }

    fn call(id: &str, at: i64, outcome: CallOutcome) -> CallRecord {
        CallRecord {
            id: id.into(),
            peer: ChatId::new("1@lid"),
            group: None,
            incoming: true,
            video: true,
            outcome,
            at,
            seconds: Some(12),
            scheduled: None,
        }
    }

    #[test]
    fn keeps_calls_newest_first_and_takes_later_word() -> rusqlite::Result<()> {
        let mut store = CallStore::in_memory()?;
        store.keep(&[
            call("a", 10, CallOutcome::Missed),
            call("b", 20, CallOutcome::Answered),
        ])?;
        // The history sync says more about call "a".
        store.keep(&[call("a", 10, CallOutcome::Answered)])?;
        let kept = store.recent()?;
        let seen: Vec<(&str, CallOutcome)> = kept
            .iter()
            .map(|call| (call.id.as_str(), call.outcome))
            .collect();
        assert_eq!(
            seen,
            [("b", CallOutcome::Answered), ("a", CallOutcome::Answered)]
        );
        assert_eq!(kept[0].seconds, Some(12));
        Ok(())
    }

    #[test]
    fn keeps_a_scheduled_call_upcoming() -> rusqlite::Result<()> {
        let mut store = CallStore::in_memory()?;
        let mut upcoming = call("soon", 1_900_000_000, CallOutcome::Upcoming);
        upcoming.scheduled = Some(ScheduledCall {
            title: "Ya's call".into(),
            description: None,
            start: 1_900_000_000,
            end: Some(1_900_001_800),
            video: true,
            join_link: Some("https://call.whatsapp.com/video/tok".into()),
            canceled: false,
            approval_required: true,
        });
        store.keep(&[upcoming])?;
        let kept = store.recent()?;
        assert_eq!(kept[0].outcome, CallOutcome::Upcoming);
        assert_eq!(
            kept[0].scheduled.as_ref().map(|call| call.title.as_str()),
            Some("Ya's call")
        );
        assert_eq!(
            kept[0]
                .scheduled
                .as_ref()
                .and_then(|call| call.join_link.as_deref()),
            Some("https://call.whatsapp.com/video/tok")
        );
        assert!(
            kept[0]
                .scheduled
                .as_ref()
                .is_some_and(|call| call.approval_required)
        );
        Ok(())
    }

    #[test]
    fn a_scheduled_row_kept_before_approval_still_reads() {
        // Five fields, as fix382..399 kept them: no approval.
        let old = "Ya's call\t\t1900001800\thttps://call.whatsapp.com/video/tok\t0";
        let read = decode_scheduled(old, 1_900_000_000, true).expect("old row reads");
        assert!(!read.approval_required);
        assert_eq!(read.title, "Ya's call");
        // And the new six-field shape round-trips through encode.
        let mut call = read.clone();
        call.approval_required = true;
        assert_eq!(
            decode_scheduled(&encode_scheduled(&call), call.start, call.video),
            Some(call)
        );
    }

    #[test]
    fn lengths_kept_in_milliseconds_become_seconds() -> rusqlite::Result<()> {
        let connection = Connection::open_in_memory()?;
        connection.execute_batch(&format!("{} PRAGMA user_version = 1;", MIGRATIONS[0]))?;
        connection.execute_batch(
            "INSERT INTO calls VALUES ('rang', '1@lid', NULL, 1, 0, 'answered', 20, 1798038);
             INSERT INTO calls VALUES ('history', '1@lid', NULL, 1, 0, 'answered', 10, 6943);",
        )?;
        let store = CallStore::init(connection)?;
        let lengths: Vec<(String, Option<u32>)> = store
            .recent()?
            .into_iter()
            .map(|call| (call.id, call.seconds))
            .collect();
        assert_eq!(
            lengths,
            [("rang".into(), Some(1798)), ("history".into(), Some(6943))]
        );
        Ok(())
    }
    #[test]
    fn a_removed_call_never_comes_back() -> rusqlite::Result<()> {
        let mut store = CallStore::in_memory()?;
        store.keep(&[
            call("a", 10, CallOutcome::Missed),
            call("b", 20, CallOutcome::Answered),
        ])?;
        assert_eq!(store.remove(&["a".into()], &[])?, 1);
        assert_eq!(
            store
                .recent()?
                .iter()
                .map(|call| call.id.as_str())
                .collect::<Vec<_>>(),
            ["b"]
        );
        // The phone syncs its history again, and an import replays:
        // neither resurrects "a", and neither hands it back to file
        // in its chat.
        let replayed = [call("a", 10, CallOutcome::Missed)];
        assert!(store.keep(&replayed)?.is_empty());
        assert!(store.keep_new(&replayed)?.is_empty());
        assert_eq!(store.recent()?.len(), 1);
        Ok(())
    }

    #[test]
    fn a_removed_meeting_stays_removed_under_its_other_id() -> rusqlite::Result<()> {
        let meeting = |id: &str| {
            let mut call = call(id, 1_900_000_000, CallOutcome::Upcoming);
            call.scheduled = Some(ScheduledCall {
                title: "Ya's call".into(),
                description: None,
                start: 1_900_000_000,
                end: Some(1_900_001_800),
                video: true,
                join_link: Some("https://call.whatsapp.com/video/tok".into()),
                canceled: false,
                approval_required: false,
            });
            call
        };
        let mut store = CallStore::in_memory()?;
        // The invitation message's row; the phone's own record for
        // the same meeting has not synced yet.
        store.keep(&[meeting("scheduled-msg1")])?;
        let key = upcoming_key(&meeting("scheduled-msg1")).expect("upcoming has a key");
        assert_eq!(store.remove(&["scheduled-msg1".into()], &[key])?, 1);
        // The phone's record arrives later under its own id: same
        // start and link, so it stays removed.
        assert!(store.keep(&[meeting("phone-record")])?.is_empty());
        assert!(store.recent()?.is_empty());
        Ok(())
    }

    #[test]
    fn clearing_remembers_everything_kept() -> rusqlite::Result<()> {
        let mut store = CallStore::in_memory()?;
        store.keep(&[
            call("a", 10, CallOutcome::Missed),
            call("b", 20, CallOutcome::Answered),
        ])?;
        assert_eq!(store.clear()?, 2);
        assert!(store.recent()?.is_empty());
        // A history sync does not refill Calls; a new call shows.
        assert!(
            store
                .keep(&[call("a", 10, CallOutcome::Missed)])?
                .is_empty()
        );
        assert_eq!(
            store.keep(&[call("c", 30, CallOutcome::Answered)])?.len(),
            1
        );
        assert_eq!(store.recent()?[0].id, "c");
        Ok(())
    }
}
