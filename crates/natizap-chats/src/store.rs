use std::path::{Path, PathBuf};

use rusqlite::{Connection, Row, params};

use natizap_protocol::{ChatId, ContentKind};

use crate::book::{Chat, ChatBook, Dirty, Mute, Person, Preview, PreviewDelivery};

/// Schema history: `MIGRATIONS[n]` upgrades a cache from version `n` to
/// `n + 1`. Caches are migrated, never rebuilt: WhatsApp sends the history
/// only once, right after linking, so a dropped cache cannot be refilled.
const MIGRATIONS: &[&str] = &[
    "CREATE TABLE chats (
        id TEXT PRIMARY KEY,
        contact_name TEXT,
        subject TEXT,
        push_name TEXT,
        preview_text TEXT,
        preview_sent_at INTEGER,
        preview_from_me INTEGER,
        preview_author TEXT,
        active_at INTEGER NOT NULL,
        unread INTEGER NOT NULL,
        marked_unread INTEGER NOT NULL,
        pinned_at INTEGER,
        muted_until INTEGER,
        archived INTEGER NOT NULL
    );
    CREATE TABLE aliases (
        alias TEXT PRIMARY KEY,
        chat TEXT NOT NULL
    );",
    // Names move to their own table; chats that only existed because a name
    // arrived for them are dropped.
    "CREATE TABLE people (
        id TEXT PRIMARY KEY,
        contact_name TEXT,
        push_name TEXT
    );
    INSERT INTO people SELECT id, contact_name, push_name FROM chats
        WHERE contact_name IS NOT NULL OR push_name IS NOT NULL;
    DELETE FROM chats WHERE preview_text IS NULL AND active_at = 0;
    ALTER TABLE chats DROP COLUMN contact_name;
    ALTER TABLE chats DROP COLUMN push_name;",
    "ALTER TABLE people ADD COLUMN business_name TEXT;
    ALTER TABLE people ADD COLUMN verified INTEGER NOT NULL DEFAULT 0;",
    "ALTER TABLE chats ADD COLUMN disappearing INTEGER;",
    // What the last message was. Older previews leave it empty and spell
    // it in their text instead ("Photo: caption"), read by `legacy_preview`.
    "ALTER TABLE chats ADD COLUMN preview_kind TEXT;",
    "ALTER TABLE people ADD COLUMN looked_up INTEGER NOT NULL DEFAULT 0;",
    "ALTER TABLE chats ADD COLUMN favorite INTEGER NOT NULL DEFAULT 0;",
    // Locked on this computer, behind the app lock's password.
    "ALTER TABLE chats ADD COLUMN locked INTEGER NOT NULL DEFAULT 0;",
    // Whether its files download on their own: empty follows the account
    // setting, 1 always, 0 never. Local to this computer.
    "ALTER TABLE chats ADD COLUMN auto_download INTEGER;",
    // Snoozed on this computer until this Unix time. Local only.
    "ALTER TABLE chats ADD COLUMN snoozed_until INTEGER;",
    // Blurred on this computer until hovered. Local only.
    "ALTER TABLE chats ADD COLUMN blurred INTEGER NOT NULL DEFAULT 0;",
    // The preview message's id, for exact history anchors.
    "ALTER TABLE chats ADD COLUMN preview_id TEXT;",
    // Whose chats this cache holds: the linked account's own phone
    // JID, without its device part. A LoggedOut event never clears
    // the cache; only a pairing whose JID differs from the owner's
    // does, after a whole-file backup, and a relink of the same
    // account keeps everything.
    "CREATE TABLE IF NOT EXISTS owner (
        jid TEXT PRIMARY KEY
    );",
    // A different account whose pairing could not back up and clear
    // this cache: kept so a later start/reconnect retries instead
    // of seeding that account over the previous account's chats.
    "CREATE TABLE IF NOT EXISTS owner_blocked (
        jid TEXT PRIMARY KEY
    );",
    // How far the preview message has gone, when this account sent
    // it: the chat list's read ticks. Older previews leave it empty
    // and show one tick until a receipt or history settles it.
    "ALTER TABLE chats ADD COLUMN preview_delivery TEXT;",
    // Latest message time known read: guards unread recovery
    // from resurrecting badges read away in this app.
    "ALTER TABLE chats ADD COLUMN read_until INTEGER;",
    // Their Meta username, shown beside the number for people
    // not in the address book.
    "ALTER TABLE people ADD COLUMN username TEXT;",
    // Latest message time read in this app itself: a history
    // snapshot older than that reading must not resurrect the
    // unread badge. Apart from read_until, which a phone
    // mark-read also sets.
    "ALTER TABLE chats ADD COLUMN read_here_until INTEGER;",
    // How many times WhatsApp was asked for an address's
    // LID/phone pairing and answered without disclosing it, and
    // when last: the count that stops an undisclosed address
    // being asked again on every start (see `lid_asks`).
    "CREATE TABLE IF NOT EXISTS lid_asks (
        address TEXT PRIMARY KEY,
        asks INTEGER NOT NULL,
        asked_at INTEGER NOT NULL
    );",
    // The group preview sender's address (fix437), so the row
    // can name them saved, username or number, not only by the
    // chosen name the message carried. Older previews leave it
    // empty and keep that name until a newer message lands.
    "ALTER TABLE chats ADD COLUMN preview_author_id TEXT;",
    // Deleted chats and when they were deleted (fix444): the
    // tombstone that keeps the connect-time replay of a
    // deleted chat's mute, pin, archive and read indexes from
    // recreating it as an empty stub, while activity newer
    // than the deletion brings the chat back and clears it.
    "CREATE TABLE IF NOT EXISTS deleted_chats (
        id TEXT PRIMARY KEY,
        deleted_at INTEGER NOT NULL
    );",
    // The heading message was deleted for everyone (fix535):
    // its preview reads the deleted line, not its old text.
    "ALTER TABLE chats ADD COLUMN preview_deleted INTEGER NOT NULL DEFAULT 0;",
];

/// Every table holding one account's chats: what a different
/// account's pairing clears and what counts as non-empty. The
/// `owner`/`owner_blocked` tables are not account data.
const ACCOUNT_TABLES: &[&str] = &["chats", "aliases", "people", "lid_asks", "deleted_chats"];

/// How claiming the cache for a paired account went.
#[derive(Debug)]
pub(crate) enum OwnerClaim {
    /// The paired account owns the cache; `cleared` is set when
    /// the previous cache was cleared, holding its backup — or
    /// `None` inside when an explicit log out asked for the
    /// deletion, so no `.bak` copy was made at all.
    Claimed { cleared: Option<Option<PathBuf>> },
    /// Previous chats remain under the old owner: backup or clear
    /// failed, so nothing may show/file as the paired account's.
    Kept {
        owner: Option<String>,
        backup: Option<PathBuf>,
        error: String,
    },
    /// Previous chats backed up and cleared, but naming the new
    /// owner failed; the empty cache is safe and naming retries.
    ClearedUnnamed {
        backup: Option<PathBuf>,
        error: String,
    },
}

/// `muted_until` value for [`Mute::Forever`].
const MUTED_FOREVER: i64 = -1;

/// The on-disk cache of the chat list, so it opens instantly and offline.
#[derive(Debug)]
pub(crate) struct ChatStore {
    connection: Connection,
}

impl ChatStore {
    /// Opens the cache at `path`, creating it if needed.
    pub(crate) fn open(path: &Path) -> rusqlite::Result<Self> {
        Self::init(Connection::open(path)?)
    }

    /// A cache that lives only as long as the process.
    pub(crate) fn in_memory() -> rusqlite::Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(connection: Connection) -> rusqlite::Result<Self> {
        connection.busy_timeout(std::time::Duration::from_secs(5))?;
        migrate(&connection)?;
        // Version-skew guard: a cache written by a build whose
        // migration list numbered differently (e.g. with an extra
        // column migration before `owner`) can carry a
        // user_version past these tables without having them.
        // Creating them if missing never touches chat data. The
        // self-alias delete heals a restored old backup before
        // load: survivor -> survivor is not an alias and made
        // readings duplicate every message in that chat.
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS owner (jid TEXT PRIMARY KEY);
             CREATE TABLE IF NOT EXISTS owner_blocked (jid TEXT PRIMARY KEY);
             CREATE TABLE IF NOT EXISTS aliases (
                 alias TEXT PRIMARY KEY,
                 chat TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS lid_asks (
                 address TEXT PRIMARY KEY,
                 asks INTEGER NOT NULL,
                 asked_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS deleted_chats (
                 id TEXT PRIMARY KEY,
                 deleted_at INTEGER NOT NULL
             );
             DELETE FROM aliases WHERE alias = chat;",
        )?;
        // Same skew guard for the read marker: a cache whose
        // version ran ahead without the column would fail every
        // load and drop the list to memory.
        let has_read_until: bool = connection.query_row(
            "SELECT EXISTS (SELECT 1 FROM pragma_table_info('chats') WHERE name = 'read_until')",
            [],
            |row| row.get(0),
        )?;
        if !has_read_until {
            connection.execute_batch("ALTER TABLE chats ADD COLUMN read_until INTEGER;")?;
        }
        let has_read_here_until: bool = connection.query_row(
            "SELECT EXISTS (SELECT 1 FROM pragma_table_info('chats') WHERE name = 'read_here_until')",
            [],
            |row| row.get(0),
        )?;
        if !has_read_here_until {
            connection.execute_batch("ALTER TABLE chats ADD COLUMN read_here_until INTEGER;")?;
        }
        // Same skew guard for the deleted-preview flag
        // (fix535): a cache whose version ran ahead without
        // the column would fail every load the same way.
        let has_preview_deleted: bool = connection.query_row(
            "SELECT EXISTS (SELECT 1 FROM pragma_table_info('chats') WHERE name = 'preview_deleted')",
            [],
            |row| row.get(0),
        )?;
        if !has_preview_deleted {
            connection.execute_batch(
                "ALTER TABLE chats ADD COLUMN preview_deleted INTEGER NOT NULL DEFAULT 0;",
            )?;
        }
        connection.pragma_update(None, "journal_mode", "WAL")?;
        Ok(Self { connection })
    }

    /// Reads the whole cache.
    pub(crate) fn load(&self) -> rusqlite::Result<ChatBook> {
        let chats = self
            .connection
            .prepare("SELECT * FROM chats")?
            .query_map([], chat_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let aliases = self
            .connection
            .prepare("SELECT alias, chat FROM aliases")?
            .query_map([], |row| {
                Ok((
                    ChatId::new(&row.get::<_, String>(0)?),
                    ChatId::new(&row.get::<_, String>(1)?),
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let people = self
            .connection
            .prepare(
                "SELECT id, contact_name, push_name, business_name, verified, looked_up, username FROM people",
            )?
            .query_map([], |row| {
                Ok((
                    ChatId::new(&row.get::<_, String>(0)?),
                    Person {
                        contact_name: row.get(1)?,
                        push_name: row.get(2)?,
                        business_name: row.get(3)?,
                        verified: row.get(4)?,
                        looked_up: row.get(5)?,
                        username: row.get(6)?,
                    },
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let deleted = self
            .connection
            .prepare("SELECT id, deleted_at FROM deleted_chats")?
            .query_map([], |row| {
                Ok((ChatId::new(&row.get::<_, String>(0)?), row.get(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(ChatBook::restore(chats, aliases, people, deleted))
    }

    /// The phone JID of the account whose chats this holds.
    pub(crate) fn owner_jid(&self) -> rusqlite::Result<Option<String>> {
        Self::one_jid(&self.connection, "owner")
    }

    /// The JID whose claim is blocked, waiting to retry.
    pub(crate) fn blocked_jid(&self) -> rusqlite::Result<Option<String>> {
        Self::one_jid(&self.connection, "owner_blocked")
    }

    fn one_jid(connection: &Connection, table: &str) -> rusqlite::Result<Option<String>> {
        connection
            .query_row(&format!("SELECT jid FROM {table} LIMIT 1"), [], |row| {
                row.get(0)
            })
            .map(Some)
            .or_else(|error| match error {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                error => Err(error),
            })
    }

    fn set_jid(&mut self, table: &str, jid: Option<&str>) -> rusqlite::Result<()> {
        let tx = self.connection.transaction()?;
        tx.execute_batch(&format!("DELETE FROM {table};"))?;
        if let Some(jid) = jid {
            tx.execute(&format!("INSERT INTO {table} (jid) VALUES (?1)"), [jid])?;
        }
        tx.commit()
    }

    /// Names `jid` the owner, atomically.
    pub(crate) fn set_owner_jid(&mut self, jid: &str) -> rusqlite::Result<()> {
        self.set_jid("owner", Some(jid))
    }

    /// Whether any account table holds a row.
    pub(crate) fn has_account_data(&self) -> rusqlite::Result<bool> {
        let checks = ACCOUNT_TABLES
            .iter()
            .map(|table| format!("EXISTS (SELECT 1 FROM {table})"))
            .collect::<Vec<_>>()
            .join(" OR ");
        self.connection
            .query_row(&format!("SELECT {checks}"), [], |row| row.get(0))
    }

    /// Seeds the owner from the already-linked account (legacy
    /// caches): only while unnamed and no claim is blocked, since
    /// seeding a blocked account would name it over the previous
    /// account's chats. Clears nothing. True when it seeded.
    pub(crate) fn seed_owner(&mut self, linked: &str) -> rusqlite::Result<bool> {
        if self.owner_jid()?.is_some()
            || self.blocked_jid()?.is_some_and(|blocked| blocked != linked)
        {
            return Ok(false);
        }
        self.set_owner_jid(linked)?;
        self.set_jid("owner_blocked", None)?;
        Ok(true)
    }

    /// Claims the cache for `linked`: same account keeps
    /// everything; a different account (or any account over a
    /// non-empty unnamed cache) is named only after the previous
    /// rows are backed up whole by `backup` and cleared. On
    /// failure rows and old owner stay untouched and the claim is
    /// remembered blocked. The cache file itself is never deleted.
    pub(crate) fn claim_owner(
        &mut self,
        linked: &str,
        explicit_logout: bool,
        backup: impl FnOnce(&Self) -> rusqlite::Result<PathBuf>,
    ) -> rusqlite::Result<OwnerClaim> {
        let owner = self.owner_jid()?;
        // An explicit log out deletes the account's data whoever
        // links next — the same account included — and makes no
        // `.bak` copy: the user was asked about a full backup
        // before logging out, and no means no backup.
        // Same account, however the owner was written (device part,
        // a leading +): keep everything, no `.bak`, and normalize
        // the owner to the linked JID. A restored store can carry
        // the number in either shape.
        let same_account = owner.as_deref().is_some_and(|owner| {
            let digits =
                |text: &str| -> String { text.chars().filter(char::is_ascii_digit).collect() };
            let owner_digits = digits(owner.split('@').next().unwrap_or(owner));
            !owner_digits.is_empty()
                && owner_digits == digits(linked.split('@').next().unwrap_or(linked))
        });
        if same_account && !explicit_logout {
            let _ = self.set_owner_jid(linked);
            self.set_jid("owner_blocked", None)?;
            return Ok(OwnerClaim::Claimed { cleared: None });
        }
        if !self.has_account_data()? {
            return Ok(match self.set_owner_jid(linked) {
                Ok(()) => {
                    self.set_jid("owner_blocked", None)?;
                    OwnerClaim::Claimed { cleared: None }
                }
                Err(error) => {
                    let _ = self.set_jid("owner_blocked", Some(linked));
                    OwnerClaim::Kept {
                        owner,
                        backup: None,
                        error: error.to_string(),
                    }
                }
            });
        }
        let backup = if explicit_logout {
            None
        } else {
            match backup(self) {
                Ok(backup) => Some(backup),
                Err(error) => {
                    let _ = self.set_jid("owner_blocked", Some(linked));
                    return Ok(OwnerClaim::Kept {
                        owner,
                        backup: None,
                        error: error.to_string(),
                    });
                }
            }
        };
        if let Err(error) = self.clear() {
            let _ = self.set_jid("owner_blocked", Some(linked));
            return Ok(OwnerClaim::Kept {
                owner,
                backup,
                error: error.to_string(),
            });
        }
        Ok(match self.set_owner_jid(linked) {
            Ok(()) => {
                self.set_jid("owner_blocked", None)?;
                OwnerClaim::Claimed {
                    cleared: Some(backup),
                }
            }
            Err(error) => {
                let _ = self.set_jid("owner_blocked", Some(linked));
                OwnerClaim::ClearedUnnamed {
                    backup,
                    error: error.to_string(),
                }
            }
        })
    }

    /// Copies the whole cache to `path` (must not exist) as a
    /// consistent snapshot: the backup before a different
    /// account's pairing clears the previous account's chats.
    pub(crate) fn backup_to(&self, path: &Path) -> rusqlite::Result<()> {
        self.connection
            .execute("VACUUM INTO ?1", [path.to_string_lossy().as_ref()])
            .map(drop)
    }

    /// Forgets every chat (every account table, one transaction).
    /// Only a different account's pairing, after backup, asks for
    /// this; LoggedOut alone never does, and the file stays.
    pub(crate) fn clear(&mut self) -> rusqlite::Result<()> {
        let tx = self.connection.transaction()?;
        for table in ACCOUNT_TABLES {
            tx.execute_batch(&format!("DELETE FROM {table};"))?;
        }
        tx.commit()
    }

    /// Writes what changed in `book`, in one transaction.
    pub(crate) fn save(&mut self, book: &ChatBook, dirty: &Dirty) -> rusqlite::Result<()> {
        let tx = self.connection.transaction()?;
        {
            let mut upsert = tx.prepare_cached(
                "INSERT OR REPLACE INTO chats (id, subject, preview_text, preview_sent_at,
                 preview_from_me, preview_author, preview_author_id, active_at, unread, marked_unread, pinned_at,
                 muted_until, archived, disappearing, preview_kind, favorite, locked, auto_download, snoozed_until, blurred, preview_id, preview_delivery, read_until, read_here_until, preview_deleted)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25)",
            )?;
            let mut delete = tx.prepare_cached("DELETE FROM chats WHERE id = ?1")?;
            for id in &dirty.chats {
                match book.get(id).filter(|chat| chat.id == *id) {
                    Some(chat) => {
                        let preview = chat.preview.as_ref();
                        upsert.execute(params![
                            chat.id.as_str(),
                            chat.subject,
                            preview.map(|p| &p.text),
                            preview.map(|p| p.sent_at),
                            preview.map(|p| p.from_me),
                            preview.and_then(|p| p.author.as_ref()),
                            preview
                                .and_then(|p| p.author_id.as_ref())
                                .map(ChatId::as_str),
                            chat.active_at,
                            chat.unread,
                            chat.marked_unread,
                            chat.pinned_at,
                            chat.mute.map(|mute| match mute {
                                Mute::Forever => MUTED_FOREVER,
                                Mute::Until(until) => until,
                            }),
                            chat.archived,
                            chat.disappearing,
                            preview.map(|p| p.kind.label()),
                            chat.favorite,
                            chat.locked,
                            chat.auto_download,
                            chat.snoozed_until,
                            chat.blurred,
                            preview.and_then(|p| p.id.as_ref()),
                            preview.and_then(|p| p.delivery).map(PreviewDelivery::name),
                            chat.read_until,
                            chat.read_here_until,
                            preview.is_some_and(|p| p.deleted),
                        ])?;
                    }
                    None => {
                        delete.execute(params![id.as_str()])?;
                    }
                }
            }
            let mut alias = tx.prepare_cached("INSERT OR REPLACE INTO aliases VALUES (?1, ?2)")?;
            let mut remove_alias =
                tx.prepare_cached("DELETE FROM aliases WHERE alias = ?1")?;
            for from in &dirty.removed_aliases {
                remove_alias.execute(params![from.as_str()])?;
            }
            for (from, to) in &dirty.aliases {
                if from == to {
                    // Never persist a self-alias, whatever path
                    // produced it; delete any restored row instead.
                    remove_alias.execute(params![from.as_str()])?;
                } else {
                    alias.execute(params![from.as_str(), to.as_str()])?;
                }
            }
            let mut person =
                tx.prepare_cached("INSERT OR REPLACE INTO people VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)")?;
            for id in &dirty.people {
                if let Some(names) = book.person_named(id) {
                    person.execute(params![
                        id.as_str(),
                        names.contact_name,
                        names.push_name,
                        names.business_name,
                        names.verified,
                        names.looked_up,
                        names.username,
                    ])?;
                }
            }
            // Tombstones in the same transaction as the rows
            // they answer: a delete whose row went but whose
            // tombstone did not would let the next connect's
            // setting replays make the stub again, and a
            // resurrection whose tombstone stayed would block
            // the chat that just came back.
            let mut tombstone =
                tx.prepare_cached("INSERT OR REPLACE INTO deleted_chats VALUES (?1, ?2)")?;
            let mut remove_tombstone =
                tx.prepare_cached("DELETE FROM deleted_chats WHERE id = ?1")?;
            for id in &dirty.deleted_chats {
                match book.deleted_at(id) {
                    Some(deleted_at) => {
                        tombstone.execute(params![id.as_str(), deleted_at])?;
                    }
                    None => {
                        remove_tombstone.execute(params![id.as_str()])?;
                    }
                }
            }
        }
        tx.commit()
    }

    #[cfg(test)]
    fn chat_count(&self) -> rusqlite::Result<i64> {
        self.connection
            .query_row("SELECT COUNT(*) FROM chats", [], |row| row.get(0))
    }
}

/// Brings the cache up to the latest schema, one migration per transaction.
fn migrate(connection: &Connection) -> rusqlite::Result<()> {
    let version: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    let applied = usize::try_from(version).unwrap_or(0);
    for (from, migration) in MIGRATIONS.iter().enumerate().skip(applied) {
        connection.execute_batch(&format!(
            "BEGIN; {migration} PRAGMA user_version = {}; COMMIT;",
            from + 1
        ))?;
    }
    Ok(())
}

/// What an older preview, saved before the kind had a column, was: its
/// text is the kind's label alone, or the label and a caption
/// ("Photo: caption"), or plain text.
fn legacy_preview(text: String) -> (ContentKind, String) {
    ContentKind::ALL
        .into_iter()
        .filter(|kind| *kind != ContentKind::Text)
        .find_map(|kind| {
            let label = kind.label();
            if text == label {
                Some((kind, String::new()))
            } else {
                text.strip_prefix(label)
                    .and_then(|rest| rest.strip_prefix(": "))
                    .map(|caption| (kind, caption.to_owned()))
            }
        })
        .unwrap_or((ContentKind::Text, text))
}

fn chat_from_row(row: &Row<'_>) -> rusqlite::Result<Chat> {
    let preview = match row.get::<_, Option<String>>("preview_text")? {
        Some(text) => {
            let kind = row
                .get::<_, Option<String>>("preview_kind")?
                .as_deref()
                .and_then(ContentKind::from_label);
            let (kind, text) = match kind {
                Some(kind) => (kind, text),
                None => legacy_preview(text),
            };
            Some(Preview {
                kind,
                text,
                sent_at: row.get("preview_sent_at")?,
                from_me: row.get("preview_from_me")?,
                author: row.get("preview_author")?,
                author_id: row
                    .get::<_, Option<String>>("preview_author_id")?
                    .map(|id| ChatId::new(&id)),
                id: row.get("preview_id")?,
                delivery: row
                    .get::<_, Option<String>>("preview_delivery")?
                    .as_deref()
                    .and_then(PreviewDelivery::from_name),
                deleted: row.get("preview_deleted")?,
            })
        }
        None => None,
    };
    // Existing badge cleanup (fix536): a lone unread whose
    // preview is an incoming call is the old missed-call
    // count (answered on another device included), not a
    // message. A larger count holds messages and stands;
    // marked-unread by hand is untouched.
    let unread = match row.get::<_, u32>("unread")? {
        1 if preview
            .as_ref()
            .is_some_and(|preview| preview.is_call() && !preview.from_me) =>
        {
            0
        }
        unread => unread,
    };
    Ok(Chat {
        id: ChatId::new(&row.get::<_, String>("id")?),
        subject: row.get("subject")?,
        preview,
        active_at: row.get("active_at")?,
        unread,
        marked_unread: row.get("marked_unread")?,
        pinned_at: row.get("pinned_at")?,
        mute: row.get::<_, Option<i64>>("muted_until")?.map(|until| {
            if until == MUTED_FOREVER {
                Mute::Forever
            } else {
                Mute::Until(until)
            }
        }),
        archived: row.get("archived")?,
        disappearing: row.get("disappearing")?,
        favorite: row.get("favorite")?,
        locked: row.get("locked")?,
        auto_download: row.get("auto_download")?,
        snoozed_until: row.get("snoozed_until")?,
        blurred: row.get("blurred")?,
        read_until: row.get("read_until")?,
        read_here_until: row.get("read_here_until")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::book::{ChatChange, CoveredAction, PinChange};

    #[test]
    fn upgrades_a_version_1_cache_keeping_chats_and_names() -> rusqlite::Result<()> {
        let connection = Connection::open_in_memory()?;
        connection.execute_batch(&format!("{} PRAGMA user_version = 1;", MIGRATIONS[0]))?;
        connection.execute_batch(
            "INSERT INTO chats VALUES
                ('1@lid', 'Ana', NULL, NULL, 'hi', 5, 0, NULL, 5, 0, 0, NULL, NULL, 0),
                ('2@lid', NULL, NULL, 'Bia', NULL, NULL, NULL, NULL, 0, 0, 0, NULL, NULL, 0);",
        )?;

        let store = ChatStore::init(connection)?;
        let book = store.load()?;
        let listed: Vec<&str> = book.listed(0).iter().map(|chat| chat.id.as_str()).collect();
        assert_eq!(listed, ["1@lid"]);
        let ana = book
            .person_named(&ChatId::new("1@lid"))
            .and_then(|p| p.contact_name.clone());
        assert_eq!(ana.as_deref(), Some("Ana"));
        let bia = book
            .person_named(&ChatId::new("2@lid"))
            .and_then(|p| p.push_name.clone());
        assert_eq!(bia.as_deref(), Some("Bia"));
        Ok(())
    }

    #[test]
    fn reads_what_older_previews_spelled_in_their_text() {
        assert_eq!(
            legacy_preview("Sticker".into()),
            (ContentKind::Sticker, String::new())
        );
        assert_eq!(
            legacy_preview("Photo: beach day".into()),
            (ContentKind::Photo, "beach day".into())
        );
        assert_eq!(
            legacy_preview("Photographs are nice".into()),
            (ContentKind::Text, "Photographs are nice".into())
        );
    }

    #[test]
    fn round_trips_chats_aliases_and_deletions() -> rusqlite::Result<()> {
        let mut store = ChatStore::in_memory()?;
        let mut book = ChatBook::default();
        let lid = ChatId::new("1@lid");
        let phone = ChatId::new("1@s.whatsapp.net");
        let preview = Preview {
            kind: ContentKind::Text,
            text: "hi".into(),
            sent_at: 7,
            from_me: false,
            author: None,
            author_id: None,
            id: None,
            delivery: None,
            deleted: false,
        };
        book.apply(ChatChange::Message(lid.clone(), preview.clone()));
        book.apply(ChatChange::SameChat(lid.clone(), phone.clone()));
        book.apply(ChatChange::Muted(lid.clone(), Some(Mute::Forever)));
        book.apply(ChatChange::Pinned(
            lid.clone(),
            PinChange::local(Some(3), 3),
        ));
        book.apply(ChatChange::Message(ChatId::new("2@g.us"), preview));
        book.apply(ChatChange::Deleted(
            ChatId::new("2@g.us"),
            CoveredAction::local(100),
        ));
        let dirty = book.take_dirty();
        store.save(&book, &dirty)?;

        let restored = store.load()?;
        assert_eq!(restored.get(&phone), book.get(&lid));
        assert_eq!(store.chat_count()?, 1);

        store.clear()?;
        assert_eq!(store.load()?.listed(0).len(), 0);
        Ok(())
    }

    #[test]
    fn self_aliases_are_deleted_on_open_and_never_saved() -> rusqlite::Result<()> {
        // A restored old backup can carry survivor -> survivor.
        // Opening the cache deletes it before load, and save
        // refuses to write one back.
        let path = std::env::temp_dir().join(format!(
            "yayachats-chats-self-alias-test-{}.db",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        {
            let store = ChatStore::open(&path)?;
            store.connection.execute_batch(
                "INSERT INTO aliases VALUES ('123@bot', '123@bot');
                 INSERT INTO aliases VALUES ('13135550002@s.whatsapp.net', '123@bot');",
            )?;
        }
        let mut store = ChatStore::open(&path)?;
        let count: i64 = store.connection.query_row(
            "SELECT COUNT(*) FROM aliases WHERE alias = chat",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(count, 0);
        let book = ChatBook::default();
        let dirty = Dirty {
            aliases: vec![(
                ChatId::new("123@bot"),
                ChatId::new("123@bot"),
            )],
            ..Dirty::default()
        };
        store.save(&book, &dirty)?;
        let count: i64 = store.connection.query_row(
            "SELECT COUNT(*) FROM aliases WHERE alias = chat",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(count, 0);
        drop(store);
        let _ = std::fs::remove_file(&path);
        Ok(())
    }

    #[test]
    fn every_migration_runs() -> rusqlite::Result<()> {
        let store = ChatStore::in_memory()?;
        let version: i64 = store
            .connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))?;
        assert_eq!(version, MIGRATIONS.len() as i64);
        Ok(())
    }

    #[test]
    fn owner_tables_survive_version_skew() -> rusqlite::Result<()> {
        // A cache from a build with differently numbered
        // migrations: user_version past ours, owner tables absent.
        let connection = Connection::open_in_memory()?;
        connection.execute_batch(&format!(
            "{} PRAGMA user_version = 99;",
            MIGRATIONS[..MIGRATIONS.len() - 2].join(" ")
        ))?;
        let mut store = ChatStore::init(connection)?;
        assert!(store.seed_owner("1@s.whatsapp.net")?);
        assert_eq!(store.owner_jid()?.as_deref(), Some("1@s.whatsapp.net"));
        Ok(())
    }

    fn cache_with_everything(owner: Option<&str>) -> rusqlite::Result<ChatStore> {
        let mut store = ChatStore::in_memory()?;
        let mut book = ChatBook::default();
        book.apply(ChatChange::Message(
            ChatId::new("1@lid"),
            Preview {
                id: None,
                kind: ContentKind::Text,
                text: "hi".into(),
                sent_at: 7,
                from_me: false,
                author: None,
                author_id: None,
                delivery: None,
                deleted: false,
            },
        ));
        book.apply(ChatChange::SameChat(
            ChatId::new("1@lid"),
            ChatId::new("1@s.whatsapp.net"),
        ));
        let dirty = book.take_dirty();
        store.save(&book, &dirty)?;
        store
            .connection
            .execute_batch("INSERT INTO people VALUES ('1@lid', 'Ana', NULL, NULL, 0, 0, NULL);")?;
        if let Some(owner) = owner {
            store.set_owner_jid(owner)?;
        }
        Ok(store)
    }

    #[test]
    fn an_explicit_log_out_clears_with_no_backup_copy() -> rusqlite::Result<()> {
        let mut store = cache_with_everything(Some("1@s.whatsapp.net"))?;
        // Even the same account linking again: the log out asked
        // for the deletion, and no `.bak` copy is made.
        let claim = store.claim_owner("1@s.whatsapp.net", true, |_| {
            panic!("an explicit log out makes no .bak copy")
        })?;
        assert!(matches!(
            claim,
            OwnerClaim::Claimed {
                cleared: Some(None)
            }
        ));
        assert!(!store.has_account_data()?);
        Ok(())
    }

    #[test]
    fn claiming_for_the_same_account_keeps_everything() -> rusqlite::Result<()> {
        let mut store = cache_with_everything(Some("1@s.whatsapp.net"))?;
        let claim = store.claim_owner("1@s.whatsapp.net", false, |_| {
            panic!("the same account is never backed up or cleared")
        })?;
        assert!(matches!(claim, OwnerClaim::Claimed { cleared: None }));
        assert!(store.has_account_data()?);
        Ok(())
    }

    #[test]
    fn a_failed_backup_keeps_old_owner_chats_and_blocked_marker() -> rusqlite::Result<()> {
        let mut store = cache_with_everything(Some("1@s.whatsapp.net"))?;
        let claim = store.claim_owner("2@s.whatsapp.net", false, |_| {
            Err(rusqlite::Error::InvalidPath("nowhere".into()))
        })?;
        assert!(matches!(
            claim,
            OwnerClaim::Kept {
                owner: Some(_),
                backup: None,
                ..
            }
        ));
        assert!(store.has_account_data()?);
        assert_eq!(store.owner_jid()?.as_deref(), Some("1@s.whatsapp.net"));
        assert_eq!(store.blocked_jid()?.as_deref(), Some("2@s.whatsapp.net"));
        assert!(!store.seed_owner("2@s.whatsapp.net")?);
        Ok(())
    }

    #[test]
    fn a_failed_clear_keeps_everything_after_backup() -> rusqlite::Result<()> {
        let mut store = cache_with_everything(Some("1@s.whatsapp.net"))?;
        store.connection.execute_batch(
            "CREATE TRIGGER refuse BEFORE DELETE ON chats
             BEGIN SELECT RAISE(ABORT, 'no'); END;",
        )?;
        let backup = std::env::temp_dir().join(format!(
            "yayachats-chats-clear-test-{}.db",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&backup);
        let claim = store.claim_owner("2@s.whatsapp.net", false, |store| {
            store.backup_to(&backup)?;
            Ok(backup.clone())
        })?;
        assert!(matches!(
            claim,
            OwnerClaim::Kept {
                backup: Some(_),
                ..
            }
        ));
        assert!(store.has_account_data()?, "clear rolled back whole");
        assert_eq!(store.owner_jid()?.as_deref(), Some("1@s.whatsapp.net"));
        let _ = std::fs::remove_file(&backup);
        Ok(())
    }

    #[test]
    fn pairing_over_unnamed_non_empty_cache_backs_up_and_clears() -> rusqlite::Result<()> {
        let mut store = cache_with_everything(None)?;
        let backup = std::env::temp_dir().join(format!(
            "yayachats-chats-owner-test-{}.db",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&backup);
        let claim = store.claim_owner("2@s.whatsapp.net", false, |store| {
            store.backup_to(&backup)?;
            Ok(backup.clone())
        })?;
        assert!(matches!(claim, OwnerClaim::Claimed { cleared: Some(_) }));
        assert!(!store.has_account_data()?);
        assert_eq!(store.owner_jid()?.as_deref(), Some("2@s.whatsapp.net"));
        // The backup is a readable copy of what was cleared.
        let backed = ChatStore::open(&backup)?;
        assert!(backed.has_account_data()?);
        let _ = std::fs::remove_file(&backup);
        Ok(())
    }

    #[test]
    fn seeding_names_linked_account_over_its_legacy_cache() -> rusqlite::Result<()> {
        let mut store = cache_with_everything(None)?;
        assert!(store.seed_owner("1@s.whatsapp.net")?);
        assert!(store.has_account_data()?, "seeding clears nothing");
        assert!(!store.seed_owner("2@s.whatsapp.net")?);
        Ok(())
    }

    #[test]
    fn a_tombstone_round_trips_and_a_resurrection_clears_it() -> rusqlite::Result<()> {
        let mut store = ChatStore::in_memory()?;
        let mut book = ChatBook::default();
        let chat = ChatId::new("a@s.whatsapp.net");
        let preview = |text: &str, sent_at: i64| Preview {
            kind: ContentKind::Text,
            text: text.into(),
            sent_at,
            from_me: false,
            author: None,
            author_id: None,
            id: None,
            delivery: None,
            deleted: false,
        };
        book.apply(ChatChange::Message(chat.clone(), preview("hi", 50)));
        book.apply(ChatChange::Deleted(chat.clone(), CoveredAction::local(100)));
        let dirty = book.take_dirty();
        store.save(&book, &dirty)?;
        assert_eq!(store.chat_count()?, 0);

        // Across a restart the tombstone still blocks the
        // setting replay, and an old message besides.
        let mut restored = store.load()?;
        assert_eq!(restored.deleted_at(&chat), Some(100));
        restored.apply(ChatChange::Muted(chat.clone(), Some(Mute::Forever)));
        restored.apply(ChatChange::Message(chat.clone(), preview("old", 90)));
        assert!(restored.get(&chat).is_none());

        // Newer activity brings the chat back, and saving
        // that clears the persisted tombstone with it.
        restored.apply(ChatChange::Message(chat.clone(), preview("new", 101)));
        assert!(restored.get(&chat).is_some());
        assert_eq!(restored.deleted_at(&chat), None);
        let dirty = restored.take_dirty();
        store.save(&restored, &dirty)?;
        let reloaded = store.load()?;
        assert!(reloaded.get(&chat).is_some());
        assert_eq!(reloaded.deleted_at(&chat), None);
        Ok(())
    }

    #[test]
    fn a_lone_tombstone_is_account_data_and_clears_with_it() -> rusqlite::Result<()> {
        let mut store = ChatStore::in_memory()?;
        let mut book = ChatBook::default();
        // Deleted before it was ever listed: no row, only the
        // tombstone, and it is the account's data all the
        // same — a different account's pairing must back it
        // up and clear it, not inherit the deletion.
        book.apply(ChatChange::Deleted(
            ChatId::new("a@s.whatsapp.net"),
            CoveredAction::local(100),
        ));
        let dirty = book.take_dirty();
        store.save(&book, &dirty)?;
        assert!(store.has_account_data()?);
        store.clear()?;
        assert!(!store.has_account_data()?);
        assert_eq!(
            store.load()?.deleted_at(&ChatId::new("a@s.whatsapp.net")),
            None
        );
        Ok(())
    }

    #[test]
    fn deleted_chats_survives_version_skew() -> rusqlite::Result<()> {
        // A cache from a build with differently numbered
        // migrations: user_version past ours, the tombstone
        // table absent. Opening creates it, and the cache
        // loads and saves tombstones as usual.
        let connection = Connection::open_in_memory()?;
        connection.execute_batch(&format!(
            "{} PRAGMA user_version = 99;",
            MIGRATIONS[..MIGRATIONS.len() - 1].join(" ")
        ))?;
        let mut store = ChatStore::init(connection)?;
        let mut book = store.load()?;
        let chat = ChatId::new("a@s.whatsapp.net");
        book.apply(ChatChange::Deleted(chat.clone(), CoveredAction::local(100)));
        let dirty = book.take_dirty();
        store.save(&book, &dirty)?;
        assert_eq!(store.load()?.deleted_at(&chat), Some(100));
        Ok(())
    }
}
