use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use natizap_protocol::{ChatId, ContentKind, Forwarding, Media, Unread};
use rusqlite::types::Value;
use rusqlite::{Connection, OpenFlags, TransactionBehavior, params, params_from_iter};

use crate::message::{
    Delivery, Message, MessageChange, NoteKind, PinNotice, Reaction, SystemNote, ViewOnce,
};

/// Deletes files a deleted-for-everyone message left behind, once
/// the store no longer names them. A file already gone is fine; one
/// that refuses is logged, and its recorded path is already cleared
/// so it is not downloaded again.
fn remove_deleted_files(files: &[PathBuf]) {
    for file in files {
        match std::fs::remove_file(file) {
            Ok(()) => {
                tracing::info!("deleted message file removed from this computer");
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                tracing::warn!(%error, file = %file.display(), "could not delete a deleted message file");
            }
        }
    }
}

/// Schema history: `MIGRATIONS[n]` upgrades a store from version `n` to
/// `n + 1`. Stores are migrated, never rebuilt: WhatsApp sends the history
/// only once, right after linking, so a dropped store cannot be refilled.
const MIGRATIONS: &[&str] = &[
    "CREATE TABLE messages (
        chat TEXT NOT NULL,
        id TEXT NOT NULL,
        from_me INTEGER NOT NULL,
        sender TEXT,
        author TEXT,
        sent_at INTEGER NOT NULL,
        kind TEXT NOT NULL,
        text TEXT,
        edited INTEGER NOT NULL,
        deleted INTEGER NOT NULL,
        delivery TEXT NOT NULL,
        PRIMARY KEY (chat, id)
    );
    CREATE INDEX messages_by_time ON messages (chat, sent_at);",
    "ALTER TABLE messages ADD COLUMN quoted_id TEXT;
    ALTER TABLE messages ADD COLUMN quoted_sender TEXT;
    ALTER TABLE messages ADD COLUMN quoted_summary TEXT;",
    // `reactor` is empty for this account's own reaction.
    "CREATE TABLE reactions (
        message_id TEXT NOT NULL,
        reactor TEXT NOT NULL,
        emoji TEXT NOT NULL,
        PRIMARY KEY (message_id, reactor)
    );",
    "ALTER TABLE messages ADD COLUMN media_mime TEXT;
    ALTER TABLE messages ADD COLUMN media_name TEXT;
    ALTER TABLE messages ADD COLUMN media_size INTEGER;
    ALTER TABLE messages ADD COLUMN media_width INTEGER;
    ALTER TABLE messages ADD COLUMN media_height INTEGER;
    ALTER TABLE messages ADD COLUMN media_seconds INTEGER;
    ALTER TABLE messages ADD COLUMN media_thumbnail BLOB;
    ALTER TABLE messages ADD COLUMN media_direct_path TEXT;
    ALTER TABLE messages ADD COLUMN media_key BLOB;
    ALTER TABLE messages ADD COLUMN media_sha256 BLOB;
    ALTER TABLE messages ADD COLUMN media_enc_sha256 BLOB;
    ALTER TABLE messages ADD COLUMN media_file TEXT;",
    "ALTER TABLE messages ADD COLUMN media_waveform BLOB;",
    "ALTER TABLE messages ADD COLUMN media_poster TEXT;",
    "ALTER TABLE messages ADD COLUMN media_hd_thumbnail_path TEXT;
    ALTER TABLE messages ADD COLUMN media_hd_thumbnail_sha256 BLOB;
    ALTER TABLE messages ADD COLUMN media_hd_thumbnail_enc_sha256 BLOB;",
    "ALTER TABLE messages ADD COLUMN starred INTEGER NOT NULL DEFAULT 0;",
    "ALTER TABLE messages ADD COLUMN pinned_until INTEGER;",
    "ALTER TABLE messages ADD COLUMN sender_phone TEXT;",
    "ALTER TABLE messages ADD COLUMN extra TEXT;",
    "ALTER TABLE messages ADD COLUMN forwarding INTEGER;",
    "ALTER TABLE messages ADD COLUMN media_pages INTEGER;",
    // Stills taken before videos were turned upright show phone videos
    // sideways; forgetting them makes them again, upright.
    "UPDATE messages SET media_poster = NULL WHERE kind = 'Video';",
    "ALTER TABLE messages ADD COLUMN link_url TEXT;
     ALTER TABLE messages ADD COLUMN link_title TEXT;
     ALTER TABLE messages ADD COLUMN link_description TEXT;
     ALTER TABLE messages ADD COLUMN link_thumbnail BLOB;",
    // `voter` is empty for this account's own vote; `options` holds one
    // chosen option per line, none when the vote was taken back.
    "ALTER TABLE messages ADD COLUMN secret BLOB;
     CREATE TABLE votes (
        poll_id TEXT NOT NULL,
        voter TEXT NOT NULL,
        options TEXT NOT NULL,
        cast_at INTEGER NOT NULL,
        PRIMARY KEY (poll_id, voter)
    );",
    // A full-text index of every message's text, for search. Trigrams
    // find any run of three or more characters, mid-word and in any
    // language, folding case; the triggers keep it in step with every
    // write, edits and deletions included.
    "CREATE VIRTUAL TABLE messages_fts USING fts5(
        text, content = 'messages', content_rowid = 'rowid', tokenize = 'trigram'
     );
     CREATE TRIGGER messages_fts_insert AFTER INSERT ON messages BEGIN
        INSERT INTO messages_fts (rowid, text) VALUES (new.rowid, new.text);
     END;
     CREATE TRIGGER messages_fts_delete AFTER DELETE ON messages BEGIN
        INSERT INTO messages_fts (messages_fts, rowid, text)
            VALUES ('delete', old.rowid, old.text);
     END;
     CREATE TRIGGER messages_fts_update AFTER UPDATE OF text ON messages BEGIN
        INSERT INTO messages_fts (messages_fts, rowid, text)
            VALUES ('delete', old.rowid, old.text);
        INSERT INTO messages_fts (rowid, text) VALUES (new.rowid, new.text);
     END;
     INSERT INTO messages_fts (messages_fts) VALUES ('rebuild');",
    // Stars arrive with the account state, often before the history that
    // holds their messages: kept here, they reach a message once it is.
    "CREATE TABLE stars (id TEXT PRIMARY KEY, starred INTEGER NOT NULL);
     CREATE TRIGGER messages_star_kept AFTER INSERT ON messages
     WHEN EXISTS (SELECT 1 FROM stars WHERE id = new.id) BEGIN
        UPDATE messages SET starred = (SELECT starred FROM stars WHERE id = new.id)
            WHERE rowid = new.rowid;
     END;",
    // Calls that rang here were filed with the length WhatsApp sends when
    // one ends, in milliseconds, taken for seconds, as the call history
    // kept them (see natizap-calls' store, which makes the same repair on
    // the same grounds: over three hours, a length cannot be in seconds).
    // `extra` reads `call<TAB>1<TAB><outcome><TAB><length>`.
    "UPDATE messages SET extra =
        substr(extra, 1, 7 + instr(substr(extra, 8), char(9)))
        || ((CAST(substr(extra, 8 + instr(substr(extra, 8), char(9))) AS INTEGER) + 500) / 1000)
     WHERE extra LIKE 'call' || char(9) || '1' || char(9) || '%'
        AND CAST(substr(extra, 8 + instr(substr(extra, 8), char(9))) AS INTEGER) > 10800;",
    // What was written in a chat and not sent, so it outlives a restart.
    "CREATE TABLE drafts (chat TEXT PRIMARY KEY, text TEXT NOT NULL);",
    // Messages written to go out later, kept until they do.
    "CREATE TABLE scheduled (
        id TEXT PRIMARY KEY,
        chat TEXT NOT NULL,
        text TEXT NOT NULL,
        at INTEGER NOT NULL
    );",
    // Who got and who read each message this account sent, and when.
    "CREATE TABLE receipts (
        message_id TEXT NOT NULL,
        reader TEXT NOT NULL,
        delivered_at INTEGER,
        read_at INTEGER,
        PRIMARY KEY (message_id, reader)
    );",
    // Texts saved under a short word, typed after a slash.
    "CREATE TABLE quick_replies (word TEXT PRIMARY KEY, text TEXT NOT NULL);",
    // The search index takes in documents' file names too, so a file is
    // found by its name.
    "DROP TRIGGER messages_fts_insert;
     DROP TRIGGER messages_fts_delete;
     DROP TRIGGER messages_fts_update;
     DROP TABLE messages_fts;
     CREATE VIRTUAL TABLE messages_fts USING fts5(
        text, media_name, content = 'messages', content_rowid = 'rowid', tokenize = 'trigram'
     );
     CREATE TRIGGER messages_fts_insert AFTER INSERT ON messages BEGIN
        INSERT INTO messages_fts (rowid, text, media_name)
            VALUES (new.rowid, new.text, new.media_name);
     END;
     CREATE TRIGGER messages_fts_delete AFTER DELETE ON messages BEGIN
        INSERT INTO messages_fts (messages_fts, rowid, text, media_name)
            VALUES ('delete', old.rowid, old.text, old.media_name);
     END;
     CREATE TRIGGER messages_fts_update AFTER UPDATE OF text, media_name ON messages BEGIN
        INSERT INTO messages_fts (messages_fts, rowid, text, media_name)
            VALUES ('delete', old.rowid, old.text, old.media_name);
        INSERT INTO messages_fts (rowid, text, media_name)
            VALUES (new.rowid, new.text, new.media_name);
     END;
     INSERT INTO messages_fts (messages_fts) VALUES ('rebuild');",
    // What voice notes say, as the speech model heard them.
    "CREATE TABLE transcripts (message_id TEXT PRIMARY KEY, text TEXT NOT NULL);",
    // Messages the user asked to be reminded of, kept until it rings.
    "CREATE TABLE reminders (
        message_id TEXT PRIMARY KEY,
        chat TEXT NOT NULL,
        summary TEXT NOT NULL,
        at INTEGER NOT NULL
    );",
    // The words read in photos, folded to small letters without accents,
    // which is how they are looked up.
    "CREATE TABLE photo_text (message_id TEXT PRIMARY KEY, folded TEXT NOT NULL);",
    // Photos, videos and voice messages that open only once, and where
    // each stands (`ViewOnce::code`).
    "ALTER TABLE messages ADD COLUMN view_once INTEGER;",
    // Videos that play as GIFs, and the GIFs the user keeps among
    // favorites, on this computer alone, newest first.
    "ALTER TABLE messages ADD COLUMN media_gif INTEGER;
     CREATE TABLE gif_favorites (message_id TEXT PRIMARY KEY, at INTEGER NOT NULL);",
    // Video notes: short round videos, played inside a circle.
    "ALTER TABLE messages ADD COLUMN media_round INTEGER;",
    // Scheduled messages and reminders that come round again: daily,
    // weekly or monthly, empty for once.
    "ALTER TABLE scheduled ADD COLUMN repeat TEXT;
     ALTER TABLE reminders ADD COLUMN repeat TEXT;",
    // A sticker's sound, a separate audio file beside the sticker image:
    // where it lives on WhatsApp's servers and what decrypts it.
    "ALTER TABLE messages ADD COLUMN sound_mime TEXT;
     ALTER TABLE messages ADD COLUMN sound_size INTEGER;
     ALTER TABLE messages ADD COLUMN sound_seconds INTEGER;
     ALTER TABLE messages ADD COLUMN sound_direct_path TEXT;
     ALTER TABLE messages ADD COLUMN sound_key BLOB;
     ALTER TABLE messages ADD COLUMN sound_sha256 BLOB;
     ALTER TABLE messages ADD COLUMN sound_enc_sha256 BLOB;",
    // An attachment deleted on the storage page: remembered, so it
    // does not download again on its own after a restart and undo
    // the cleanup. Asking for it in its chat fetches it again and
    // clears this (see `save_media`).
    "ALTER TABLE messages ADD COLUMN media_forgotten INTEGER;",
    // Photo drafts: files staged and kept for later, indexed here and
    // copied under `drafts/<id>/` beside the store.
    "CREATE TABLE IF NOT EXISTS photo_drafts (
        id TEXT PRIMARY KEY,
        chat TEXT NOT NULL,
        created_at INTEGER NOT NULL,
        as_document INTEGER NOT NULL,
        view_once INTEGER NOT NULL
     );
     CREATE TABLE IF NOT EXISTS photo_draft_files (
        draft_id TEXT NOT NULL,
        place INTEGER NOT NULL,
        name TEXT NOT NULL,
        stored TEXT NOT NULL,
        caption TEXT NOT NULL,
        PRIMARY KEY (draft_id, place)
     );",
    // Messages translated on this computer, by the language translated
    // into, so each is translated once. The column is `into_lang`, not
    // `into`: INTO is reserved in SQLite and a table using it fails to
    // create, which broke opening the whole store in batch 6.
    "CREATE TABLE IF NOT EXISTS translations (
        message_id TEXT NOT NULL,
        into_lang TEXT NOT NULL,
        from_lang TEXT,
        text TEXT NOT NULL,
        PRIMARY KEY (message_id, into_lang)
    );",
    // Whose history this store holds: linked account's phone JID,
    // no device part. LoggedOut never clears; only a pairing whose
    // JID differs from the owner's does (after backup), so a relink
    // of the same account keeps everything.
    "CREATE TABLE IF NOT EXISTS owner (jid TEXT PRIMARY KEY);",
    // Different account whose history could not be backed up and
    // cleared: kept so a later start/reconnect retries the claim
    // instead of seeding over the previous account's rows.
    "CREATE TABLE IF NOT EXISTS owner_blocked (jid TEXT PRIMARY KEY);",
    // A received view-once message filed first as the phone-only
    // placeholder (`ViewOnce::OnPhone`, code 3) kept that state even
    // when its sealed content arrived after and filled the media
    // columns, so it could never open here. Where the media is
    // actually here, it stands sealed (code 1) again.
    "UPDATE messages SET view_once = 1
     WHERE view_once = 3 AND from_me = 0
       AND media_direct_path IS NOT NULL AND media_direct_path <> ''
       AND media_key IS NOT NULL AND length(media_key) > 0;",
    // Every message pinned for everyone, and when: a chat may hold
    // several at once, and the bar cycles them newest pin first, so
    // the pin's own time is kept, not only when it runs out. Pins
    // arrive with the account state, often before the history that
    // holds their messages: kept here, they reach a message once it
    // is, as stars do. `pin_notices` is the system entry each pin
    // and unpin leaves standing in its chat.
    "CREATE TABLE IF NOT EXISTS pins (
        id TEXT PRIMARY KEY,
        pinned_until INTEGER,
        pinned_at INTEGER NOT NULL
     );
     INSERT OR IGNORE INTO pins (id, pinned_until, pinned_at)
        SELECT id, pinned_until, 0 FROM messages
        WHERE pinned_until IS NOT NULL;
     CREATE TRIGGER messages_pin_kept AFTER INSERT ON messages
     WHEN EXISTS (SELECT 1 FROM pins WHERE id = new.id) BEGIN
        UPDATE messages SET pinned_until =
            (SELECT pinned_until FROM pins WHERE id = new.id)
            WHERE rowid = new.rowid;
     END;
     CREATE TABLE IF NOT EXISTS pin_notices (
        chat TEXT NOT NULL,
        message_id TEXT NOT NULL,
        at INTEGER NOT NULL,
        pinned INTEGER NOT NULL,
        by_me INTEGER NOT NULL,
        actor TEXT,
        PRIMARY KEY (chat, message_id, at, pinned)
     );
     CREATE INDEX pin_notices_by_chat ON pin_notices (chat, at);",
    // View-once rows still stuck as the phone-only placeholder
    // although their content is here: filed under the chat's other
    // address (LID vs phone) the sealed copy never met the stub,
    // and a downloaded file beside the stub was ignored. A stub
    // whose media can be fetched, or whose file already downloaded,
    // stands sealed; a stub shadowed by a sealed or opened copy of
    // the same message under another address goes.
    "DELETE FROM messages
     WHERE view_once = 3 AND from_me = 0
       AND EXISTS (SELECT 1 FROM messages AS kept
                   WHERE kept.id = messages.id
                     AND kept.chat <> messages.chat
                     AND kept.view_once IN (1, 2));
     UPDATE messages SET view_once = 1
     WHERE view_once = 3 AND from_me = 0
       AND media_direct_path IS NOT NULL AND media_direct_path <> ''
       AND ((media_key IS NOT NULL AND length(media_key) > 0)
            OR (media_file IS NOT NULL AND media_file <> ''));",
    // When each draft last changed, so the chat list can order a chat
    // with a draft by that time, as if a message had been sent then.
    // Drafts kept before this have no known time and stay in place.
    "ALTER TABLE drafts ADD COLUMN updated_at INTEGER NOT NULL DEFAULT 0;",
    // The same stamp for a media draft: when its files or captions
    // last changed, so its chat lifts and shows the draft in the list
    // like a text one. Drafts kept before this stamp from when they
    // were saved, which every keeping used to overwrite.
    "ALTER TABLE photo_drafts ADD COLUMN updated_at INTEGER NOT NULL DEFAULT 0;
     UPDATE photo_drafts SET updated_at = created_at WHERE updated_at = 0;",
    // The group changes WhatsApp reported while this account was
    // linked, standing in their chat's timeline: a rename, people
    // added or removed, a setting changed. Kept here, not as a
    // message: nothing was said, so nothing counts as unread, nothing
    // rings, and the chat's preview does not become "you changed the
    // group name".
    "CREATE TABLE IF NOT EXISTS system_notes (
        chat TEXT NOT NULL,
        id TEXT NOT NULL,
        at INTEGER NOT NULL,
        kind TEXT NOT NULL,
        actor TEXT,
        actor_is_me INTEGER NOT NULL,
        people TEXT,
        people_are_me INTEGER NOT NULL,
        old_text TEXT,
        new_text TEXT,
        setting TEXT,
        PRIMARY KEY (chat, id)
     );
     CREATE INDEX system_notes_by_chat ON system_notes (chat, at);",
    // Opening a chat reads its newest rows ordered by sent_at
    // then id (the primary key's second column); SQLite refuses
    // an index on rowid itself, and the old (chat, sent_at)
    // index left it sorting ties. This index answers the order
    // whole. A store that failed the rowid form never created
    // that index and its version never advanced, so replacing
    // the step here lets it open untouched.
    "DROP INDEX IF EXISTS messages_by_time_rowid;
     CREATE INDEX IF NOT EXISTS messages_by_time_id
        ON messages (chat, sent_at DESC, id DESC);",
    // Attachments gone for good (the sender's phone no longer has
    // the file, or the hosts refused it after a re-upload ask and
    // the spaced retries ran out) and attachments resting between
    // spaced retries: remembered here, so the old-media scan, a
    // refresh and a restart never ask WhatsApp or a sender's
    // phone for the same dead file every minute. Being offline
    // or a re-upload timeout only rests a file, never marks it
    // gone. A landed file clears both (see `save_media`).
    "CREATE TABLE IF NOT EXISTS media_gone (
        message_id TEXT PRIMARY KEY,
        at INTEGER NOT NULL
     );
     CREATE TABLE IF NOT EXISTS media_retry (
        message_id TEXT PRIMARY KEY,
        attempts INTEGER NOT NULL,
        next_at INTEGER NOT NULL
     );",
    // Message stanzas the server nacked after taking them: the
    // send answered Ok (it returns on transport write, before the
    // ack), so the nack is remembered here by real id. It can land
    // before acceptance renames the local row onto that id; the
    // rename then settles failed, not sent. Cleared once applied.
    "CREATE TABLE IF NOT EXISTS nacked (
        message_id TEXT PRIMARY KEY,
        code TEXT NOT NULL,
        at INTEGER NOT NULL
     );",
    // Id-alone lookups are everywhere (accepted/rejected/nacked
    // settle, edits, deletions, reactions, forgotten check): with
    // only the (chat, id) primary key each one scanned the whole
    // messages table, on the worker that also reads the open
    // chat, so a busy store delayed opening and sending alike.
    "CREATE INDEX IF NOT EXISTS messages_by_id ON messages (id);",
    // A note only this computer shows beside a file bubble
    // (fix263): in the message store, so a full backup carries
    // it and log out clears it with the account; never sent.
    "ALTER TABLE messages ADD COLUMN local_note TEXT;",
    // Sent separately by choice (fix607): this computer never
    // folds such a picture into an album bubble. Local only,
    // like the note above; never sent to WhatsApp.
    "ALTER TABLE messages ADD COLUMN separate INTEGER NOT NULL DEFAULT 0;",
    // The Album/Separately choice kept with a photo draft
    // (fix607), as its quality already is.
    "ALTER TABLE photo_drafts ADD COLUMN separately INTEGER NOT NULL DEFAULT 0;",
];

/// Every table holding one account's data: what a different
/// account's pairing clears and what counts as non-empty. The
/// `owner`/`owner_blocked` tables name whose data it is.
const ACCOUNT_TABLES: &[&str] = &[
    "messages",
    "reactions",
    "votes",
    "stars",
    "pins",
    "pin_notices",
    "system_notes",
    "drafts",
    "scheduled",
    "receipts",
    "quick_replies",
    "transcripts",
    "reminders",
    "photo_text",
    "gif_favorites",
    "photo_draft_files",
    "photo_drafts",
    "translations",
    "media_gone",
    "media_retry",
    "nacked",
    "topics",
    "topic_messages",
];

/// A migration whose table/column/index a differently numbered
/// build already created: safe to skip, the schema is there.
fn already_applied(error: &rusqlite::Error) -> bool {
    let text = error.to_string();
    text.contains("already exists") || text.contains("duplicate column")
}

/// How claiming the store for a paired account went.
#[derive(Debug)]
pub(crate) enum OwnerClaim {
    /// Paired account owns it; `cleared` is set when previous
    /// history was cleared, holding its backup — or `None`
    /// inside when an explicit log out asked for the deletion,
    /// so no `.bak` copy was made at all.
    Claimed { cleared: Option<Option<PathBuf>> },
    /// Previous rows still in store under old owner: backup/clear
    /// failed, nothing may be shown/filed as the paired account's.
    Kept {
        owner: Option<String>,
        backup: Option<PathBuf>,
        error: String,
    },
    /// Rows backed up and cleared but naming new owner failed;
    /// store empty/safe, naming retries next claim.
    ClearedUnnamed {
        backup: Option<PathBuf>,
        error: String,
    },
}

/// One recorded media file and what names its download folder.
#[derive(Debug, Clone)]
pub(crate) struct MediaLocation {
    pub(crate) chat: ChatId,
    pub(crate) id: String,
    pub(crate) from_me: bool,
    pub(crate) sent_at: i64,
    pub(crate) kind: ContentKind,
    pub(crate) view_once: bool,
    pub(crate) name: Option<String>,
    pub(crate) file: PathBuf,
    /// Who sent it, in a group: their folder in `Download` is named
    /// by this.
    pub(crate) sender: Option<ChatId>,
    /// Their phone-number address, when WhatsApp sent one beside a
    /// LID, so one person's files land in one folder rather than
    /// one for the LID and one for the number.
    pub(crate) sender_phone: Option<ChatId>,
}

// fix555 SQLCipher key: random 32-byte key in messages.db.key,
// DPAPI-protected for this Windows account; backup packs it raw
// (RAW1:) inside the password-sealed archive, restore rewraps.
pub(crate) fn db_key(path: &Path) -> rusqlite::Result<String> {
    let key_path = path.with_extension("db.key");
    // The log and its backlog open a fresh store at once: the key
    // file is created atomically, so every opener reads the one
    // key that encrypts the store instead of each generating its
    // own and overwriting the others' (file is not a database).
    for _ in 0..50 {
        if let Ok(bytes) = std::fs::read(&key_path) {
            if let Some(raw) = bytes.strip_prefix(b"RAW1:") {
                let hex = String::from_utf8_lossy(raw).trim().to_owned();
                let _ = std::fs::write(&key_path, dpapi_protect(hex.as_bytes()));
                return Ok(hex);
            }
            if let Some(raw) = dpapi_unprotect(&bytes) {
                let hex = String::from_utf8_lossy(&raw).trim().to_owned();
                if hex.len() == 64 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
                    return Ok(hex);
                }
            }
            // Non-Windows/dev: raw hex file.
            let text = String::from_utf8_lossy(&bytes).trim().to_owned();
            if text.len() == 64 && text.chars().all(|c| c.is_ascii_hexdigit()) {
                return Ok(text);
            }
            if bytes.is_empty() {
                // Another opener created it and is writing still.
                std::thread::sleep(Duration::from_millis(10));
                continue;
            }
            return Err(rusqlite::Error::ToSqlConversionFailure(Box::new(
                std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "messages.db.key cannot be unprotected for this Windows account",
                ),
            )));
        }
        let mut raw = [0u8; 32];
        getrandom::fill(&mut raw).map_err(|e| {
            rusqlite::Error::ToSqlConversionFailure(Box::new(std::io::Error::other(
                e.to_string(),
            )))
        })?;
        let hex: String = raw.iter().map(|b| format!("{b:02x}")).collect();
        if let Some(parent) = key_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        use std::io::Write as _;
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&key_path)
        {
            Ok(mut file) => {
                file.write_all(&dpapi_protect(hex.as_bytes()))
                    .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
                return Ok(hex);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(rusqlite::Error::ToSqlConversionFailure(Box::new(error)));
            }
        }
    }
    Err(rusqlite::Error::ToSqlConversionFailure(Box::new(
        std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "messages.db.key stayed unwritten by another opener",
        ),
    )))
}
// fix559b: a plaintext store still carries the SQLite header; an
// encrypted SQLCipher store (random salt) and a new empty file do not.
fn is_plaintext(path: &Path) -> bool {
    use std::io::Read;
    let mut header = [0u8; 16];
    std::fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut header))
        .is_ok_and(|()| &header == b"SQLite format 3\0")
}
pub(crate) fn apply_key(connection: &Connection, path: &Path) -> rusqlite::Result<()> {
    // Plaintext store not converted yet (read-only opens, backup
    // snapshot): readable as-is; MessageStore::open converts it
    // with sqlcipher_export() (fix559b). PRAGMA rekey cannot encrypt
    // a plaintext database, it only rekeys an encrypted one.
    if is_plaintext(path) {
        return Ok(());
    }
    let key = db_key(path)?;
    connection.execute_batch(&format!("PRAGMA key = \"x'{key}'\";"))?;
    // Wrong key or corrupt store: fail here instead of opening empty.
    connection.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get::<_, i64>(0))?;
    Ok(())
}

// fix559b: convert a plaintext messages.db (from before fix555) to
// SQLCipher. PRAGMA rekey refuses plaintext, so export into an
// encrypted copy with sqlcipher_export(), verify it (integrity,
// table count, user_version), swap it in keeping the plaintext as
// backup until the swapped file verifies, then drop the backup so
// no readable copy is left behind. Any failure leaves the original
// plaintext store untouched or restored.
pub(crate) fn ensure_encrypted(path: &Path) -> rusqlite::Result<()> {
    if !is_plaintext(path) {
        return Ok(());
    }
    let key = db_key(path)?;
    let tmp = path.with_extension("db.encrypted.tmp");
    let backup = path.with_extension("db.plaintext.bak");
    let io = |error: std::io::Error| rusqlite::Error::ToSqlConversionFailure(Box::new(error));
    let sidecar = |base: &Path, suffix: &str| {
        std::path::PathBuf::from(format!("{}{suffix}", base.display()))
    };
    // Stale temp from a crashed conversion: the plaintext original is
    // still intact, so the temp is safe to drop.
    for stale in [tmp.clone(), sidecar(&tmp, "-wal"), sidecar(&tmp, "-shm")] {
        let _ = std::fs::remove_file(stale);
    }
    let (tables, user_version) = {
        let source = Connection::open(path)?;
        source.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        let tables: i64 =
            source.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get(0))?;
        let user_version: i64 = source.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        let application_id: i64 =
            source.query_row("PRAGMA application_id", [], |r| r.get(0))?;
        let target = tmp.to_string_lossy().replace('\'', "''");
        source.execute_batch(&format!(
            "ATTACH DATABASE '{target}' AS encrypted KEY \"x'{key}'\";\
             SELECT sqlcipher_export('encrypted');\
             PRAGMA encrypted.user_version = {user_version};\
             PRAGMA encrypted.application_id = {application_id};\
             DETACH DATABASE encrypted;"
        ))?;
        (tables, user_version)
    };
    // Verify the encrypted copy before touching the original.
    let verify = |candidate: &Path| -> rusqlite::Result<()> {
        let check = Connection::open(candidate)?;
        check.execute_batch(&format!("PRAGMA key = \"x'{key}'\";"))?;
        let integrity: String = check.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
        let count: i64 =
            check.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get(0))?;
        let version: i64 = check.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if integrity != "ok" || count != tables || version != user_version {
            return Err(io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "encrypted copy of messages.db failed verification",
            )));
        }
        Ok(())
    };
    if let Err(error) = verify(&tmp) {
        let _ = std::fs::remove_file(&tmp);
        return Err(error);
    }
    for stale in [sidecar(&tmp, "-wal"), sidecar(&tmp, "-shm")] {
        let _ = std::fs::remove_file(stale);
    }
    let _ = std::fs::remove_file(&backup);
    std::fs::rename(path, &backup).map_err(io)?;
    if let Err(error) = std::fs::rename(&tmp, path) {
        let _ = std::fs::rename(&backup, path);
        return Err(io(error));
    }
    // Plaintext WAL/SHM must never be replayed onto the encrypted
    // file; their contents were checkpointed and exported above.
    for stale in [sidecar(path, "-wal"), sidecar(path, "-shm")] {
        let _ = std::fs::remove_file(stale);
    }
    if let Err(error) = verify(path) {
        let _ = std::fs::remove_file(path);
        let _ = std::fs::rename(&backup, path);
        return Err(error);
    }
    // Verified encrypted in place: drop the plaintext backup.
    let _ = std::fs::remove_file(&backup);
    Ok(())
}
// fix556: safe windows-dpapi crate; workspace forbids unsafe.
fn dpapi_protect(data: &[u8]) -> Vec<u8> {
    #[cfg(windows)] { windows_dpapi::encrypt_data(data, windows_dpapi::Scope::User, None).unwrap_or_else(|_| data.to_vec()) }
    #[cfg(not(windows))] { data.to_vec() }
}
fn dpapi_unprotect(data: &[u8]) -> Option<Vec<u8>> {
    #[cfg(windows)] { windows_dpapi::decrypt_data(data, windows_dpapi::Scope::User, None).ok() }
    #[cfg(not(windows))] { Some(data.to_vec()) }
}

/// Every message natizap has seen, on disk.
#[derive(Debug)]
pub(crate) struct MessageStore {
    connection: Connection,
}

impl MessageStore {
    /// Opens the store at `path`, creating it if needed.
    pub(crate) fn open(path: &Path) -> rusqlite::Result<Self> {
        ensure_encrypted(path)?;
        let connection = Connection::open(path)?;
        apply_key(&connection, path)?;
        Self::init(connection)
    }

    /// Opens read-only, without migrating (WAL allows reading while
    /// the worker writes).
    pub(crate) fn open_readonly(path: &Path) -> rusqlite::Result<Self> {
        let connection = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        connection.busy_timeout(Duration::from_secs(5))?;
        apply_key(&connection, path)?;
        Ok(Self { connection })
    }

    /// For pure readers: read-only when the file is there, creating
    /// it when not; a previous account's kept rows (failed backup/
    /// clear) read as an error, never as the new account's.
    pub(crate) fn open_reading(path: &Path) -> rusqlite::Result<Self> {
        if crate::health::exposure_blocked(path) {
            return Err(rusqlite::Error::ToSqlConversionFailure(Box::new(
                std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "the store holds a previous account's messages, kept untouched after a failed backup or clear",
                ),
            )));
        }
        if path.exists() {
            Self::open_readonly(path)
        } else {
            Self::open(path)
        }
    }

    /// JID of the account whose history this holds, when named.
    pub(crate) fn owner_jid(&self) -> rusqlite::Result<Option<String>> {
        self.connection
            .query_row("SELECT jid FROM owner LIMIT 1", [], |r| r.get(0))
            .map(Some)
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                e => Err(e),
            })
    }

    /// Names `jid` owner, one transaction (never ownerless midway).
    pub(crate) fn set_owner_jid(&mut self, jid: &str) -> rusqlite::Result<()> {
        let tx = self.connection.transaction()?;
        tx.execute_batch("DELETE FROM owner;")?;
        tx.execute("INSERT INTO owner (jid) VALUES (?1)", [jid])?;
        tx.commit()
    }

    /// JID whose claim is blocked waiting to retry, when any.
    pub(crate) fn blocked_jid(&self) -> rusqlite::Result<Option<String>> {
        self.connection
            .query_row("SELECT jid FROM owner_blocked LIMIT 1", [], |r| r.get(0))
            .map(Some)
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                e => Err(e),
            })
    }

    fn set_blocked_jid(&mut self, jid: Option<&str>) -> rusqlite::Result<()> {
        let tx = self.connection.transaction()?;
        tx.execute_batch("DELETE FROM owner_blocked;")?;
        if let Some(jid) = jid {
            tx.execute("INSERT INTO owner_blocked (jid) VALUES (?1)", [jid])?;
        }
        tx.commit()
    }

    /// Whether any account table holds a row.
    pub(crate) fn has_account_data(&self) -> rusqlite::Result<bool> {
        let checks = ACCOUNT_TABLES
            .iter()
            .map(|t| format!("EXISTS (SELECT 1 FROM {t})"))
            .collect::<Vec<_>>()
            .join(" OR ");
        self.connection
            .query_row(&format!("SELECT {checks}"), [], |r| r.get(0))
    }

    /// Seeds owner from already-linked account (pre-owner installs):
    /// only while unnamed and no blocked claim waits. True if seeded.
    pub(crate) fn seed_owner(&mut self, linked: &str) -> rusqlite::Result<bool> {
        if self.owner_jid()?.is_some()
            || self.blocked_jid()?.is_some_and(|blocked| blocked != linked)
        {
            return Ok(false);
        }
        self.set_owner_jid(linked)?;
        self.set_blocked_jid(None)?;
        Ok(true)
    }

    /// Claims store for paired `linked` (phone JID, no device part):
    /// same account keeps everything; different account — or any
    /// over a non-empty unnamed store — is named only after previous
    /// rows are backed up whole and cleared. On backup/clear failure
    /// rows and old owner stay, claim remembered blocked for retry.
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
            self.set_blocked_jid(None)?;
            return Ok(OwnerClaim::Claimed { cleared: None });
        }
        if !self.has_account_data()? {
            return match self.set_owner_jid(linked) {
                Ok(()) => {
                    self.set_blocked_jid(None)?;
                    Ok(OwnerClaim::Claimed { cleared: None })
                }
                Err(error) => {
                    let _ = self.set_blocked_jid(Some(linked));
                    Ok(OwnerClaim::Kept {
                        owner,
                        backup: None,
                        error: error.to_string(),
                    })
                }
            };
        }
        let backup = if explicit_logout {
            None
        } else {
            match backup(self) {
                Ok(b) => Some(b),
                Err(error) => {
                    let _ = self.set_blocked_jid(Some(linked));
                    return Ok(OwnerClaim::Kept {
                        owner,
                        backup: None,
                        error: error.to_string(),
                    });
                }
            }
        };
        if let Err(error) = self.clear() {
            let _ = self.set_blocked_jid(Some(linked));
            return Ok(OwnerClaim::Kept {
                owner,
                backup,
                error: error.to_string(),
            });
        }
        match self.set_owner_jid(linked) {
            Ok(()) => {
                self.set_blocked_jid(None)?;
                Ok(OwnerClaim::Claimed {
                    cleared: Some(backup),
                })
            }
            Err(error) => {
                let _ = self.set_blocked_jid(Some(linked));
                Ok(OwnerClaim::ClearedUnnamed {
                    backup,
                    error: error.to_string(),
                })
            }
        }
    }

    /// Consistent whole-store snapshot to `path` (must not exist):
    /// backup before a different account's pairing clears.
    pub(crate) fn backup_to(&self, path: &Path) -> rusqlite::Result<()> {
        self.connection
            .execute("VACUUM INTO ?1", [path.to_string_lossy().as_ref()])
            .map(drop)
    }

    /// A store that lives only as long as the process.
    pub(crate) fn in_memory() -> rusqlite::Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut connection: Connection) -> rusqlite::Result<Self> {
        // The log and its backlog open the store at once on a first run:
        // the version is read and the migrations run under one write lock,
        // which the other waits for, or both would migrate.
        connection.busy_timeout(Duration::from_secs(10))?;
        let migrating = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: i64 = migrating.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        let applied = usize::try_from(version).unwrap_or(0);
        for (from, migration) in MIGRATIONS.iter().enumerate().skip(applied) {
            // Version skew: a build whose migration list numbered
            // differently may already have applied a later table or
            // column while user_version still points before it
            // (owner already exists). That step is done, not fatal:
            // skip it and move the version on. The file and its
            // history are never deleted or rebuilt.
            match migrating.execute_batch(migration) {
                Ok(()) => {}
                Err(error) if already_applied(&error) => {
                    tracing::warn!(%error, from, "migration already applied, skipping");
                }
                Err(error) => return Err(error),
            }
            migrating.execute_batch(&format!("PRAGMA user_version = {};", from + 1))?;
        }
        migrating.commit()?;
        // Same skew the other way: version past these tables
        // without having them.
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS photo_drafts (
                id TEXT PRIMARY KEY,
                chat TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL DEFAULT 0,
                as_document INTEGER NOT NULL,
                view_once INTEGER NOT NULL,
                separately INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS photo_draft_files (
                draft_id TEXT NOT NULL,
                place INTEGER NOT NULL,
                name TEXT NOT NULL,
                stored TEXT NOT NULL,
                caption TEXT NOT NULL,
                PRIMARY KEY (draft_id, place)
             );
             CREATE TABLE IF NOT EXISTS translations (
                message_id TEXT NOT NULL,
                into_lang TEXT NOT NULL,
                from_lang TEXT,
                text TEXT NOT NULL,
                PRIMARY KEY (message_id, into_lang)
             );
             CREATE TABLE IF NOT EXISTS owner (jid TEXT PRIMARY KEY);
             CREATE TABLE IF NOT EXISTS owner_blocked (jid TEXT PRIMARY KEY);
             CREATE TABLE IF NOT EXISTS thumb_trim (
                at INTEGER NOT NULL,
                vacuum_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS media_gone (
                message_id TEXT PRIMARY KEY,
                at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS media_retry (
                message_id TEXT PRIMARY KEY,
                attempts INTEGER NOT NULL,
                next_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS nacked (
                message_id TEXT PRIMARY KEY,
                code TEXT NOT NULL,
                at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS topics (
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
        )?;
        // The same skew, one column on: a store whose version ran past
        // the photo drafts' updated_at without the column gets it here,
        // stamped from when each draft was saved, rather than every
        // draft read failing on the missing column.
        let stamped: i64 = connection.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('photo_drafts')
             WHERE name = 'updated_at'",
            [],
            |row| row.get(0),
        )?;
        if stamped == 0 {
            connection.execute_batch(
                "ALTER TABLE photo_drafts
                     ADD COLUMN updated_at INTEGER NOT NULL DEFAULT 0;
                 UPDATE photo_drafts SET updated_at = created_at
                     WHERE updated_at = 0;",
            )?;
        }
        // And the fix607 columns the same way: a version-skewed
        // store missing either would fail every read naming it.
        for (table, column) in [("messages", "separate"), ("photo_drafts", "separately")] {
            let present: i64 = connection.query_row(
                &format!(
                    "SELECT COUNT(*) FROM pragma_table_info('{table}')
                     WHERE name = '{column}'"
                ),
                [],
                |row| row.get(0),
            )?;
            if present == 0 {
                connection.execute_batch(&format!(
                    "ALTER TABLE {table}
                         ADD COLUMN {column} INTEGER NOT NULL DEFAULT 0;"
                ))?;
            }
        }
        connection.pragma_update(None, "journal_mode", "WAL")?;
        // WAL + NORMAL: a sync flood does not fsync every slice.
        connection.pragma_update(None, "synchronous", "NORMAL")?;
        // Deleted-for-everyone messages from before their files were
        // removed with them: clear the recorded paths and delete a
        // file no live message still names.
        let orphaned = {
            let mut statement = connection.prepare(
                "SELECT media_file, media_poster FROM messages \
                 WHERE deleted = 1 \
                   AND (media_file IS NOT NULL OR media_poster IS NOT NULL)",
            )?;
            let rows = statement
                .query_map([], |row| {
                    Ok((
                        row.get::<_, Option<String>>(0)?,
                        row.get::<_, Option<String>>(1)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            drop(statement);
            let mut orphaned: Vec<PathBuf> = Vec::new();
            for path in rows
                .into_iter()
                .flat_map(|(file, poster)| [file, poster])
                .flatten()
            {
                let live: i64 = connection.query_row(
                    "SELECT COUNT(*) FROM messages WHERE deleted = 0 \
                     AND (media_file = ?1 OR media_poster = ?1)",
                    params![path],
                    |row| row.get(0),
                )?;
                let path = PathBuf::from(path);
                if live == 0 && !orphaned.contains(&path) {
                    orphaned.push(path);
                }
            }
            connection.execute(
                "UPDATE messages SET media_file = NULL, media_poster = NULL, \
                 media_forgotten = 1 WHERE deleted = 1 \
                   AND (media_file IS NOT NULL OR media_poster IS NOT NULL)",
                [],
            )?;
            orphaned
        };
        remove_deleted_files(&orphaned);
        // Database thumbnails that no longer earn their bytes go
        // weekly (see `trim_thumbnails`); a failure here never
        // keeps the store from opening.
        if let Err(error) = trim_thumbnails(&mut connection) {
            tracing::warn!(%error, "thumbnail cleanup failed, store opens anyway");
        }
        Ok(Self { connection })
    }

    /// Applies a batch of changes in one transaction. One change
    /// the store refuses (a constraint the log only named as
    /// "constraint failed") must not roll the whole batch back
    /// with it: a history slice or a live event carries received
    /// messages, receipts and acceptances together, and losing
    /// them all left received bubbles missing on the right while
    /// the chat list preview showed them, and sent bubbles on
    /// their clock though delivered. The batch still goes in
    /// whole when it can; only a refused batch is retried change
    /// by change under savepoints, so the one bad change is
    /// dropped and named in the log and the rest land.
    pub(crate) fn apply(&mut self, changes: &[MessageChange]) -> rusqlite::Result<()> {
        // A locked store is never a reason to drop a change: the
        // wallet/topics connection and a backup write the same
        // file, and a deferred transaction that read first fails
        // its write upgrade at once ("database is locked") with
        // no busy-timeout wait, which dropped a sending photo's
        // row and left its acceptance with no local row to
        // settle. Take the write lock up front (Immediate, so
        // the busy timeout queues behind the other writer) and
        // retry a busy refusal with a short backoff; only a
        // real refusal goes to the isolated path, and a busy
        // error there aborts back here for another whole retry
        // instead of dropping the change it met.
        let mut delay = Duration::from_millis(25);
        for attempt in 0..12 {
            let mut orphaned: Vec<PathBuf> = Vec::new();
            let outcome = self.apply_once(changes, &mut orphaned);
            match outcome {
                Ok(()) => {
                    if attempt > 0 {
                        natizap_ui::log_note(&format!(
                            "message store batch landed after {} locked retries",
                            attempt
                        ));
                    }
                    remove_deleted_files(&orphaned);
                    return Ok(());
                }
                Err(error) if store_locked(&error) && attempt < 11 => {
                    std::thread::sleep(delay);
                    delay = (delay * 2).min(Duration::from_millis(500));
                }
                Err(error) => return Err(error),
            }
        }
        unreachable!("the last attempt returns above")
    }

    fn apply_once(
        &mut self,
        changes: &[MessageChange],
        orphaned: &mut Vec<PathBuf>,
    ) -> rusqlite::Result<()> {
        let refused = {
            let tx = self
                .connection
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            match apply_batch(&tx, changes, orphaned) {
                Ok(()) => match tx.commit() {
                    Ok(()) => None,
                    Err(error) => Some(error),
                },
                // Dropped uncommitted: the whole batch rolls back
                // here, then `apply_isolated` lands what it can.
                Err(error) => Some(error),
            }
        };
        if let Some(error) = refused {
            if store_locked(&error) {
                return Err(error);
            }
            orphaned.clear();
            self.apply_isolated(changes, orphaned, &error)?;
        }
        Ok(())
    }

    /// The refused batch again, one change at a time: each under
    /// its own savepoint, so a change the store refuses is rolled
    /// back alone and named in `yayachats.log` with the error's
    /// extended code, and every other change in the batch lands.
    /// A refused message insert first rebuilds the search index
    /// once and retries: the index is the one constraint a plain
    /// insert can break without naming a table or column, and a
    /// rebuild from the messages themselves heals a desynced
    /// index instead of dropping every message that follows.
    fn apply_isolated(
        &mut self,
        changes: &[MessageChange],
        orphaned: &mut Vec<PathBuf>,
        first_error: &rusqlite::Error,
    ) -> rusqlite::Result<()> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut kept = 0_usize;
        let mut dropped = 0_usize;
        let mut rebuilt = false;
        for change in changes {
            match apply_guarded(&tx, change) {
                Ok(mut own_orphaned) => {
                    orphaned.append(&mut own_orphaned);
                    kept += 1;
                }
                Err(error) => {
                    // Locked is transient, not a bad change:
                    // abort (the transaction rolls back) so the
                    // caller retries the whole batch; dropping
                    // it here lost a sending row for good.
                    if store_locked(&error) {
                        return Err(error);
                    }
                    // Only a constraint refusal can be the search
                    // index; rebuilding it for any other error
                    // (a parameter count, say) blocked the worker
                    // for seconds per dropped message and chats
                    // opened blank behind the rebuilds.
                    let healed = if !rebuilt
                        && error.sqlite_error_code()
                            == Some(rusqlite::ErrorCode::ConstraintViolation)
                        && matches!(
                            change,
                            MessageChange::Received(_) | MessageChange::Sending(_)
                        ) {
                        rebuilt = true;
                        match tx.execute(
                            "INSERT INTO messages_fts (messages_fts) VALUES ('rebuild')",
                            [],
                        ) {
                            Ok(_) => {
                                natizap_ui::log_note(
                                    "message store search index rebuilt after a refused insert",
                                );
                                apply_guarded(&tx, change).ok()
                            }
                            Err(rebuild_error) => {
                                natizap_ui::log_note(&format!(
                                    "message store search index rebuild refused: {}",
                                    error_detail(&rebuild_error)
                                ));
                                None
                            }
                        }
                    } else {
                        None
                    };
                    match healed {
                        Some(mut own_orphaned) => {
                            orphaned.append(&mut own_orphaned);
                            kept += 1;
                        }
                        None => {
                            dropped += 1;
                            natizap_ui::log_note(&format!(
                                "message store dropped one change: {}: {}",
                                describe(change),
                                error_detail(&error)
                            ));
                        }
                    }
                }
            }
        }
        tx.commit()?;
        natizap_ui::log_note(&format!(
            "message store batch isolated after refusal ({}): kept {kept} of {}, dropped {dropped}",
            error_detail(first_error),
            changes.len()
        ));
        Ok(())
    }
}

/// The whole batch in the caller's transaction, as before.
fn apply_batch(
    tx: &rusqlite::Transaction<'_>,
    changes: &[MessageChange],
    orphaned: &mut Vec<PathBuf>,
) -> rusqlite::Result<()> {
    for change in changes {
        apply_one(tx, change, orphaned)?;
    }
    Ok(())
}

/// One change under a savepoint: a refusal rolls back this
/// change alone, never its neighbours. Deleted-message files
/// are only handed back when the change lands.
fn apply_guarded(
    tx: &rusqlite::Transaction<'_>,
    change: &MessageChange,
) -> rusqlite::Result<Vec<PathBuf>> {
    tx.execute_batch("SAVEPOINT yaya_change")?;
    let mut orphaned = Vec::new();
    match apply_one(tx, change, &mut orphaned) {
        Ok(()) => {
            tx.execute_batch("RELEASE yaya_change")?;
            Ok(orphaned)
        }
        Err(error) => {
            tx.execute_batch("ROLLBACK TO yaya_change")?;
            tx.execute_batch("RELEASE yaya_change")?;
            Err(error)
        }
    }
}

/// What a change is, for the log line that names a dropped one:
/// its kind, chat and message id, never its text.
fn describe(change: &MessageChange) -> String {
    match change {
        MessageChange::Received(message) => {
            format!("received chat={} id={}", message.chat.as_str(), message.id)
        }
        MessageChange::Sending(message) => {
            format!("sending chat={} id={}", message.chat.as_str(), message.id)
        }
        MessageChange::Edited { chat, id, .. } => {
            format!("edited chat={} id={id}", chat.as_str())
        }
        MessageChange::Deleted { chat, id } => {
            format!("deleted chat={} id={id}", chat.as_str())
        }
        MessageChange::Removed { chat, id } => {
            format!("removed chat={} id={id}", chat.as_str())
        }
        MessageChange::Accepted {
            chat, local_id, id, ..
        } => {
            format!(
                "accepted chat={} local_id={local_id} id={id}",
                chat.as_str()
            )
        }
        MessageChange::Rejected { chat, local_id } => {
            format!("rejected chat={} local_id={local_id}", chat.as_str())
        }
        MessageChange::Nacked { chat, id, code } => {
            format!("nacked chat={} id={id} code={code}", chat.as_str())
        }
        MessageChange::Progressed { chat, ids, .. } => {
            format!("progressed chat={} ids={}", chat.as_str(), ids.len())
        }
        MessageChange::MediaSaved { message_id, .. } => {
            format!("media saved id={message_id}")
        }
        MessageChange::PosterSaved { message_id, .. } => {
            format!("poster saved id={message_id}")
        }
        MessageChange::MediaRenamed { name, .. } => format!("media renamed to {name}"),
        MessageChange::Pinned {
            chat, message_id, ..
        } => {
            format!("pinned chat={} id={message_id}", chat.as_str())
        }
        MessageChange::Starred { message_id, .. } => format!("starred id={message_id}"),
        MessageChange::LocalNote { message_id, note } => {
            format!("local note id={message_id} set={}", note.is_some())
        }
        MessageChange::Reacted {
            chat, message_id, ..
        } => {
            format!("reacted chat={} id={message_id}", chat.as_str())
        }
        MessageChange::Voted { poll_id, .. } => format!("voted poll={poll_id}"),
        MessageChange::Forgotten { chat, .. } => format!("forgotten chat={}", chat.as_str()),
        MessageChange::VoteArrived(_) => "vote arrived".to_owned(),
        MessageChange::OpenedOnce { message_id } => format!("opened once id={message_id}"),
        MessageChange::MediaForgotten { .. } => "media forgotten".to_owned(),
        MessageChange::MediaGone { message_id } => format!("media gone id={message_id}"),
        MessageChange::MediaRest { message_id, .. } => {
            format!("media rest id={message_id}")
        }
    }
}

/// Another connection holds the store's write lock right now:
/// worth waiting and retrying, never dropping a change for.
fn store_locked(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
    )
}

/// A store error with its extended code: the plain display of a
/// constraint failure names no table or column, which left the
/// log unable to say what was refused.
fn error_detail(error: &rusqlite::Error) -> String {
    match error.sqlite_error() {
        Some(sqlite) => format!("{error} (extended code {})", sqlite.extended_code),
        None => error.to_string(),
    }
}

/// One change, in the caller's transaction or savepoint.
fn apply_one(
    tx: &rusqlite::Transaction<'_>,
    change: &MessageChange,
    orphaned: &mut Vec<PathBuf>,
) -> rusqlite::Result<()> {
    match change {
        // History and live delivery can repeat a message; the first
        // copy wins, and edits and deletions are applied on top.
        MessageChange::Received(message) | MessageChange::Sending(message) => {
            insert(tx, message)?;
        }
        // By id alone, like Pinned/Starred: the chat may
        // be filed under its other address (LID vs phone),
        // and matching the named chat left the own bubble
        // standing after delete-for-everyone (and its echo).
        MessageChange::Edited { id, text, .. } => {
            tx.prepare_cached("UPDATE messages SET text = ?2, edited = 1 WHERE id = ?1")?
                .execute(params![id, text])?;
        }
        MessageChange::Deleted { id, .. } => {
            // The file goes with the message, as on the phone:
            // collect its recorded paths first, unless another
            // live message (a forward) names the same file.
            let paths = {
                let mut statement = tx.prepare_cached(
                    "SELECT media_file, media_poster FROM messages WHERE id = ?1",
                )?;
                let rows = statement
                    .query_map(params![id], |row| {
                        Ok((
                            row.get::<_, Option<String>>(0)?,
                            row.get::<_, Option<String>>(1)?,
                        ))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                rows.into_iter()
                    .flat_map(|(file, poster)| [file, poster])
                    .flatten()
                    .collect::<Vec<_>>()
            };
            for path in paths {
                let live: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM messages WHERE id <> ?1 AND deleted = 0 \
                     AND (media_file = ?2 OR media_poster = ?2)",
                    params![id, path],
                    |row| row.get(0),
                )?;
                let path = PathBuf::from(path);
                if live == 0 && !orphaned.contains(&path) {
                    orphaned.push(path);
                }
            }
            tx.prepare_cached(
                "UPDATE messages SET text = NULL, deleted = 1, \
                 media_file = NULL, media_poster = NULL, \
                 media_forgotten = 1 WHERE id = ?1",
            )?
            .execute(params![id])?;
        }
        MessageChange::Removed { chat, id } => forget::remove(tx, chat, id)?,
        MessageChange::Accepted {
            chat,
            local_id,
            id,
            media,
            secret,
        } => {
            // The echo may already stand under the real id
            // (same chat or its alias): renaming the local
            // row onto it would break the (chat, id) key
            // and fail the whole batch, leaving the sent
            // bubble unsettled. The local row wins; the
            // echo goes. Local ids are unique, so match by
            // id alone, not the chat address it was filed
            // under.
            tx.prepare_cached(
                "DELETE FROM messages WHERE id = ?1 AND EXISTS \
                 (SELECT 1 FROM messages WHERE id = ?2)",
            )?
            .execute(params![id, local_id])?;
            // A nack that landed before this rename (the
            // server refused the stanza after the send had
            // answered Ok) settles the row failed, not
            // sent, and is spent.
            let nacked: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM nacked WHERE message_id = ?1)",
                params![id],
                |row| row.get(0),
            )?;
            if nacked {
                tx.prepare_cached("DELETE FROM nacked WHERE message_id = ?1")?
                    .execute(params![id])?;
            }
            // A receipt can beat acceptance here (group
            // delivery is fast, the send future slow):
            // it was kept by real id, so settle to what
            // it proved, not back to a single tick.
            let receipted: Option<String> = if nacked {
                None
            } else {
                tx.query_row(
                    "SELECT CASE WHEN MAX(read_at) IS NOT NULL THEN 'read' \
                     WHEN MAX(delivered_at) IS NOT NULL THEN 'delivered' END \
                     FROM receipts WHERE message_id = ?1",
                    params![id],
                    |row| row.get(0),
                )?
            };
            let renamed = tx
                .prepare_cached(
                    "UPDATE messages SET id = ?3, delivery = ?5,
                         secret = coalesce(?4, secret)
                     WHERE id = ?2",
                )?
                .execute(params![
                    chat.as_str(),
                    local_id,
                    id,
                    secret.clone(),
                    if nacked {
                        "failed"
                    } else {
                        receipted.as_deref().unwrap_or("sent")
                    }
                ])?;
            if renamed == 0 {
                // The echo already settled the local row
                // (insert deletes it beside the real copy):
                // acceptance lands its delivery and secret
                // on the real row by id alone, alias or not.
                let settled = tx
                    .prepare_cached(
                        "UPDATE messages SET delivery = ?2, \
                         secret = coalesce(?3, secret) WHERE id = ?1",
                    )?
                    .execute(params![
                        id,
                        if nacked {
                            "failed"
                        } else {
                            receipted.as_deref().unwrap_or("sent")
                        },
                        secret,
                    ])?;
                if settled == 0 {
                    natizap_ui::log_note("accepted message had no local row to settle");
                }
            }
            if let Some(media) = media {
                record_upload(tx, id, media)?;
            }
        }
        MessageChange::Progressed {
            chat: _,
            ids,
            delivery,
            by,
            at,
        } => progress(tx, ids, *delivery, by, *at)?,
        MessageChange::MediaSaved {
            message_id,
            file,
            direct_path,
        } => save_media(tx, message_id, file, direct_path.as_deref())?,
        MessageChange::Pinned {
            chat,
            message_id,
            until,
            at,
            by_me,
            actor,
        } => {
            pin(tx, chat, message_id, *until, *at, *by_me, actor.as_deref())?;
        }
        MessageChange::Starred {
            message_id,
            starred,
        } => {
            star(tx, message_id, *starred)?;
        }
        MessageChange::LocalNote { message_id, note } => {
            tx.prepare_cached("UPDATE messages SET local_note = ?2 WHERE id = ?1")?
                .execute(params![message_id, note])?;
        }
        MessageChange::PosterSaved { message_id, file } => {
            save_poster(tx, message_id, file)?;
        }
        MessageChange::MediaRenamed {
            old_file,
            new_file,
            name,
        } => {
            tx.prepare_cached(
                "UPDATE messages SET media_file = ?2, media_name = ?3 \
                 WHERE media_file = ?1 AND deleted = 0",
            )?
            .execute(params![
                old_file.to_string_lossy(),
                new_file.to_string_lossy(),
                name
            ])?;
        }
        MessageChange::MediaGone { message_id } => {
            tx.prepare_cached(
                "INSERT OR REPLACE INTO media_gone (message_id, at) \
                 VALUES (?1, CAST(strftime('%s', 'now') AS INTEGER))",
            )?
            .execute(params![message_id])?;
            tx.prepare_cached("DELETE FROM media_retry WHERE message_id = ?1")?
                .execute(params![message_id])?;
        }
        MessageChange::MediaRest {
            message_id,
            attempts,
            next_at,
        } => {
            tx.prepare_cached(
                "INSERT OR REPLACE INTO media_retry \
                 (message_id, attempts, next_at) VALUES (?1, ?2, ?3)",
            )?
            .execute(params![message_id, attempts, next_at])?;
        }
        MessageChange::Reacted {
            message_id,
            reactor,
            emoji,
            ..
        } => react(tx, message_id, reactor.as_ref(), emoji.as_deref())?,
        MessageChange::Voted {
            poll_id,
            voter,
            options,
            cast_at,
        } => votes::record(tx, poll_id, voter.as_ref(), options, *cast_at)?,
        MessageChange::Forgotten { chat, keep_starred } => {
            forget::forget(tx, chat, *keep_starred)?;
        }
        // Opened into `Voted` by `open_votes` before it is kept.
        MessageChange::VoteArrived(_) => {}
        MessageChange::OpenedOnce { message_id } => view_once::open(tx, message_id)?,
        MessageChange::MediaForgotten { file } => {
            tx.prepare_cached(
                "UPDATE messages SET media_file = NULL, media_poster = NULL, \
                 media_forgotten = 1 WHERE media_file = ?1",
            )?
            .execute(params![file.to_string_lossy()])?;
        }
        MessageChange::Rejected { local_id, .. } => {
            // By local id alone, as Accepted: the row may
            // stand under the chat's other address.
            tx.prepare_cached("UPDATE messages SET delivery = 'failed' WHERE id = ?1")?
                .execute(params![local_id])?;
        }
        MessageChange::Nacked { id, code, .. } => {
            // Remembered by real id: the nack can land
            // before acceptance renames the local row onto
            // it (then the rename settles failed), and the
            // row already standing under the real id (echo
            // or accepted) turns failed now. Only own
            // messages: a nack never names anyone else's.
            tx.prepare_cached(
                "INSERT OR REPLACE INTO nacked (message_id, code, at) \
                 VALUES (?1, ?2, CAST(strftime('%s', 'now') AS INTEGER))",
            )?
            .execute(params![id, code])?;
            tx.prepare_cached(
                "UPDATE messages SET delivery = 'failed' \
                 WHERE id = ?1 AND from_me = 1",
            )?
            .execute(params![id])?;
        }
    }
    Ok(())
}

/// One bubble per message, oldest first as read: copies of
/// one message filed under both of a chat's addresses before
/// filing merged them by id (or restored that way) read
/// twice through the per-address UNION ALL, and the
/// duplicates crowded older messages out of the window. The
/// first copy stands, filled from a later one where it lacks
/// the file, words or media details the other carries.
///
/// A recovered media bubble doubles the same way with a
/// different id: the index rebuild files the file on disk
/// under the id the index recorded, the phone's history
/// files the same media under its own id, and opening or
/// recovering the chat showed each recovered file twice.
/// That pair collapses here too, on evidence it is one
/// media message: same second, kind, direction, caption and
/// sender, and either the same file on disk or one
/// index-shaped copy (file present, no media link — only a
/// rebuild stands that way) whose size matches the history
/// copy. Two history copies, or a forward of the same file
/// at another second, stand as the distinct sends they are.
fn dedupe_by_id(messages: Vec<Message>) -> Vec<Message> {
    fn index_shaped(message: &Message) -> bool {
        message.media_file.is_some()
            && message
                .media
                .as_ref()
                .is_none_or(|media| media.direct_path.is_empty())
    }
    fn media_double(a: &Message, b: &Message) -> bool {
        if a.sent_at != b.sent_at
            || a.from_me != b.from_me
            || a.kind != b.kind
            || a.deleted != b.deleted
            || (a.text.is_some() && b.text.is_some() && a.text != b.text)
            || (a.sender.is_some() && b.sender.is_some() && a.sender != b.sender)
        {
            return false;
        }
        if index_shaped(a) == index_shaped(b) {
            return false;
        }
        let same_file = a
            .media_file
            .as_ref()
            .zip(b.media_file.as_ref())
            .is_some_and(|(a, b)| a == b);
        if same_file {
            return true;
        }
        let size = |message: &Message| message.media.as_ref().and_then(|media| media.size);
        size(a).zip(size(b)).is_some_and(|(a, b)| a == b && a > 0)
    }
    let mut kept: Vec<Message> = Vec::with_capacity(messages.len());
    for message in messages {
        let duplicate = kept.iter().position(|standing| {
            (!message.id.is_empty() && standing.id == message.id)
                || media_double(standing, &message)
        });
        match duplicate {
            Some(index) => {
                let standing_index = index_shaped(&kept[index]);
                let message_index = index_shaped(&message);
                let standing = &mut kept[index];
                if standing.media_file.is_none() {
                    standing.media_file = message.media_file;
                }
                if standing.text.is_none() {
                    standing.text = message.text;
                }
                // The history copy's media details (link, key)
                // outrank a rebuild's name-and-size alone.
                if standing.media.is_none() || (standing_index && !message_index) {
                    if message.media.is_some() {
                        standing.media = message.media;
                    }
                }
                if standing.sender.is_none() {
                    standing.sender = message.sender;
                }
            }
            None => kept.push(message),
        }
    }
    kept
}

impl MessageStore {
    /// The newest `limit` messages filed under any of `chats`, oldest first.
    /// One stored message by chat and id (fix501: forwarding a
    /// wallet item rebuilds its forward from this row).
    pub(crate) fn saved_message(&self, chat: &ChatId, id: &str) -> Option<Message> {
        self.connection
            .query_row(
                "SELECT * FROM messages WHERE chat = ?1 AND id = ?2 AND deleted = 0",
                params![chat.as_str(), id],
                message_from_row,
            )
            .ok()
    }

    /// This computer's unsent messages (fix549): local rows
    /// WhatsApp never accepted (`sending` hung on a dead
    /// connection, or `failed`), newest last, from `since`
    /// on. Real ids never stand here: a nacked message
    /// WhatsApp did take is not resent behind the user's back.
    pub(crate) fn unsent_local(&self, since: i64) -> Vec<Message> {
        let Ok(mut statement) = self.connection.prepare_cached(
            "SELECT * FROM messages WHERE from_me = 1 AND deleted = 0 \
             AND id LIKE 'local-%' AND delivery IN ('sending', 'failed') \
             AND sent_at >= ?1 ORDER BY sent_at ASC LIMIT 50",
        ) else {
            return Vec::new();
        };
        statement
            .query_map(params![since], message_from_row)
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default()
    }

    pub(crate) fn latest(&self, chats: &[ChatId], limit: usize) -> rusqlite::Result<Vec<Message>> {
        self.history(chats, None, limit)
    }

    /// Whether a message row with `id` is filed at all, under
    /// any address (fix560): the chat-list preview naming an
    /// id the store does not hold is a missing bubble, even
    /// when its second is not newer than the newest row kept
    /// (same-second sends, a store-fallback run).
    pub(crate) fn has_message_id(&self, id: &str) -> bool {
        self.connection
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM messages WHERE id = ?1)",
                params![id],
                |row| row.get::<_, bool>(0),
            )
            .unwrap_or(false)
    }

    /// The newest `sent_at` filed under any of `chats`.
    pub(crate) fn latest_sent_at(&self, chats: &[ChatId]) -> Option<i64> {
        let mut newest: Option<i64> = None;
        for chat in chats {
            let at: Option<i64> = self
                .connection
                .query_row(
                    "SELECT MAX(sent_at) FROM messages WHERE chat = ?1",
                    params![chat.as_str()],
                    |row| row.get(0),
                )
                .ok()
                .flatten();
            newest = newest.max(at);
        }
        newest
    }

    /// The newest real message filed under any of `chats`, as
    /// an anchor the phone can answer: its id, direction and
    /// second. Local clock rows are not real keys.
    pub(crate) fn latest_anchor(&self, chats: &[ChatId]) -> Option<(String, bool, i64)> {
        let mut newest: Option<(String, bool, i64)> = None;
        for chat in chats {
            let row: Option<(String, bool, i64)> = self
                .connection
                .query_row(
                    "SELECT id, from_me, sent_at FROM messages \
                     WHERE chat = ?1 AND id NOT LIKE 'local-%' \
                     ORDER BY sent_at DESC LIMIT 1",
                    params![chat.as_str()],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .ok();
            if let Some(row) = row {
                if newest.as_ref().is_none_or(|held| row.2 > held.2) {
                    newest = Some(row);
                }
            }
        }
        newest
    }

    /// The newest `limit` messages filed under any of `chats` and sent
    /// before the Unix second `before`, when given; oldest first.
    pub(crate) fn history(
        &self,
        chats: &[ChatId],
        before: Option<i64>,
        limit: usize,
    ) -> rusqlite::Result<Vec<Message>> {
        if chats.is_empty() {
            return Ok(Vec::new());
        }
        // One branch per distinct address: a repeated address
        // (a healed chat naming itself as its own alias) UNION
        // ALLed every message twice.
        let mut distinct: Vec<&ChatId> = Vec::new();
        for chat in chats {
            if !distinct.contains(&chat) {
                distinct.push(chat);
            }
        }
        let chats = distinct.as_slice();
        // Per address, each limited, then merged: one
        // `chat IN (?, ?)` with ORDER BY made SQLite scan every
        // row under both aliases (wide rows, thumbnails and all)
        // and sort, twice per opening (first paint + full
        // window) and on every refresh of a LID+phone chat.
        let before = before.unwrap_or(i64::MAX);
        let branch = "SELECT * FROM (SELECT * FROM messages \
                      WHERE chat = ? AND sent_at < ? \
                      ORDER BY sent_at DESC, id DESC LIMIT {limit})";
        let sql = format!(
            "SELECT * FROM ({}) ORDER BY sent_at DESC, id DESC LIMIT {limit}",
            vec![branch.replace("{limit}", &limit.to_string()); chats.len()].join(" UNION ALL ")
        );
        let mut statement = self.connection.prepare_cached(&sql)?;
        let mut messages =
            statement
                .query_map(
                    params_from_iter(chats.iter().flat_map(|chat| {
                        [Value::from(chat.as_str().to_owned()), Value::from(before)]
                    })),
                    message_from_row,
                )?
                .collect::<rusqlite::Result<Vec<_>>>()?;
        messages.reverse();
        Ok(dedupe_by_id(messages))
    }

    /// The newest `limit` messages filed under any of `chats` and
    /// sent in `[from, until)` (Unix seconds), oldest first: a
    /// date-filtered chat reads only its span, however long the
    /// whole chat is.
    pub(crate) fn history_between(
        &self,
        chats: &[ChatId],
        from: i64,
        until: i64,
        limit: usize,
    ) -> rusqlite::Result<Vec<Message>> {
        if chats.is_empty() {
            return Ok(Vec::new());
        }
        let mut distinct: Vec<&ChatId> = Vec::new();
        for chat in chats {
            if !distinct.contains(&chat) {
                distinct.push(chat);
            }
        }
        let chats = distinct.as_slice();
        // Per address limited then merged, as `history`.
        let branch = "SELECT * FROM (SELECT * FROM messages \
                      WHERE chat = ? AND sent_at >= ? AND sent_at < ? \
                      ORDER BY sent_at DESC, id DESC LIMIT {limit})";
        let sql = format!(
            "SELECT * FROM ({}) ORDER BY sent_at DESC, id DESC LIMIT {limit}",
            vec![branch.replace("{limit}", &limit.to_string()); chats.len()].join(" UNION ALL ")
        );
        let mut statement = self.connection.prepare_cached(&sql)?;
        let mut messages = statement
            .query_map(
                params_from_iter(chats.iter().flat_map(|chat| {
                    [
                        Value::from(chat.as_str().to_owned()),
                        Value::from(from),
                        Value::from(until),
                    ]
                })),
                message_from_row,
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        messages.reverse();
        Ok(dedupe_by_id(messages))
    }

    /// Every LID sender's phone-number address the store has seen
    /// beside a message, by LID: history rows carry no pairing, so a
    /// reader naming an old sender pairs them from any message here
    /// that carried it.
    pub(crate) fn sender_phones(&self) -> rusqlite::Result<Vec<(ChatId, ChatId)>> {
        let mut statement = self.connection.prepare(
            "SELECT DISTINCT sender, sender_phone FROM messages
             WHERE sender LIKE '%@lid'
               AND sender_phone LIKE '%@s.whatsapp.net'",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        rows.map(|row| row.map(|(lid, phone)| (ChatId::new(&lid), ChatId::new(&phone))))
            .collect()
    }

    /// How many photos, videos and documents `chats` hold, and the newest
    /// `recent` photos and videos, newest first.
    pub(crate) fn media(
        &self,
        chats: &[ChatId],
        recent: usize,
    ) -> rusqlite::Result<(usize, Vec<Message>)> {
        let placeholders = vec!["?"; chats.len()].join(", ");
        let addresses = || params_from_iter(chats.iter().map(ChatId::as_str));
        let count: i64 = self.connection.query_row(
            &format!(
                "SELECT COUNT(DISTINCT id) FROM messages WHERE chat IN ({placeholders})
                 AND deleted = 0 AND kind IN ('Photo', 'Video', 'Document')
                 AND view_once IS NULL"
            ),
            addresses(),
            |row| row.get(0),
        )?;
        let newest = self
            .connection
            .prepare(&format!(
                "SELECT * FROM messages WHERE chat IN ({placeholders})
                 AND deleted = 0 AND kind IN ('Photo', 'Video') AND view_once IS NULL
                 ORDER BY sent_at DESC LIMIT {recent}"
            ))?
            .query_map(addresses(), message_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok((
            usize::try_from(count).unwrap_or_default(),
            dedupe_by_id(newest),
        ))
    }

    /// The newest `limit` messages whose attachment was never
    /// downloaded, newest first, older than `before` (a
    /// `(sent_at, id)` cursor) when given: the old-media scan's
    /// pages. Deleted, view-once and forgotten attachments are
    /// left out here; expired links and the automatic-download
    /// rules are judged where the fetch is offered, as for a live
    /// arrival. A file that landed is recorded in `media_file`,
    /// so it never appears again — the scan is restart safe.
    pub(crate) fn undownloaded_media(
        &self,
        before: Option<&(i64, String)>,
        limit: usize,
    ) -> rusqlite::Result<Vec<Message>> {
        let (sent_at, id) = before.map_or((i64::MAX, String::new()), |(at, id)| (*at, id.clone()));
        self.connection
            .prepare(&format!(
                "SELECT * FROM messages
                 WHERE deleted = 0 AND view_once IS NULL
                   AND chat <> 'status@broadcast'
                   AND chat NOT LIKE '%@newsletter'
                   AND media_forgotten IS NULL
                   AND kind IN ('Photo', 'Video', 'Document', 'Sticker',
                                'Voice message', 'Audio')
                   AND media_direct_path IS NOT NULL AND media_direct_path <> ''
                   AND (media_file IS NULL OR media_file = '')
                   AND NOT EXISTS (SELECT 1 FROM media_gone
                                   WHERE media_gone.message_id = messages.id)
                   AND NOT EXISTS (SELECT 1 FROM media_retry
                                   WHERE media_retry.message_id = messages.id
                                     AND media_retry.next_at >
                                         CAST(strftime('%s', 'now') AS INTEGER))
                   AND (sent_at < ?1 OR (sent_at = ?1 AND id < ?2))
                 ORDER BY sent_at DESC, id DESC LIMIT {limit}"
            ))?
            .query_map(params![sent_at, id], message_from_row)?
            .collect()
    }

    /// How many attachments [`Self::undownloaded_media`] would
    /// page through, for the scan's opening log line.
    pub(crate) fn undownloaded_media_count(&self) -> rusqlite::Result<usize> {
        let count: i64 = self.connection.query_row(
            "SELECT COUNT(*) FROM messages
             WHERE deleted = 0 AND view_once IS NULL
               AND chat <> 'status@broadcast'
               AND chat NOT LIKE '%@newsletter'
               AND media_forgotten IS NULL
               AND kind IN ('Photo', 'Video', 'Document', 'Sticker',
                            'Voice message', 'Audio')
               AND media_direct_path IS NOT NULL AND media_direct_path <> ''
               AND (media_file IS NULL OR media_file = '')
               AND NOT EXISTS (SELECT 1 FROM media_gone
                               WHERE media_gone.message_id = messages.id)
               AND NOT EXISTS (SELECT 1 FROM media_retry
                               WHERE media_retry.message_id = messages.id
                                 AND media_retry.next_at >
                                     CAST(strftime('%s', 'now') AS INTEGER))",
            [],
            |row| row.get(0),
        )?;
        Ok(usize::try_from(count).unwrap_or_default())
    }

    /// Every attachment remembered gone for good, by message id:
    /// seeded into the log at startup so its bubble says so and
    /// no press, scan or reconnect asks again.
    pub(crate) fn media_gone_ids(&self) -> rusqlite::Result<std::collections::HashSet<String>> {
        self.connection
            .prepare("SELECT message_id FROM media_gone")?
            .query_map([], |row| row.get(0))?
            .collect()
    }

    /// Every attachment resting between spaced retries, by
    /// message id: `(attempts, next_at)` in Unix seconds.
    pub(crate) fn media_resting(
        &self,
    ) -> rusqlite::Result<std::collections::HashMap<String, (u32, i64)>> {
        self.connection
            .prepare("SELECT message_id, attempts, next_at FROM media_retry")?
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    (row.get::<_, u32>(1)?, row.get::<_, i64>(2)?),
                ))
            })?
            .collect()
    }

    /// How many messages in `chats` this account starred.
    pub(crate) fn starred_count(&self, chats: &[ChatId]) -> rusqlite::Result<usize> {
        let placeholders = vec!["?"; chats.len()].join(", ");
        let count: i64 = self.connection.query_row(
            &format!(
                "SELECT COUNT(*) FROM messages WHERE chat IN ({placeholders}) AND starred = 1"
            ),
            params_from_iter(chats.iter().map(ChatId::as_str)),
            |row| row.get(0),
        )?;
        Ok(usize::try_from(count).unwrap_or_default())
    }

    /// Every message pinned in any of `chats` past `now` (Unix
    /// seconds), newest pin first: the order the pinned bar cycles
    /// them in. A pin kept from before its time was recorded
    /// (`pinned_at` 0) sorts by when it runs out, after timed pins.
    pub(crate) fn pinned_messages(
        &self,
        chats: &[ChatId],
        now: i64,
    ) -> rusqlite::Result<Vec<Message>> {
        let placeholders = vec!["?"; chats.len()].join(", ");
        let mut statement = self.connection.prepare(&format!(
            "SELECT messages.* FROM messages
             LEFT JOIN pins ON pins.id = messages.id
             WHERE messages.chat IN ({placeholders})
               AND messages.pinned_until > ?
               AND messages.deleted = 0
             ORDER BY coalesce(pins.pinned_at, 0) DESC,
                      messages.pinned_until DESC, messages.sent_at DESC"
        ))?;
        let mut values: Vec<Value> = chats
            .iter()
            .map(|chat| chat.as_str().to_owned().into())
            .collect();
        values.push(now.into());
        statement
            .query_map(params_from_iter(values), message_from_row)?
            .collect()
    }

    /// The pin and unpin system entries standing in any of `chats`
    /// at or after `since` (Unix seconds), oldest first: those the
    /// messages shown from `since` on carry among them.
    pub(crate) fn pin_notices(
        &self,
        chats: &[ChatId],
        since: i64,
    ) -> rusqlite::Result<Vec<PinNotice>> {
        let placeholders = vec!["?"; chats.len()].join(", ");
        let mut statement = self.connection.prepare(&format!(
            "SELECT message_id, at, pinned, by_me, actor,
                    (SELECT min(sent_at) FROM messages
                     WHERE messages.id = pin_notices.message_id)
             FROM pin_notices
             WHERE chat IN ({placeholders}) AND at >= ?
             ORDER BY at DESC LIMIT 500"
        ))?;
        let mut values: Vec<Value> = chats
            .iter()
            .map(|chat| chat.as_str().to_owned().into())
            .collect();
        values.push(since.into());
        let mut notices = statement
            .query_map(params_from_iter(values), |row| {
                Ok(PinNotice {
                    message_id: row.get(0)?,
                    at: row.get(1)?,
                    pinned: row.get(2)?,
                    by_me: row.get(3)?,
                    actor: row
                        .get::<_, Option<String>>(4)?
                        .map(|actor| note_name(&actor)),
                    target_sent_at: row.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        notices.reverse();
        Ok(notices)
    }

    /// Keeps one group change, once: the same notification arriving
    /// twice writes the same row.
    pub(crate) fn save_note(&self, note: &SystemNote) -> rusqlite::Result<()> {
        self.connection.execute(
            "INSERT OR REPLACE INTO system_notes
                (chat, id, at, kind, actor, actor_is_me, people, people_are_me,
                 old_text, new_text, setting)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                note.chat.as_str(),
                note.id,
                note.at,
                note.kind.name(),
                note.actor,
                note.actor_is_me,
                note.people.join("\u{1f}"),
                note.people_are_me,
                note.old,
                note.new,
                note.setting,
            ],
        )?;
        Ok(())
    }

    /// The group changes standing in any of `chats` at or after `since`
    /// (Unix seconds), oldest first.
    pub(crate) fn notes(&self, chats: &[ChatId], since: i64) -> rusqlite::Result<Vec<SystemNote>> {
        let placeholders = vec!["?"; chats.len()].join(", ");
        let mut statement = self.connection.prepare(&format!(
            "SELECT chat, id, at, kind, actor, actor_is_me, people, people_are_me,
                    old_text, new_text, setting
             FROM system_notes
             WHERE chat IN ({placeholders}) AND at >= ?
             ORDER BY at DESC LIMIT 500"
        ))?;
        let mut values: Vec<Value> = chats
            .iter()
            .map(|chat| chat.as_str().to_owned().into())
            .collect();
        values.push(since.into());
        let mut notes = statement
            .query_map(params_from_iter(values), |row| {
                let kind: String = row.get(3)?;
                let people: Option<String> = row.get(6)?;
                Ok(SystemNote {
                    chat: ChatId::new(&row.get::<_, String>(0)?),
                    id: row.get(1)?,
                    at: row.get(2)?,
                    kind: NoteKind::from_name(&kind).unwrap_or(NoteKind::Settings),
                    actor: row
                        .get::<_, Option<String>>(4)?
                        .map(|actor| note_name(&actor)),
                    actor_is_me: row.get(5)?,
                    people: people
                        .filter(|names| !names.is_empty())
                        .map(|names| names.split('\u{1f}').map(note_name).collect())
                        .unwrap_or_default(),
                    people_are_me: row.get(7)?,
                    old: row.get(8)?,
                    new: row.get(9)?,
                    setting: row.get(10)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        notes.reverse();
        Ok(notes)
    }

    /// The reactions on each of `messages`, by message id.
    pub(crate) fn reactions(
        &self,
        messages: &[Message],
    ) -> rusqlite::Result<HashMap<String, Vec<Reaction>>> {
        let placeholders = vec!["?"; messages.len()].join(", ");
        let mut statement = self.connection.prepare(&format!(
            "SELECT message_id, reactor, emoji FROM reactions WHERE message_id IN ({placeholders})"
        ))?;
        let rows = statement.query_map(
            params_from_iter(messages.iter().map(|message| message.id.as_str())),
            |row| {
                let reactor: String = row.get(1)?;
                Ok((
                    row.get::<_, String>(0)?,
                    Reaction {
                        emoji: row.get(2)?,
                        mine: reactor.is_empty(),
                    },
                ))
            },
        )?;
        let mut reactions: HashMap<String, Vec<Reaction>> = HashMap::new();
        for row in rows {
            let (id, reaction) = row?;
            reactions.entry(id).or_default().push(reaction);
        }
        Ok(reactions)
    }

    /// Who reacted to message `id`, and with what: the reactor is `None`
    /// for this account's own reaction.
    pub(crate) fn reactions_to(&self, id: &str) -> rusqlite::Result<Vec<(Option<ChatId>, String)>> {
        let mut statement = self.connection.prepare_cached(
            "SELECT reactor, emoji FROM reactions WHERE message_id = ?1 ORDER BY rowid",
        )?;
        statement
            .query_map([id], |row| {
                let reactor: String = row.get(0)?;
                Ok((
                    (!reactor.is_empty()).then(|| ChatId::new(&reactor)),
                    row.get::<_, String>(1)?,
                ))
            })?
            .collect()
    }

    /// The newest `count` messages others sent in `chats`, to acknowledge as
    /// read, each with the address it was filed under: a receipt goes to
    /// that address, which may be the person's LID while the chat is
    /// listed under their phone number, or the other way round.
    pub(crate) fn latest_incoming(
        &self,
        chats: &[ChatId],
        count: u32,
    ) -> rusqlite::Result<Vec<(ChatId, Unread)>> {
        let placeholders = vec!["?"; chats.len()].join(", ");
        let mut statement = self.connection.prepare(&format!(
            "SELECT chat, id, sender FROM messages WHERE chat IN ({placeholders}) AND from_me = 0
             ORDER BY sent_at DESC LIMIT {count}"
        ))?;
        let rows: Vec<(ChatId, Unread)> = statement
            .query_map(params_from_iter(chats.iter().map(ChatId::as_str)), |row| {
                Ok((
                    ChatId::new(&row.get::<_, String>(0)?),
                    Unread {
                        id: row.get(1)?,
                        sender: row
                            .get::<_, Option<String>>(2)?
                            .map(|jid| ChatId::new(&jid)),
                    },
                ))
            })?
            .collect::<rusqlite::Result<_>>()?;
        // Copies under both addresses acknowledge once.
        let mut seen = std::collections::HashSet::new();
        Ok(rows
            .into_iter()
            .filter(|(_, unread)| seen.insert(unread.id.clone()))
            .collect())
    }

    /// Forgets everything the account kept here — every account
    /// table — in one transaction, so failure leaves previous rows
    /// whole. Only a different account's pairing asks (after
    /// backup); LoggedOut alone never does.
    pub(crate) fn clear(&mut self) -> rusqlite::Result<()> {
        let tx = self.connection.transaction()?;
        for table in ACCOUNT_TABLES {
            tx.execute_batch(&format!("DELETE FROM {table};"))?;
        }
        tx.commit()
    }

    /// Every recorded media file, with what names its download
    /// folder: its chat, date, direction, kind and, in a group, who
    /// sent it. A download-folder move reads this to reorganize
    /// files still in natizap's own media folder into
    /// account/chat/date/`Download`-`Sent`.
    pub(crate) fn media_locations(&self) -> rusqlite::Result<Vec<MediaLocation>> {
        let mut statement = self.connection.prepare(
            "SELECT chat, id, from_me, sent_at, kind, view_once, media_name, media_file, \
             sender, sender_phone \
             FROM messages WHERE media_file IS NOT NULL",
        )?;
        let rows = statement.query_map([], |row| {
            let kind: String = row.get(4)?;
            Ok(MediaLocation {
                chat: ChatId::new(&row.get::<_, String>(0)?),
                id: row.get(1)?,
                from_me: row.get(2)?,
                sent_at: row.get(3)?,
                kind: ContentKind::from_label(&kind).unwrap_or(ContentKind::Text),
                view_once: row.get::<_, Option<u8>>(5)?.is_some(),
                name: row.get(6)?,
                file: PathBuf::from(row.get::<_, String>(7)?),
                sender: row
                    .get::<_, Option<String>>(8)?
                    .map(|jid| ChatId::new(&jid)),
                sender_phone: row
                    .get::<_, Option<String>>(9)?
                    .map(|jid| ChatId::new(&jid)),
            })
        })?;
        rows.collect()
    }

    /// Direction of one message, for hashed-cache export of
    /// index lines written before they carried `from_me`:
    /// sender is empty in one-to-one chats both ways.
    pub(crate) fn message_from_me(&self, chat: &str, id: &str) -> rusqlite::Result<Option<bool>> {
        self.connection
            .query_row(
                "SELECT from_me FROM messages WHERE chat = ?1 AND id = ?2",
                params![chat, id],
                |row| row.get(0),
            )
            .map(Some)
            .or_else(|error| match error {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                other => Err(other),
            })
    }

    /// Points recorded media paths at where their files moved to
    /// (the download folder was moved): each `(was, now)` rewrites
    /// `media_file` and `media_poster` rows naming `was`, in one
    /// transaction, so a message opens its file in the new folder.
    /// How many rows changed.
    pub(crate) fn repoint_media(
        &mut self,
        moved: &[(PathBuf, PathBuf)],
    ) -> rusqlite::Result<usize> {
        let tx = self.connection.transaction()?;
        let mut changed = 0;
        for (was, now) in moved {
            for column in ["media_file", "media_poster"] {
                changed += tx
                    .prepare_cached(&format!(
                        "UPDATE messages SET {column} = ?2 WHERE {column} = ?1"
                    ))?
                    .execute(params![was.to_string_lossy(), now.to_string_lossy()])?;
            }
        }
        tx.commit()?;
        Ok(changed)
    }
}

/// A stored note name as it may stand in the timeline: notes
/// written before people were resolved can hold a raw address,
/// which is shown as its number, or as an unknown contact when
/// the address carries no number.
fn note_name(name: &str) -> String {
    if name.ends_with("@lid") {
        "Unknown contact".to_owned()
    } else if name.ends_with("@s.whatsapp.net") {
        ChatId::new(name)
            .phone_number()
            .unwrap_or_else(|| "Unknown contact".to_owned())
    } else {
        name.to_owned()
    }
}

/// Keeps `reactor`'s reaction to `message_id` (`None` is this account), or
/// forgets it when `emoji` is empty or `None`.
fn react(
    tx: &rusqlite::Transaction<'_>,
    message_id: &str,
    reactor: Option<&ChatId>,
    emoji: Option<&str>,
) -> rusqlite::Result<()> {
    let reactor = reactor.map_or("", ChatId::as_str);
    match emoji.filter(|emoji| !emoji.is_empty()) {
        Some(emoji) => tx
            .prepare_cached("INSERT OR REPLACE INTO reactions VALUES (?1, ?2, ?3)")?
            .execute(params![message_id, reactor, emoji])?,
        None => tx
            .prepare_cached("DELETE FROM reactions WHERE message_id = ?1 AND reactor = ?2")?
            .execute(params![message_id, reactor])?,
    };
    Ok(())
}

/// Where a sent file went: what this account's other devices, and a later
/// download, need.
fn record_upload(tx: &rusqlite::Transaction<'_>, id: &str, media: &Media) -> rusqlite::Result<()> {
    // By id alone: the real row may stand under the chat's
    // other address than the one acceptance names.
    // The sound coalesced, never nulled (fix343): when the
    // stanza went silent (expired sound could not re-upload),
    // acceptance used to erase the locally known sound, so the
    // sent bubble lost its badge and motion after reopen while
    // the received copy kept both. A fresh sound still wins.
    let sound = media.sound.as_deref();
    tx.prepare_cached(
        "UPDATE messages SET media_direct_path = ?2, media_key = ?3,
         media_sha256 = ?4, media_enc_sha256 = ?5, media_size = ?6,
         sound_mime = coalesce(?7, sound_mime),
         sound_size = coalesce(?8, sound_size),
         sound_seconds = coalesce(?9, sound_seconds),
         sound_direct_path = coalesce(?10, sound_direct_path),
         sound_key = coalesce(?11, sound_key),
         sound_sha256 = coalesce(?12, sound_sha256),
         sound_enc_sha256 = coalesce(?13, sound_enc_sha256)
         WHERE id = ?1",
    )?
    .execute(params![
        id,
        media.direct_path,
        media.media_key,
        media.file_sha256,
        media.file_enc_sha256,
        media.size.and_then(|size| i64::try_from(size).ok()),
        sound.and_then(|sound| sound.mime.clone()),
        sound.and_then(|sound| sound.size.and_then(|size| i64::try_from(size).ok())),
        sound.and_then(|sound| sound.seconds.map(i64::from)),
        sound.map(|sound| sound.direct_path.clone()),
        sound.map(|sound| sound.media_key.clone()),
        sound.map(|sound| sound.file_sha256.clone()),
        sound.map(|sound| sound.file_enc_sha256.clone()),
    ])?;
    Ok(())
}

/// Stars or unstars a message, now or once it arrives.
/// Keeps a pin or unpin done at `at`: the message's own
/// `pinned_until`, the kept pin a late-arriving message picks up,
/// and the system entry standing in `chat`. A replay older than
/// the pin already kept (a history sync arriving after an unpin)
/// changes nothing. The entry is written once: the same pin heard
/// again within three minutes — this computer's own pin echoed
/// back, a history replay — leaves no second entry.
#[expect(
    clippy::too_many_arguments,
    reason = "each is one fact of the pin being kept"
)]
fn pin(
    tx: &rusqlite::Transaction<'_>,
    chat: &ChatId,
    message_id: &str,
    until: Option<i64>,
    at: i64,
    by_me: bool,
    actor: Option<&str>,
) -> rusqlite::Result<()> {
    let kept_at: Option<i64> = tx
        .query_row(
            "SELECT pinned_at FROM pins WHERE id = ?1",
            params![message_id],
            |row| row.get(0),
        )
        .map(Some)
        .or_else(|error| match error {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            error => Err(error),
        })?;
    if kept_at.is_some_and(|kept_at| at < kept_at) {
        return Ok(());
    }
    tx.prepare_cached(
        "INSERT INTO pins (id, pinned_until, pinned_at) VALUES (?1, ?2, ?3)
         ON CONFLICT (id) DO UPDATE SET
            pinned_until = excluded.pinned_until,
            pinned_at = excluded.pinned_at",
    )?
    .execute(params![message_id, until, at])?;
    tx.prepare_cached("UPDATE messages SET pinned_until = ?2 WHERE id = ?1")?
        .execute(params![message_id, until])?;
    tx.prepare_cached(
        "INSERT OR IGNORE INTO pin_notices
            (chat, message_id, at, pinned, by_me, actor)
         SELECT ?1, ?2, ?3, ?4, ?5, ?6
         WHERE NOT EXISTS (
            SELECT 1 FROM pin_notices
            WHERE chat = ?1 AND message_id = ?2 AND pinned = ?4
              AND abs(at - ?3) < 180
         )",
    )?
    .execute(params![
        chat.as_str(),
        message_id,
        at,
        until.is_some(),
        by_me,
        actor
    ])?;
    Ok(())
}

fn star(tx: &rusqlite::Transaction<'_>, message_id: &str, starred: bool) -> rusqlite::Result<()> {
    tx.prepare_cached("UPDATE messages SET starred = ?2 WHERE id = ?1")?
        .execute(params![message_id, starred])?;
    tx.prepare_cached(
        "INSERT INTO stars (id, starred) VALUES (?1, ?2)
         ON CONFLICT (id) DO UPDATE SET starred = excluded.starred",
    )?
    .execute(params![message_id, starred])?;
    Ok(())
}

/// A real copy of an own message (its live echo, or the
/// phone's history asked back on opening the chat) settles
/// the local clock row it replaces: the Sending row landed,
/// its Accepted was lost in a rolled-back batch, and the
/// real copy filing beside it showed the message twice in
/// some chats. No age gate and no exact-second alias rule:
/// a live echo settles at once, and the Accepted that
/// follows lands its secret and uploaded-media record on
/// the real row by id alone. Matched by kind, words and
/// the send's own second (same chat: local click up to five
/// minutes before the server second on a slow send; the alias
/// address, which this store cannot pair to a chat, only at
/// the exact second, so another chat's same words at nearly
/// the same time are never eaten), media
/// by a fact of the file itself; the same chat first, then
/// its LID/phone alias shape. One local row per real copy,
/// so sending the same words twice still stands twice.
/// Nothing is resent: this only removes the local
/// placeholder the real copy replaces.
fn settle_stale_local(tx: &rusqlite::Transaction<'_>, message: &Message) -> rusqlite::Result<()> {
    let candidates = {
        let mut statement = tx.prepare_cached(
            "SELECT chat, id, sent_at, text, media_name, media_size, \
                    media_width, media_height, media_seconds \
             FROM messages \
             WHERE from_me = 1 AND delivery = 'sending' \
               AND id LIKE 'local-%' AND kind = ?1 \
               AND sent_at BETWEEN ?2 AND ?3",
        )?;
        let rows = statement.query_map(
            params![
                message.kind.label(),
                message.sent_at - 300,
                message.sent_at + 5
            ],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<i64>>(5)?,
                    row.get::<_, Option<i64>>(6)?,
                    row.get::<_, Option<i64>>(7)?,
                    row.get::<_, Option<i64>>(8)?,
                ))
            },
        )?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    let media = message.media.as_ref();
    let same = |candidate: &(
        String,
        String,
        i64,
        Option<String>,
        Option<String>,
        Option<i64>,
        Option<i64>,
        Option<i64>,
        Option<i64>,
    )| {
        if candidate.3 != message.text {
            return false;
        }
        match media {
            // Words (or a wordless kind: location, contact,
            // poll) and the second are the match.
            None => true,
            Some(media) => {
                matches!(
                    (candidate.5, media.size.and_then(|size| i64::try_from(size).ok())),
                    (Some(a), Some(b)) if a == b
                ) || matches!(
                    (&candidate.4, &media.file_name),
                    (Some(a), Some(b)) if a == b
                ) || matches!(
                    (
                        candidate.6,
                        candidate.7,
                        media.width.map(i64::from),
                        media.height.map(i64::from),
                    ),
                    (Some(a), Some(b), Some(c), Some(d)) if a == c && b == d
                ) || matches!(
                    (candidate.8, media.seconds.map(i64::from)),
                    (Some(a), Some(b)) if a == b
                )
            }
        }
    };
    let alias_shaped = |chat: &str| {
        let lid = |chat: &str| chat.ends_with("@lid");
        let phone = |chat: &str| chat.ends_with("@s.whatsapp.net");
        (lid(chat) && phone(message.chat.as_str())) || (phone(chat) && lid(message.chat.as_str()))
    };
    let chosen = candidates
        .iter()
        .filter(|candidate| same(candidate))
        .min_by_key(|candidate| {
            (
                candidate.0 != message.chat.as_str(),
                !alias_shaped(&candidate.0),
                (candidate.2 - message.sent_at).abs(),
            )
        })
        .filter(|candidate| {
            candidate.0 == message.chat.as_str()
                || (alias_shaped(&candidate.0) && candidate.2 == message.sent_at)
        });
    if let Some((chat, local_id, ..)) = chosen {
        tx.prepare_cached("DELETE FROM messages WHERE chat = ?1 AND id = ?2")?
            .execute(params![chat, local_id])?;
        natizap_ui::log_note("recovered sent message settled its stale local row");
    }
    Ok(())
}

/// A copy of `message` already filed under another address
/// (the chat's LID vs phone alias): merge what this copy
/// carries — media file and details above all — into the
/// standing row and report it handled, so the caller files
/// no second row. Own echoes already stood once this way;
/// received copies filed twice, once per address, and both
/// bubbles showed, crowding the window — recover asked the
/// phone again and every message duplicated. A received
/// copy matches by id and direction, as edits and deletions
/// already match by id alone: the second is not required,
/// so a copy whose timestamp rounds differently still lands
/// on the standing row and repeated recover/open files
/// nothing new. An own copy matches by id alone, as
/// before, its standing row possibly carrying the click
/// second where the echo carries the server's. The merge
/// mirrors the insert conflict below: standing values win,
/// this copy only fills what the standing row lacks (a
/// rebuilt-from-index row gains the real media key and link;
/// a real row gains the rebuilt copy's file on disk).
fn merge_elsewhere(tx: &rusqlite::Transaction<'_>, message: &Message) -> rusqlite::Result<bool> {
    if message.id.is_empty() {
        return Ok(false);
    }
    let elsewhere: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM messages \
         WHERE id = ?1 AND chat <> ?2 \
           AND (?3 = 1 OR from_me = ?3))",
        params![message.id, message.chat.as_str(), message.from_me],
        |row| row.get(0),
    )?;
    if !elsewhere {
        return Ok(false);
    }
    let quote = message.quote.as_ref();
    let media = message.media.as_ref();
    let hd = media.and_then(|media| media.hd_thumbnail.as_ref());
    let sound = media.and_then(|media| media.sound.as_deref());
    let link = message.link.as_ref();
    tx.prepare_cached(&format!(
        "UPDATE messages SET
             chat = CASE WHEN EXISTS (SELECT 1 FROM messages AS standing
                                      WHERE standing.id = ?1
                                        AND standing.chat = ?2)
                         THEN chat ELSE ?2 END,
             text = coalesce(text, ?5),
             sender = coalesce(sender, ?6),
             author = coalesce(author, ?7),
             quoted_id = coalesce(quoted_id, ?8),
             quoted_sender = coalesce(quoted_sender, ?9),
             quoted_summary = coalesce(quoted_summary, ?10),
             media_mime = coalesce(media_mime, ?11),
             media_name = coalesce(media_name, ?12),
             media_size = coalesce(media_size, ?13),
             media_width = coalesce(media_width, ?14),
             media_height = coalesce(media_height, ?15),
             media_seconds = coalesce(media_seconds, ?16),
             media_thumbnail = coalesce(media_thumbnail, ?17),
             media_direct_path = coalesce(media_direct_path, ?18),
             media_key = coalesce(media_key, ?19),
             media_sha256 = coalesce(media_sha256, ?20),
             media_enc_sha256 = coalesce(media_enc_sha256, ?21),
             media_waveform = coalesce(media_waveform, ?22),
             media_hd_thumbnail_path = coalesce(media_hd_thumbnail_path, ?23),
             media_hd_thumbnail_sha256 = coalesce(media_hd_thumbnail_sha256, ?24),
             media_hd_thumbnail_enc_sha256 = coalesce(media_hd_thumbnail_enc_sha256, ?25),
             sender_phone = coalesce(sender_phone, ?26),
             extra = coalesce(extra, ?27),
             forwarding = coalesce(forwarding, ?28),
             media_pages = coalesce(media_pages, ?29),
             link_url = coalesce(link_url, ?30),
             link_title = coalesce(link_title, ?31),
             link_description = coalesce(link_description, ?32),
             link_thumbnail = coalesce(link_thumbnail, ?33),
             secret = coalesce(secret, ?34),
             view_once = CASE
                 WHEN (CASE ?35
                           WHEN {opened} THEN 4 WHEN {sent} THEN 3
                           WHEN {sealed} THEN 2 WHEN {on_phone} THEN 1
                           ELSE 0 END)
                    > (CASE view_once
                           WHEN {opened} THEN 4 WHEN {sent} THEN 3
                           WHEN {sealed} THEN 2 WHEN {on_phone} THEN 1
                           ELSE 0 END)
                 THEN ?35 ELSE view_once END,
             media_file = CASE WHEN deleted = 0
                THEN coalesce(media_file, ?36) ELSE media_file END,
             media_gif = coalesce(media_gif, ?37),
             media_round = coalesce(media_round, ?38),
             sound_mime = coalesce(sound_mime, ?39),
             sound_size = coalesce(sound_size, ?40),
             sound_seconds = coalesce(sound_seconds, ?41),
             sound_direct_path = coalesce(sound_direct_path, ?42),
             sound_key = coalesce(sound_key, ?43),
             sound_sha256 = coalesce(sound_sha256, ?44),
             sound_enc_sha256 = coalesce(sound_enc_sha256, ?45),
             starred = max(starred, ?46),
             separate = max(separate, ?47)
         WHERE id = ?1 AND chat <> ?2
           AND (?3 = 1 OR from_me = ?3)",
        sealed = ViewOnce::Sealed.code(),
        opened = ViewOnce::Opened.code(),
        on_phone = ViewOnce::OnPhone.code(),
        sent = ViewOnce::Sent.code(),
    ))?
    .execute(params![
        message.id,
        message.chat.as_str(),
        message.from_me,
        message.sent_at,
        message.text,
        message.sender.as_ref().map(ChatId::as_str),
        message.author,
        quote.map(|quote| &quote.id),
        quote
            .and_then(|quote| quote.sender.as_ref())
            .map(ChatId::as_str),
        quote.and_then(|quote| quote.summary.as_ref()),
        media.and_then(|media| media.mime.as_ref()),
        media.and_then(|media| media.file_name.as_ref()),
        media
            .and_then(|media| media.size)
            .and_then(|size| i64::try_from(size).ok()),
        media.and_then(|media| media.width),
        media.and_then(|media| media.height),
        media.and_then(|media| media.seconds),
        media.and_then(|media| media.thumbnail.as_ref()),
        media.map(|media| &media.direct_path),
        media.map(|media| &media.media_key),
        media.map(|media| &media.file_sha256),
        media.map(|media| &media.file_enc_sha256),
        media.and_then(|media| media.waveform.as_ref()),
        hd.map(|hd| &hd.direct_path),
        hd.map(|hd| &hd.sha256),
        hd.map(|hd| &hd.enc_sha256),
        message.sender_phone.as_ref().map(ChatId::as_str),
        message.extra.as_ref().map(extra::encode),
        message.forwarding.map(|forwarding| match forwarding {
            Forwarding::Once => 1,
            Forwarding::Often => 2,
        }),
        media.and_then(|media| media.pages),
        link.and_then(|link| link.url.as_ref()),
        link.and_then(|link| link.title.as_ref()),
        link.and_then(|link| link.description.as_ref()),
        link.and_then(|link| link.thumbnail.as_ref()),
        message.secret,
        message.view_once.map(ViewOnce::code),
        message
            .media_file
            .as_ref()
            .map(|file| file.to_string_lossy()),
        media.map(|media| media.gif).filter(|gif| *gif),
        media.map(|media| media.round).filter(|round| *round),
        sound.and_then(|sound| sound.mime.as_ref()),
        sound
            .and_then(|sound| sound.size)
            .and_then(|size| i64::try_from(size).ok()),
        sound.and_then(|sound| sound.seconds),
        sound.map(|sound| &sound.direct_path),
        sound.map(|sound| &sound.media_key),
        sound.map(|sound| &sound.file_sha256),
        sound.map(|sound| &sound.file_enc_sha256),
        // A copy that arrives starred (history) keeps its star
        // (fix605); an unstarred copy never clears one, the
        // Starred change and the kept stars table decide that.
        message.starred,
        message.separate,
    ])?;
    Ok(true)
}

/// Files a message. A copy already there keeps what it holds, and only
/// gains the media details it lacks: messages filed before natizap read
/// media come again when the phone resends their history. Where a
/// view-once message stands is the exception: the stronger state wins
/// (opened, then sent, then sealed, then the phone-only placeholder),
/// so sealed content arriving after the placeholder overwrites it and
/// opens here, while the placeholder, or a resent history, never
/// downgrades sealed or opened.
fn insert(tx: &rusqlite::Transaction<'_>, message: &Message) -> rusqlite::Result<()> {
    // A view-once stub and its sealed content can be filed under
    // the chat's two addresses (LID vs phone), where the conflict
    // below never meets them: the stub would stand phone-only
    // beside a copy that opens. Reconcile by message id alone, as
    // edits and deletions already do.
    match message.view_once {
        Some(ViewOnce::OnPhone) => {
            let kept: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM messages
                                WHERE id = ?1 AND view_once IN (?2, ?3))",
                params![message.id, ViewOnce::Sealed.code(), ViewOnce::Opened.code()],
                |row| row.get(0),
            )?;
            if kept {
                return Ok(());
            }
        }
        Some(ViewOnce::Sealed) if message.media.is_some() => {
            tx.prepare_cached(
                "DELETE FROM messages
                 WHERE id = ?1 AND chat <> ?2 AND view_once = ?3",
            )?
            .execute(params![
                message.id,
                message.chat.as_str(),
                ViewOnce::OnPhone.code()
            ])?;
        }
        _ => {}
    }
    // A recovered media bubble and the phone's history copy
    // of the same media, under different ids in the same
    // chat: the index rebuild files the file on disk under
    // the id the index recorded, history files it under its
    // own, and each recovered file in an old chat doubled.
    // One index-shaped copy (file present, no media link)
    // beside a history copy of the same second, kind,
    // caption, direction and sender, with the same file or
    // the same size, is that one media message: merge the
    // file into the standing row and file no second bubble.
    // Existing doubles filed before this collapse at read
    // (dedupe_by_id), so opening or recovering shows one.
    {
        let media = message.media.as_ref();
        let index_copy =
            message.media_file.is_some() && media.is_none_or(|media| media.direct_path.is_empty());
        let history_copy = media.is_some_and(|media| !media.direct_path.is_empty());
        let size = media
            .and_then(|media| media.size)
            .and_then(|size| i64::try_from(size).ok())
            .filter(|size| *size > 0);
        if (index_copy || history_copy) && !message.id.is_empty() {
            let candidates = {
                let mut statement = tx.prepare_cached(
                    "SELECT id, sender, media_file, media_direct_path, media_size \
                     FROM messages WHERE chat = ?1 AND id <> ?2 \
                       AND id NOT LIKE 'local-%' AND from_me = ?3 \
                       AND kind = ?4 AND sent_at = ?5 \
                       AND coalesce(text, '') = coalesce(?6, '') \
                       AND deleted = ?7",
                )?;
                let rows = statement.query_map(
                    params![
                        message.chat.as_str(),
                        message.id,
                        message.from_me,
                        message.kind.label(),
                        message.sent_at,
                        message.text,
                        message.deleted
                    ],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, Option<String>>(1)?,
                            row.get::<_, Option<String>>(2)?,
                            row.get::<_, Option<String>>(3)?,
                            row.get::<_, Option<i64>>(4)?,
                        ))
                    },
                )?;
                rows.collect::<rusqlite::Result<Vec<_>>>()?
            };
            let file = message
                .media_file
                .as_ref()
                .map(|file| file.to_string_lossy().into_owned());
            let twin = candidates.into_iter().find(
                |(_, sender, standing_file, direct_path, standing_size)| {
                    let sender_ok = sender
                        .as_deref()
                        .zip(message.sender.as_ref().map(ChatId::as_str))
                        .is_none_or(|(standing, incoming)| standing == incoming);
                    if !sender_ok {
                        return false;
                    }
                    let standing_index =
                        standing_file.as_ref().is_some_and(|file| !file.is_empty())
                            && direct_path.as_ref().is_none_or(|path| path.is_empty());
                    let same_file = standing_file
                        .as_ref()
                        .zip(file.as_ref())
                        .is_some_and(|(standing, incoming)| standing == incoming);
                    let same_size = standing_size
                        .zip(size)
                        .is_some_and(|(standing, incoming)| standing == incoming);
                    (index_copy
                        && direct_path.as_ref().is_some_and(|path| !path.is_empty())
                        && (same_file || same_size))
                        || (history_copy && standing_index && same_size)
                },
            );
            if let Some((twin_id, ..)) = twin {
                tx.prepare_cached(
                    "UPDATE messages SET \
                         media_file = CASE WHEN deleted = 0 \
                            THEN coalesce(media_file, ?3) ELSE media_file END, \
                         media_name = coalesce(media_name, ?4), \
                         media_size = coalesce(media_size, ?5), \
                         text = coalesce(text, ?6) \
                     WHERE chat = ?1 AND id = ?2",
                )?
                .execute(params![
                    message.chat.as_str(),
                    twin_id,
                    file,
                    media.and_then(|media| media.file_name.as_ref()),
                    size,
                    message.text
                ])?;
                natizap_ui::log_note("recovered media copy merged into the standing bubble");
                return Ok(());
            }
        }
    }
    if message.from_me && !message.id.starts_with("local-") {
        // A copy already stored (history re-filing it) settles
        // nothing: it ate a legit new local row of the same
        // words sent near the old copy's second.
        let stored: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM messages WHERE id = ?1)",
            params![message.id],
            |row| row.get(0),
        )?;
        if !stored {
            // Accepted under one id, echo/history under another
            // (some chats): two settled rows, both ticked, phone
            // one. But same chat, kind, words and exact second
            // under a different settled id is also a legit
            // repeat — "ok" sent twice in one second, the same
            // file sent again — and merging on words alone ate
            // the second send. Merge only with evidence it is
            // the same message, and keep both when both stand
            // fully settled distinct:
            // - a local Sending row this copy would settle is
            //   a send of its own in flight (its Accepted may
            //   be the lost one): never twin-merge over it;
            // - an index-rebuilt copy (file on disk, no media
            //   link) that reaches here matched no standing
            //   media by file or size above, so it is a
            //   distinct send, never merged on words alone;
            // - differing secret, upload link, file hash,
            //   size, name or quote prove distinct sends,
            //   while an equal secret or upload link proves
            //   the same one;
            // - both delivered/read is two receipt-proven
            //   messages; one still only 'sent' beside the
            //   other is the accepted/echo pair.
            let local_pending: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM messages \
                 WHERE chat = ?1 AND id LIKE 'local-%' AND from_me = 1 \
                   AND delivery = 'sending' AND kind = ?2 \
                   AND coalesce(text, '') = coalesce(?3, '') \
                   AND sent_at BETWEEN ?4 AND ?5)",
                params![
                    message.chat.as_str(),
                    message.kind.label(),
                    message.text,
                    message.sent_at - 300,
                    message.sent_at + 5
                ],
                |row| row.get(0),
            )?;
            let index_copy = message.media_file.is_some()
                && message
                    .media
                    .as_ref()
                    .is_some_and(|media| media.direct_path.is_empty());
            let twin = if local_pending || index_copy {
                None
            } else {
                let candidates = {
                    let mut statement = tx.prepare_cached(
                        "SELECT id, delivery, secret, media_direct_path, \
                                media_sha256, media_size, media_name, quoted_id \
                         FROM messages WHERE chat = ?1 \
                         AND id <> ?2 AND id NOT LIKE 'local-%' AND from_me = 1 \
                         AND kind = ?3 AND sent_at = ?4 \
                         AND coalesce(text, '') = coalesce(?5, '') \
                         AND delivery IN ('sent', 'delivered', 'read')",
                    )?;
                    let rows = statement.query_map(
                        params![
                            message.chat.as_str(),
                            message.id,
                            message.kind.label(),
                            message.sent_at,
                            message.text
                        ],
                        |row| {
                            Ok((
                                row.get::<_, String>(0)?,
                                row.get::<_, String>(1)?,
                                row.get::<_, Option<Vec<u8>>>(2)?,
                                row.get::<_, Option<String>>(3)?,
                                row.get::<_, Option<Vec<u8>>>(4)?,
                                row.get::<_, Option<i64>>(5)?,
                                row.get::<_, Option<String>>(6)?,
                                row.get::<_, Option<String>>(7)?,
                            ))
                        },
                    )?;
                    rows.collect::<rusqlite::Result<Vec<_>>>()?
                };
                let media = message.media.as_ref();
                candidates.into_iter().find_map(
                    |(id, delivery, secret, direct_path, sha256, size, name, quoted_id)| {
                        fn both<'a, 'b>(
                            a: &'a Option<Vec<u8>>,
                            b: &'b Option<Vec<u8>>,
                        ) -> Option<(&'a Vec<u8>, &'b Vec<u8>)> {
                            a.as_ref()
                                .filter(|v| !v.is_empty())
                                .zip(b.as_ref().filter(|v| !v.is_empty()))
                        }
                        if let Some((standing, incoming)) = both(&secret, &message.secret) {
                            return (standing == incoming).then_some((id, delivery));
                        }
                        if let Some((standing, incoming)) =
                            direct_path.as_ref().filter(|path| !path.is_empty()).zip(
                                media
                                    .map(|media| &media.direct_path)
                                    .filter(|path| !path.is_empty()),
                            )
                        {
                            return (standing == incoming).then_some((id, delivery));
                        }
                        if both(&sha256, &media.map(|media| media.file_sha256.clone()))
                            .is_some_and(|(standing, incoming)| standing != incoming)
                        {
                            return None;
                        }
                        if size
                            .zip(
                                media
                                    .and_then(|media| media.size)
                                    .and_then(|size| i64::try_from(size).ok()),
                            )
                            .is_some_and(|(standing, incoming)| standing != incoming)
                        {
                            return None;
                        }
                        if name
                            .as_ref()
                            .zip(media.and_then(|media| media.file_name.as_ref()))
                            .is_some_and(|(standing, incoming)| standing != incoming)
                        {
                            return None;
                        }
                        if quoted_id
                            .as_ref()
                            .zip(message.quote.as_ref().map(|quote| &quote.id))
                            .is_some_and(|(standing, incoming)| standing != incoming)
                        {
                            return None;
                        }
                        let standing_settled = matches!(delivery.as_str(), "delivered" | "read");
                        let incoming_settled =
                            matches!(message.delivery, Delivery::Delivered | Delivery::Read);
                        (!standing_settled || !incoming_settled).then_some((id, delivery))
                    },
                )
            };
            if let Some((twin_id, twin_delivery)) = twin {
                let furthest = Delivery::from_name(&twin_delivery)
                    .unwrap_or(Delivery::Sent)
                    .max(message.delivery);
                tx.prepare_cached("UPDATE messages SET delivery = ?2 WHERE chat = ?1 AND id = ?3")?
                    .execute(params![message.chat.as_str(), furthest.name(), twin_id])?;
                natizap_ui::log_note("own copy under a second id merged into the standing row");
                return Ok(());
            }
            settle_stale_local(tx, message)?;
        }
    }
    // A copy under the chat's other address (LID vs phone),
    // own echo or received: one message, one row, and it
    // never moves. Deleting the standing row and re-filing
    // under the other address took the bubble out of the
    // open chat whenever that alias was not among the seat's
    // addresses, while the list preview (its own
    // subscription) still showed it; filing both showed the
    // bubble twice. Merge this copy's details into the
    // standing row instead.
    if merge_elsewhere(tx, message)? {
        return Ok(());
    }
    // An own message the server nacked stands failed however it
    // is filed here (echo, history): the nack outranks the copy.
    let delivery = if message.from_me
        && tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM nacked WHERE message_id = ?1)",
            params![message.id],
            |row| row.get::<_, bool>(0),
        )? {
        Delivery::Failed
    } else {
        message.delivery
    };
    let quote = message.quote.as_ref();
    let media = message.media.as_ref();
    let hd = media.and_then(|media| media.hd_thumbnail.as_ref());
    let sound = media.and_then(|media| media.sound.as_deref());
    let link = message.link.as_ref();
    tx.prepare_cached(&format!(
        "INSERT INTO messages (chat, id, from_me, sender, author, sent_at,
             kind, text, edited, deleted, delivery, quoted_id, quoted_sender,
             quoted_summary, media_mime, media_name, media_size, media_width,
             media_height, media_seconds, media_thumbnail, media_direct_path,
             media_key, media_sha256, media_enc_sha256, media_file, media_waveform,
             media_hd_thumbnail_path, media_hd_thumbnail_sha256,
             media_hd_thumbnail_enc_sha256, sender_phone, extra, forwarding, media_pages,
             link_url, link_title, link_description, link_thumbnail, secret, view_once,
             media_gif, media_round, sound_mime, sound_size, sound_seconds,
             sound_direct_path, sound_key, sound_sha256, sound_enc_sha256, starred, separate)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14,
             ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28,
             ?29, ?30, ?31, ?32, ?33, ?34, ?35, ?36, ?37, ?38, ?39, ?40, ?41, ?42,
             ?43, ?44, ?45, ?46, ?47, ?48, ?49, ?50, ?51)
             ON CONFLICT (chat, id) DO UPDATE SET
                 media_mime = coalesce(media_mime, excluded.media_mime),
                 media_name = coalesce(media_name, excluded.media_name),
                 media_size = coalesce(media_size, excluded.media_size),
                 media_width = coalesce(media_width, excluded.media_width),
                 media_height = coalesce(media_height, excluded.media_height),
                 media_seconds = coalesce(media_seconds, excluded.media_seconds),
                 media_thumbnail = coalesce(media_thumbnail, excluded.media_thumbnail),
                 media_direct_path = coalesce(media_direct_path, excluded.media_direct_path),
                 media_key = coalesce(media_key, excluded.media_key),
                 media_sha256 = coalesce(media_sha256, excluded.media_sha256),
                 media_enc_sha256 = coalesce(media_enc_sha256, excluded.media_enc_sha256),
                 media_waveform = coalesce(media_waveform, excluded.media_waveform),
                 media_hd_thumbnail_path = coalesce(media_hd_thumbnail_path, excluded.media_hd_thumbnail_path),
                 media_hd_thumbnail_sha256 = coalesce(media_hd_thumbnail_sha256, excluded.media_hd_thumbnail_sha256),
                 media_hd_thumbnail_enc_sha256 = coalesce(media_hd_thumbnail_enc_sha256, excluded.media_hd_thumbnail_enc_sha256),
                 sender_phone = coalesce(sender_phone, excluded.sender_phone),
                 extra = CASE
                     WHEN extra LIKE 'call' || char(9) || '%'
                      AND excluded.extra LIKE 'call' || char(9) || '%'
                      AND (extra LIKE '%' || char(9) || 'missed' || char(9) || '%'
                        OR extra LIKE '%' || char(9) || 'declined' || char(9) || '%')
                      AND (excluded.extra LIKE '%' || char(9) || 'answered' || char(9) || '%'
                        OR excluded.extra LIKE '%' || char(9) || 'answered_elsewhere' || char(9) || '%')
                     THEN excluded.extra
                     ELSE coalesce(extra, excluded.extra) END,
                 kind = CASE
                     WHEN kind IN ('Missed voice call', 'Missed video call')
                      AND excluded.kind IN ('Voice call', 'Video call')
                      AND excluded.extra LIKE 'call' || char(9) || '%'
                      AND (excluded.extra LIKE '%' || char(9) || 'answered' || char(9) || '%'
                        OR excluded.extra LIKE '%' || char(9) || 'answered_elsewhere' || char(9) || '%')
                     THEN excluded.kind ELSE kind END,
                 forwarding = coalesce(forwarding, excluded.forwarding),
                 media_pages = coalesce(media_pages, excluded.media_pages),
                 link_url = coalesce(link_url, excluded.link_url),
                 link_title = coalesce(link_title, excluded.link_title),
                 link_description = coalesce(link_description, excluded.link_description),
                 link_thumbnail = coalesce(link_thumbnail, excluded.link_thumbnail),
                 secret = coalesce(secret, excluded.secret),
                 view_once = CASE
                     WHEN (CASE excluded.view_once
                               WHEN {opened} THEN 4 WHEN {sent} THEN 3
                               WHEN {sealed} THEN 2 WHEN {on_phone} THEN 1
                               ELSE 0 END)
                        > (CASE view_once
                               WHEN {opened} THEN 4 WHEN {sent} THEN 3
                               WHEN {sealed} THEN 2 WHEN {on_phone} THEN 1
                               ELSE 0 END)
                     THEN excluded.view_once ELSE view_once END,
                 media_file = CASE WHEN deleted = 0
                    THEN coalesce(media_file, excluded.media_file) ELSE media_file END,
                media_gif = coalesce(media_gif, excluded.media_gif), media_round = coalesce(media_round, excluded.media_round),
                 sound_mime = coalesce(sound_mime, excluded.sound_mime),
                 sound_size = coalesce(sound_size, excluded.sound_size),
                 sound_seconds = coalesce(sound_seconds, excluded.sound_seconds),
                 sound_direct_path = coalesce(sound_direct_path, excluded.sound_direct_path),
                 sound_key = coalesce(sound_key, excluded.sound_key),
                 sound_sha256 = coalesce(sound_sha256, excluded.sound_sha256),
                 sound_enc_sha256 = coalesce(sound_enc_sha256, excluded.sound_enc_sha256),
                 starred = max(starred, excluded.starred),
                 separate = max(separate, excluded.separate)",
        sealed = ViewOnce::Sealed.code(),
        opened = ViewOnce::Opened.code(),
        on_phone = ViewOnce::OnPhone.code(),
        sent = ViewOnce::Sent.code(),
    ))?
    .execute(params![
        message.chat.as_str(),
        message.id,
        message.from_me,
        message.sender.as_ref().map(ChatId::as_str),
        message.author,
        message.sent_at,
        message.kind.label(),
        message.text,
        message.edited,
        message.deleted,
        delivery.name(),
        quote.map(|quote| &quote.id),
        quote
            .and_then(|quote| quote.sender.as_ref())
            .map(ChatId::as_str),
        quote.and_then(|quote| quote.summary.as_ref()),
        media.and_then(|media| media.mime.as_ref()),
        media.and_then(|media| media.file_name.as_ref()),
        media
            .and_then(|media| media.size)
            .and_then(|size| i64::try_from(size).ok()),
        media.and_then(|media| media.width),
        media.and_then(|media| media.height),
        media.and_then(|media| media.seconds),
        media.and_then(|media| media.thumbnail.as_ref()),
        media.map(|media| &media.direct_path),
        media.map(|media| &media.media_key),
        media.map(|media| &media.file_sha256),
        media.map(|media| &media.file_enc_sha256),
        message
            .media_file
            .as_ref()
            .map(|file| file.to_string_lossy()),
        media.and_then(|media| media.waveform.as_ref()),
        hd.map(|hd| &hd.direct_path),
        hd.map(|hd| &hd.sha256),
        hd.map(|hd| &hd.enc_sha256),
        message.sender_phone.as_ref().map(ChatId::as_str),
        message.extra.as_ref().map(extra::encode),
        message.forwarding.map(|forwarding| match forwarding {
            Forwarding::Once => 1,
            Forwarding::Often => 2,
        }),
        media.and_then(|media| media.pages),
        link.and_then(|link| link.url.as_ref()),
        link.and_then(|link| link.title.as_ref()),
        link.and_then(|link| link.description.as_ref()),
        link.and_then(|link| link.thumbnail.as_ref()),
        message.secret,
        message.view_once.map(ViewOnce::code),
        media.map(|media| media.gif).filter(|gif| *gif),
        media.map(|media| media.round).filter(|round| *round),
        sound.and_then(|sound| sound.mime.as_ref()),
        sound
            .and_then(|sound| sound.size)
            .and_then(|size| i64::try_from(size).ok()),
        sound.and_then(|sound| sound.seconds),
        sound.map(|sound| &sound.direct_path),
        sound.map(|sound| &sound.media_key),
        sound.map(|sound| &sound.file_sha256),
        sound.map(|sound| &sound.file_enc_sha256),
        message.starred,
        message.separate,
    ])?;

    Ok(())
}

mod extra;
mod votes;

pub(crate) use votes::Vote;
mod backlog;
mod drafts;
mod photo_drafts;
mod photo_text;
mod quick;
mod transcripts;
mod translations;
pub(crate) use quick::QuickReply;
mod receipts;
mod reminders;
pub(crate) use reminders::Reminder;
mod scheduled;
pub(crate) use scheduled::Scheduled;
mod activity;
mod forget;
mod gifs;
mod history_share;
mod library;
pub(crate) use library::{ContactCount, LibraryPage, LibraryQuery, Shelf, ShelfTotals};
mod rows;
mod search;
mod storage;
mod view_once;

use rows::message_from_row;

/// Moves messages this account sent forward to `delivery`, as `by`'s
/// phone said at `at`, and keeps who got and read each.
fn progress(
    tx: &rusqlite::Transaction<'_>,
    ids: &[String],
    delivery: Delivery,
    by: &ChatId,
    at: i64,
) -> rusqlite::Result<()> {
    receipts::keep(tx, ids, by, delivery, at)?;
    // Receipts arrive out of order; a message only moves forward.
    let behind: Vec<&str> = Delivery::ALL
        .into_iter()
        .filter(|state| (Delivery::Sending..delivery).contains(state))
        .map(Delivery::name)
        .collect();
    let mut progress = tx.prepare_cached(&format!(
        "UPDATE messages SET delivery = ?1
         WHERE id = ?2 AND from_me = 1 AND delivery IN ('{}')",
        behind.join("', '")
    ))?;
    for id in ids {
        progress.execute(params![delivery.name(), id])?;
    }
    Ok(())
}

/// Records where a still of `message_id`'s video was saved.
fn save_poster(
    tx: &rusqlite::Transaction<'_>,
    message_id: &str,
    file: &Path,
) -> rusqlite::Result<()> {
    tx.prepare_cached("UPDATE messages SET media_poster = ?2 WHERE id = ?1 AND deleted = 0")?
        .execute(params![message_id, file.to_string_lossy()])
        .map(drop)
}

/// Records where `message_id`'s attachment was downloaded to, and the link
/// it now lives at when it had to be uploaded again.
fn save_media(
    tx: &rusqlite::Transaction<'_>,
    message_id: &str,
    file: &Path,
    direct_path: Option<&str>,
) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "UPDATE messages SET media_file = ?2, media_forgotten = NULL, \
         media_direct_path = COALESCE(?3, media_direct_path) WHERE id = ?1 AND deleted = 0",
    )?
    .execute(params![message_id, file.to_string_lossy(), direct_path])?;
    // The file landed: it is neither gone nor resting, whatever
    // an earlier refusal said.
    tx.prepare_cached("DELETE FROM media_gone WHERE message_id = ?1")?
        .execute(params![message_id])?;
    tx.prepare_cached("DELETE FROM media_retry WHERE message_id = ?1")?
        .execute(params![message_id])?;
    Ok(())
}

/// When a media link stops working, from the `oe=` expiry WhatsApp
/// stamps in the direct path (hex Unix seconds), as the protocol
/// crate reads it. No stamp, no known expiry.
fn link_expires_at(direct_path: &str) -> Option<i64> {
    let (_, query) = direct_path.split_once('?')?;
    let hex = query.split('&').find_map(|pair| pair.strip_prefix("oe="))?;
    i64::from_str_radix(hex, 16).ok()
}

/// One row the thumbnail cleanup judges.
struct ThumbRow {
    rowid: i64,
    kind: String,
    sent_at: i64,
    deleted: bool,
    view_once: bool,
    file: Option<String>,
    poster: Option<String>,
    direct_path: Option<String>,
    media_bytes: i64,
    link_bytes: i64,
}

/// Why a database thumbnail may go, counted for the log.
#[derive(Default)]
struct ThumbTrim {
    downloaded: usize,
    expired: usize,
    deleted: usize,
    link: usize,
    bytes: i64,
}

/// Clears database thumbnails that no longer earn their bytes, at
/// most weekly, and vacuums when that freed enough to matter.
///
/// A media thumbnail goes only when its preview survives without
/// it or the file is beyond fetching:
///
/// - the message is deleted for everyone (placeholder only);
/// - the preview is remade from what is on this computer: a
///   photo/sticker whose file is here, or any kind whose poster
///   still is here (a downloaded video or document without a
///   poster still shows the thumbnail, so it stays);
/// - the file was never downloaded (or its recorded file is
///   gone), the message is over 180 days old, and its link
///   expired over 30 days ago — or it never carried a link to
///   download from. WhatsApp's hosts refuse such files; only a
///   sender re-upload could revive one, and the placeholder
///   still offers that tap, just without a preview.
///
/// A recent not-downloaded file keeps its preview, as does every
/// view-once message. A link preview picture goes when its
/// message is deleted or over a year old; its title and
/// description stay.
///
/// Vacuum runs only when at least 8 MiB sits in free pages and a
/// day has passed since the last try, and only after
/// `quick_check` passes. SQLite builds the vacuumed copy beside
/// the store and swaps it in whole, so a failure or a power cut
/// leaves the original store untouched; no separate backup copy
/// is kept, which would double the folder it is shrinking.
fn trim_thumbnails(connection: &mut Connection) -> rusqlite::Result<()> {
    const DAY: i64 = 24 * 60 * 60;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
        });
    let stamp: Option<(i64, i64)> = connection
        .query_row("SELECT at, vacuum_at FROM thumb_trim LIMIT 1", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .map(Some)
        .or_else(|error| match error {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            error => Err(error),
        })?;
    let (last, vacuum_at) = stamp.unwrap_or((0, 0));
    let mut at = last;
    if now - last >= 7 * DAY {
        at = now;
        let rows = {
            let mut statement = connection.prepare(
                "SELECT rowid, kind, sent_at, deleted, view_once, \
                 media_file, media_poster, media_direct_path, \
                 COALESCE(length(media_thumbnail), 0), \
                 COALESCE(length(link_thumbnail), 0) \
                 FROM messages \
                 WHERE media_thumbnail IS NOT NULL OR link_thumbnail IS NOT NULL",
            )?;
            let rows = statement
                .query_map([], |row| {
                    Ok(ThumbRow {
                        rowid: row.get(0)?,
                        kind: row.get(1)?,
                        sent_at: row.get(2)?,
                        deleted: row.get::<_, i64>(3)? != 0,
                        view_once: row.get::<_, Option<i64>>(4)?.is_some(),
                        file: row.get(5)?,
                        poster: row.get(6)?,
                        direct_path: row.get(7)?,
                        media_bytes: row.get(8)?,
                        link_bytes: row.get(9)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        let mut trim = ThumbTrim::default();
        let (mut clear_media, mut clear_link) = (Vec::new(), Vec::new());
        for row in rows {
            if row.media_bytes > 0 && !row.view_once {
                let here = |path: &Option<String>| {
                    path.as_deref().is_some_and(|path| Path::new(path).exists())
                };
                let remade = here(&row.poster)
                    || matches!(row.kind.as_str(), "Photo" | "Sticker") && here(&row.file);
                let beyond_fetching = !here(&row.file)
                    && now - row.sent_at > 180 * DAY
                    && match row.direct_path.as_deref() {
                        None | Some("") => true,
                        Some(path) => link_expires_at(path).is_some_and(|at| now - at > 30 * DAY),
                    };
                let reason = if row.deleted {
                    Some(&mut trim.deleted)
                } else if remade {
                    Some(&mut trim.downloaded)
                } else if beyond_fetching {
                    Some(&mut trim.expired)
                } else {
                    None
                };
                if let Some(count) = reason {
                    *count += 1;
                    trim.bytes += row.media_bytes;
                    clear_media.push(row.rowid);
                }
            }
            if row.link_bytes > 0 && (row.deleted || now - row.sent_at > 365 * DAY) {
                trim.link += 1;
                trim.bytes += row.link_bytes;
                clear_link.push(row.rowid);
            }
        }
        let tx = connection.transaction()?;
        for rowid in &clear_media {
            tx.prepare_cached("UPDATE messages SET media_thumbnail = NULL WHERE rowid = ?1")?
                .execute(params![rowid])?;
        }
        for rowid in &clear_link {
            tx.prepare_cached("UPDATE messages SET link_thumbnail = NULL WHERE rowid = ?1")?
                .execute(params![rowid])?;
        }
        tx.execute_batch("DELETE FROM thumb_trim;")?;
        tx.execute(
            "INSERT INTO thumb_trim (at, vacuum_at) VALUES (?1, ?2)",
            params![now, vacuum_at],
        )?;
        tx.commit()?;
        if trim.bytes > 0 {
            tracing::info!(
                downloaded = trim.downloaded,
                expired = trim.expired,
                deleted = trim.deleted,
                link = trim.link,
                bytes = trim.bytes,
                "database thumbnails trimmed"
            );
        }
    }
    // Freed thumbnail bytes sit in free pages until a vacuum
    // gives them back to the disk.
    let page_size: i64 = connection.query_row("PRAGMA page_size", [], |row| row.get(0))?;
    let free_pages: i64 = connection.query_row("PRAGMA freelist_count", [], |row| row.get(0))?;
    if free_pages * page_size < 8 * 1024 * 1024 || now - vacuum_at < DAY {
        return Ok(());
    }
    // Stamp the try first: a vacuum that keeps failing (another
    // copy holding the store, a full disk) is retried tomorrow,
    // not on every open today.
    connection.execute_batch("DELETE FROM thumb_trim;")?;
    connection.execute(
        "INSERT INTO thumb_trim (at, vacuum_at) VALUES (?1, ?2)",
        params![at, now],
    )?;
    let check: String = connection.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
    if check != "ok" {
        tracing::warn!(check, "store quick_check failed, vacuum skipped");
        return Ok(());
    }
    connection.execute_batch("VACUUM")?;
    tracing::info!(
        freed_bytes = free_pages * page_size,
        "message store vacuumed after thumbnail cleanup"
    );
    Ok(())
}

#[cfg(test)]
mod tests;
