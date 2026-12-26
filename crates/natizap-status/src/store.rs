//! The status updates of the last day, and who saw this account's own, on
//! disk in `status.db`, so they show at once and offline.

use std::path::{Path, PathBuf};

use natizap_protocol::{ChatId, ContentKind, Media, StatusLink};
use rusqlite::{Connection, Row, params};

use crate::post::{DAY, Post};
use crate::saver::SavedStatus;

/// Schema history: `MIGRATIONS[n]` upgrades a store from version `n` to
/// `n + 1`. Stores are migrated, never rebuilt.
const MIGRATIONS: &[&str] = &[
    "CREATE TABLE posts (
        poster TEXT NOT NULL,
        id TEXT NOT NULL,
        sent_at INTEGER NOT NULL,
        kind TEXT NOT NULL,
        text TEXT,
        background INTEGER,
        author TEXT,
        mine INTEGER NOT NULL,
        seen INTEGER NOT NULL,
        file TEXT,
        media_mime TEXT,
        media_size INTEGER,
        media_width INTEGER,
        media_height INTEGER,
        media_seconds INTEGER,
        media_thumbnail BLOB,
        media_direct_path TEXT,
        media_key BLOB,
        media_sha256 BLOB,
        media_enc_sha256 BLOB,
        PRIMARY KEY (poster, id)
    );
    CREATE TABLE viewers (
        id TEXT NOT NULL,
        viewer TEXT NOT NULL,
        seen_at INTEGER NOT NULL,
        PRIMARY KEY (id, viewer)
    );",
    "ALTER TABLE posts ADD COLUMN link_label TEXT;
    ALTER TABLE posts ADD COLUMN link_url TEXT;",
    // The status saver: favourite posters, whether their statuses save
    // on their own, and the copies kept. Saved copies outlive the
    // day's posts, so they are their own table, never swept with them.
    "CREATE TABLE saver_favourites (
        chat TEXT PRIMARY KEY
    );
    CREATE TABLE saver_settings (
        key TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );
    CREATE TABLE saved_statuses (
        poster TEXT NOT NULL,
        id TEXT NOT NULL,
        sent_at INTEGER NOT NULL,
        kind TEXT NOT NULL,
        text TEXT,
        file TEXT NOT NULL,
        PRIMARY KEY (poster, id)
    );",
    // Which favourites auto-save is chosen per contact, beside the
    // favourite itself; favourites kept before this choice existed
    // auto-save, as they did under the one switch for all of them.
    "ALTER TABLE saver_favourites ADD COLUMN auto_save INTEGER NOT NULL DEFAULT 1;",
    // Posts seen on another device, by id: word of one often comes
    // before the post itself, which still has to be decrypted or synced.
    "CREATE TABLE seen_elsewhere (id TEXT PRIMARY KEY, at INTEGER NOT NULL);",
];

/// Someone who saw one of this account's posts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Viewer {
    /// Which post.
    pub id: String,
    /// Who saw it.
    pub viewer: ChatId,
    /// When, in Unix seconds.
    pub seen_at: i64,
}

/// A change to the stored status updates.
#[derive(Debug, Clone)]
pub(crate) enum Change {
    /// A post arrived; one already kept keeps its file, and stays seen
    /// once either copy was.
    Posted(Box<Post>),
    /// The poster deleted it.
    Removed { poster: ChatId, id: String },
    /// This account saw it.
    Seen { poster: ChatId, id: String },
    /// This account saw it on another device, which names it by id alone.
    SeenElsewhere { id: String, at: i64 },
    /// Its photo or video was downloaded to `file`.
    Downloaded {
        poster: ChatId,
        id: String,
        file: PathBuf,
    },
    /// Its downloaded file is gone or empty, so it downloads again.
    FileLost { poster: ChatId, id: String },
    /// Someone saw one of this account's posts.
    Viewed(Viewer),
    /// A poster became a favourite of the saver, or stopped being one.
    Favourite { chat: ChatId, on: bool },
    /// Favourite posters' statuses save on their own, or stop doing so.
    AutoSave(bool),
    /// One favourite's statuses save on their own, or stop doing so.
    FavouriteAutoSave { chat: ChatId, on: bool },
    /// A copy of a status was kept in the download folder.
    Saved(Box<SavedStatus>),
    /// A kept copy was deleted; its file goes with it.
    SavedRemoved { poster: ChatId, id: String },
}

pub(crate) struct StatusStore {
    connection: Connection,
}

impl StatusStore {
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

    /// Applies `changes`, answering the downloaded files of posts
    /// their poster deleted, for the caller to remove from disk.
    pub(crate) fn apply(&mut self, changes: &[Change]) -> rusqlite::Result<Vec<PathBuf>> {
        let tx = self.connection.transaction()?;
        let mut gone = Vec::new();
        for change in changes {
            match change {
                Change::Posted(post) => insert(&tx, post)?,
                Change::Removed { poster, id } => {
                    if let Ok(Some(file)) = tx.query_row(
                        "SELECT file FROM posts WHERE poster = ?1 AND id = ?2",
                        params![poster.as_str(), id],
                        |row| row.get::<_, Option<String>>(0),
                    ) {
                        gone.push(PathBuf::from(file));
                    }
                    tx.execute(
                        "DELETE FROM posts WHERE poster = ?1 AND id = ?2",
                        params![poster.as_str(), id],
                    )?;
                }
                Change::Seen { poster, id } => {
                    tx.execute(
                        "UPDATE posts SET seen = 1 WHERE poster = ?1 AND id = ?2",
                        params![poster.as_str(), id],
                    )?;
                }
                Change::SeenElsewhere { id, at } => {
                    tx.execute("UPDATE posts SET seen = 1 WHERE id = ?1", params![id])?;
                    tx.execute(
                        "INSERT OR REPLACE INTO seen_elsewhere VALUES (?1, ?2)",
                        params![id, at],
                    )?;
                }
                Change::Downloaded { poster, id, file } => {
                    tx.execute(
                        "UPDATE posts SET file = ?3 WHERE poster = ?1 AND id = ?2",
                        params![poster.as_str(), id, file.to_string_lossy()],
                    )?;
                }
                Change::FileLost { poster, id } => {
                    tx.execute(
                        "UPDATE posts SET file = NULL WHERE poster = ?1 AND id = ?2",
                        params![poster.as_str(), id],
                    )?;
                }
                Change::Viewed(viewer) => {
                    tx.execute(
                        "INSERT OR IGNORE INTO viewers VALUES (?1, ?2, ?3)",
                        params![viewer.id, viewer.viewer.as_str(), viewer.seen_at],
                    )?;
                }
                Change::Favourite { chat, on } => {
                    if *on {
                        tx.execute(
                            "INSERT OR IGNORE INTO saver_favourites (chat, auto_save)
                             VALUES (?1, 1)",
                            params![chat.as_str()],
                        )?;
                    } else {
                        tx.execute(
                            "DELETE FROM saver_favourites WHERE chat = ?1",
                            params![chat.as_str()],
                        )?;
                    }
                }
                Change::AutoSave(on) => {
                    tx.execute(
                        "INSERT INTO saver_settings VALUES ('autosave', ?1)
                         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                        params![if *on { "on" } else { "off" }],
                    )?;
                }
                Change::FavouriteAutoSave { chat, on } => {
                    tx.execute(
                        "UPDATE saver_favourites SET auto_save = ?2 WHERE chat = ?1",
                        params![chat.as_str(), on],
                    )?;
                }
                Change::Saved(saved) => {
                    tx.execute(
                        "INSERT INTO saved_statuses VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                         ON CONFLICT (poster, id) DO UPDATE SET file = excluded.file,
                             text = excluded.text",
                        params![
                            saved.poster.as_str(),
                            saved.id,
                            saved.sent_at,
                            saved.kind.label(),
                            saved.text,
                            saved.file.to_string_lossy(),
                        ],
                    )?;
                }
                Change::SavedRemoved { poster, id } => {
                    tx.execute(
                        "DELETE FROM saved_statuses WHERE poster = ?1 AND id = ?2",
                        params![poster.as_str(), id],
                    )?;
                }
            }
        }
        tx.commit()?;
        Ok(gone)
    }

    /// Every post of the day before `now`, oldest first, with the
    /// downloaded files of the posts that expired; older ones and
    /// their viewers are forgotten. Kept copies in
    /// `saved_statuses` are never swept with them.
    pub(crate) fn recent(&mut self, now: i64) -> rusqlite::Result<(Vec<Post>, Vec<PathBuf>)> {
        let since = now - DAY;
        let expired: Vec<PathBuf> = self
            .connection
            .prepare("SELECT file FROM posts WHERE sent_at < ?1 AND file IS NOT NULL")?
            .query_map(params![since], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .map(PathBuf::from)
            .collect();
        self.connection.execute(
            "DELETE FROM viewers WHERE id IN (SELECT id FROM posts WHERE sent_at < ?1)",
            params![since],
        )?;
        self.connection
            .execute("DELETE FROM posts WHERE sent_at < ?1", params![since])?;
        self.connection
            .execute("DELETE FROM seen_elsewhere WHERE at < ?1", params![since])?;
        let posts = self
            .connection
            .prepare("SELECT * FROM posts ORDER BY sent_at")?
            .query_map([], post_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok((posts, expired))
    }

    /// Who saw this account's posts, earliest first.
    pub(crate) fn viewers(&self) -> rusqlite::Result<Vec<Viewer>> {
        self.connection
            .prepare("SELECT id, viewer, seen_at FROM viewers ORDER BY seen_at")?
            .query_map([], |row| {
                Ok(Viewer {
                    id: row.get(0)?,
                    viewer: ChatId::new(&row.get::<_, String>(1)?),
                    seen_at: row.get(2)?,
                })
            })?
            .collect()
    }
}

impl StatusStore {
    /// The saver favourites, in the order they were added, each
    /// with whether their statuses save on their own.
    pub(crate) fn favourites(&self) -> rusqlite::Result<Vec<(ChatId, bool)>> {
        self.connection
            .prepare("SELECT chat, auto_save FROM saver_favourites ORDER BY rowid")?
            .query_map([], |row| {
                Ok((ChatId::new(&row.get::<_, String>(0)?), row.get(1)?))
            })?
            .collect()
    }

    /// Whether favourite posters' statuses save on their own.
    pub(crate) fn auto_save(&self) -> rusqlite::Result<bool> {
        let value: Option<String> = self
            .connection
            .query_row(
                "SELECT value FROM saver_settings WHERE key = 'autosave'",
                [],
                |row| row.get(0),
            )
            .ok();
        Ok(value.as_deref() == Some("on"))
    }

    /// Every kept copy, newest first; these stay past the day the
    /// status itself lasts.
    pub(crate) fn saved(&self) -> rusqlite::Result<Vec<SavedStatus>> {
        self.connection
            .prepare("SELECT * FROM saved_statuses ORDER BY sent_at DESC")?
            .query_map([], |row| {
                Ok(SavedStatus {
                    poster: ChatId::new(&row.get::<_, String>("poster")?),
                    id: row.get("id")?,
                    sent_at: row.get("sent_at")?,
                    kind: ContentKind::from_label(&row.get::<_, String>("kind")?)
                        .unwrap_or(ContentKind::Photo),
                    text: row.get("text")?,
                    file: PathBuf::from(row.get::<_, String>("file")?),
                })
            })?
            .collect()
    }
}

fn insert(tx: &rusqlite::Transaction<'_>, post: &Post) -> rusqlite::Result<()> {
    let media = post.media.as_ref();
    tx.prepare_cached(
        "INSERT INTO posts (poster, id, sent_at, kind, text, background, author, mine, seen,
         file, media_mime, media_size, media_width, media_height, media_seconds,
         media_thumbnail, media_direct_path, media_key, media_sha256, media_enc_sha256,
         link_label, link_url)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8,
         ?9 OR EXISTS (SELECT 1 FROM seen_elsewhere WHERE id = ?2), ?10, ?11, ?12, ?13, ?14,
         ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22)
         ON CONFLICT (poster, id) DO UPDATE SET text = excluded.text,
         seen = seen OR excluded.seen",
    )?
    .execute(params![
        post.poster.as_str(),
        post.id,
        post.sent_at,
        post.kind.label(),
        post.text,
        post.background,
        post.author,
        post.mine,
        post.seen,
        post.file.as_ref().map(|file| file.to_string_lossy()),
        media.and_then(|m| m.mime.as_ref()),
        media
            .and_then(|m| m.size)
            .and_then(|size| i64::try_from(size).ok()),
        media.and_then(|m| m.width),
        media.and_then(|m| m.height),
        media.and_then(|m| m.seconds),
        media.and_then(|m| m.thumbnail.as_ref()),
        media.map(|m| &m.direct_path),
        media.map(|m| &m.media_key),
        media.map(|m| &m.file_sha256),
        media.map(|m| &m.file_enc_sha256),
        post.link.as_ref().map(|link| &link.label),
        post.link.as_ref().and_then(|link| link.url.as_ref()),
    ])?;
    Ok(())
}

fn post_from_row(row: &Row<'_>) -> rusqlite::Result<Post> {
    let direct_path: Option<String> = row.get("media_direct_path")?;
    let media = match direct_path {
        Some(direct_path) => Some(Media {
            mime: row.get("media_mime")?,
            size: row
                .get::<_, Option<i64>>("media_size")?
                .and_then(|size| u64::try_from(size).ok()),
            width: row.get("media_width")?,
            height: row.get("media_height")?,
            seconds: row.get("media_seconds")?,
            thumbnail: row.get("media_thumbnail")?,
            direct_path,
            media_key: row
                .get::<_, Option<Vec<u8>>>("media_key")?
                .unwrap_or_default(),
            file_sha256: row
                .get::<_, Option<Vec<u8>>>("media_sha256")?
                .unwrap_or_default(),
            file_enc_sha256: row
                .get::<_, Option<Vec<u8>>>("media_enc_sha256")?
                .unwrap_or_default(),
            ..Media::default()
        }),
        None => None,
    };
    Ok(Post {
        poster: ChatId::new(&row.get::<_, String>("poster")?),
        id: row.get("id")?,
        sent_at: row.get("sent_at")?,
        kind: ContentKind::from_label(&row.get::<_, String>("kind")?).unwrap_or(ContentKind::Text),
        text: row.get("text")?,
        background: row.get("background")?,
        author: row.get("author")?,
        media,
        file: row.get::<_, Option<String>>("file")?.map(PathBuf::from),
        seen: row.get("seen")?,
        mine: row.get("mine")?,
        link: row
            .get::<_, Option<String>>("link_label")?
            .map(|label| -> rusqlite::Result<StatusLink> {
                Ok(StatusLink {
                    label,
                    url: row.get("link_url")?,
                })
            })
            .transpose()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_migration_runs() -> rusqlite::Result<()> {
        // A fresh store applies every migration: a broken one fails
        // here instead of silently dropping the feature to memory.
        let store = StatusStore::in_memory()?;
        let version: i64 = store
            .connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))?;
        assert_eq!(version, MIGRATIONS.len() as i64);
        Ok(())
    }

    fn post(id: &str, sent_at: i64) -> Post {
        Post {
            poster: ChatId::new("1@lid"),
            id: id.into(),
            sent_at,
            kind: ContentKind::Photo,
            text: Some("caption".into()),
            background: None,
            author: Some("Ana".into()),
            media: Some(Media {
                direct_path: "/v/1".into(),
                media_key: vec![1, 2],
                ..Media::default()
            }),
            file: None,
            seen: false,
            mine: false,
            link: None,
        }
    }

    #[test]
    fn keeps_posts_seen_state_and_files_across_repeats() -> rusqlite::Result<()> {
        let mut store = StatusStore::in_memory()?;
        let now = 10 * DAY;
        let poster = ChatId::new("1@lid");
        store.apply(&[
            Change::Posted(Box::new(post("a", now - 10))),
            Change::Seen {
                poster: poster.clone(),
                id: "a".into(),
            },
            Change::Downloaded {
                poster: poster.clone(),
                id: "a".into(),
                file: PathBuf::from("/tmp/a.jpg"),
            },
            // Delivered again, as live and history both do.
            Change::Posted(Box::new(post("a", now - 10))),
        ])?;
        let kept = store.recent(now)?.0;
        assert_eq!(kept.len(), 1);
        assert!(kept[0].seen);
        assert_eq!(kept[0].file.as_deref(), Some(Path::new("/tmp/a.jpg")));
        assert_eq!(
            kept[0].media.as_ref().map(|m| m.media_key.clone()),
            Some(vec![1, 2])
        );
        Ok(())
    }

    #[test]
    fn a_post_seen_on_the_phone_before_it_arrives_here_arrives_seen() -> rusqlite::Result<()> {
        let mut store = StatusStore::in_memory()?;
        let now = 10 * DAY;
        store.apply(&[Change::SeenElsewhere {
            id: "a".into(),
            at: now,
        }])?;
        store.recent(now)?;
        store.apply(&[
            Change::Posted(Box::new(post("a", now - 10))),
            Change::Posted(Box::new(post("b", now - 5))),
        ])?;
        let seen: Vec<bool> = store.recent(now)?.0.into_iter().map(|p| p.seen).collect();
        assert_eq!(seen, [true, false]);
        Ok(())
    }

    #[test]
    fn a_history_that_says_a_kept_post_was_seen_marks_it() -> rusqlite::Result<()> {
        let mut store = StatusStore::in_memory()?;
        let now = 10 * DAY;
        let watched = Post {
            seen: true,
            ..post("a", now - 10)
        };
        store.apply(&[
            Change::Posted(Box::new(post("a", now - 10))),
            Change::Posted(Box::new(watched)),
        ])?;
        assert!(store.recent(now)?.0[0].seen);
        Ok(())
    }

    #[test]
    fn a_favourites_auto_save_is_chosen_per_contact() -> rusqlite::Result<()> {
        let mut store = StatusStore::in_memory()?;
        let ana = ChatId::new("1@s.whatsapp.net");
        let bob = ChatId::new("2@s.whatsapp.net");
        store.apply(&[
            Change::Favourite {
                chat: ana.clone(),
                on: true,
            },
            Change::Favourite {
                chat: bob.clone(),
                on: true,
            },
            Change::FavouriteAutoSave {
                chat: bob.clone(),
                on: false,
            },
        ])?;
        // A new favourite auto-saves until its own switch says not.
        assert_eq!(store.favourites()?, vec![(ana, true), (bob, false)]);
        Ok(())
    }

    #[test]
    fn forgets_what_is_older_than_a_day_or_deleted() -> rusqlite::Result<()> {
        let mut store = StatusStore::in_memory()?;
        let now = 10 * DAY;
        store.apply(&[
            Change::Posted(Box::new(post("old", now - DAY - 1))),
            Change::Posted(Box::new(post("gone", now - 5))),
            Change::Posted(Box::new(post("kept", now - 5))),
            Change::Removed {
                poster: ChatId::new("1@lid"),
                id: "gone".into(),
            },
            Change::Viewed(Viewer {
                id: "old".into(),
                viewer: ChatId::new("2@lid"),
                seen_at: now - DAY,
            }),
        ])?;
        let ids: Vec<String> = store.recent(now)?.0.into_iter().map(|p| p.id).collect();
        assert_eq!(ids, ["kept"]);
        assert_eq!(store.viewers()?, Vec::new());
        Ok(())
    }

    #[test]
    fn expiry_and_deletion_hand_back_files_saved_copies_stay() -> rusqlite::Result<()> {
        let mut store = StatusStore::in_memory()?;
        let now = 10 * DAY;
        let poster = ChatId::new("1@lid");
        store.apply(&[
            Change::Posted(Box::new(post("old", now - DAY - 1))),
            Change::Downloaded {
                poster: poster.clone(),
                id: "old".into(),
                file: PathBuf::from("/media/status/old.jpg"),
            },
            Change::Posted(Box::new(post("gone", now - 5))),
            Change::Downloaded {
                poster: poster.clone(),
                id: "gone".into(),
                file: PathBuf::from("/media/status/gone.jpg"),
            },
            // A kept copy of the expiring post, elsewhere.
            Change::Saved(Box::new(SavedStatus {
                poster: poster.clone(),
                id: "old".into(),
                sent_at: now - DAY - 1,
                kind: ContentKind::Photo,
                text: None,
                file: PathBuf::from("/downloads/Status/old.jpg"),
            })),
        ])?;
        let gone = store.apply(&[Change::Removed {
            poster: poster.clone(),
            id: "gone".into(),
        }])?;
        assert_eq!(gone, [PathBuf::from("/media/status/gone.jpg")]);
        let (posts, expired) = store.recent(now)?;
        assert!(posts.is_empty());
        assert_eq!(expired, [PathBuf::from("/media/status/old.jpg")]);
        // The kept copy is untouched by expiry.
        assert_eq!(store.saved()?.len(), 1);
        Ok(())
    }
}
