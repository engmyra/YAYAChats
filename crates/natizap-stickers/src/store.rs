//! The favorite stickers, kept on disk so they show before the connection
//! is up, and offline.

use std::path::Path;

use natizap_protocol::{Media, Sticker};
use rusqlite::{Connection, Row, params};

/// Schema history: `MIGRATIONS[n]` upgrades the store from version `n` to
/// `n + 1`; stores are migrated, never rebuilt.
const MIGRATIONS: &[&str] = &[
    "CREATE TABLE favorites (
        hash TEXT PRIMARY KEY,
        position INTEGER NOT NULL,
        mime TEXT,
        width INTEGER,
        height INTEGER,
        size INTEGER,
        direct_path TEXT NOT NULL,
        media_key BLOB NOT NULL,
        file_sha256 BLOB NOT NULL,
        file_enc_sha256 BLOB NOT NULL,
        lottie INTEGER NOT NULL
    );",
    // A sticker's sound: WhatsApp's favorite-sticker app state has no
    // room for it, so the sound a message brought is kept here alone,
    // or sending the favorite again would send it silent.
    "ALTER TABLE favorites ADD COLUMN sound_mime TEXT;
     ALTER TABLE favorites ADD COLUMN sound_size INTEGER;
     ALTER TABLE favorites ADD COLUMN sound_seconds INTEGER;
     ALTER TABLE favorites ADD COLUMN sound_direct_path TEXT;
     ALTER TABLE favorites ADD COLUMN sound_key BLOB;
     ALTER TABLE favorites ADD COLUMN sound_sha256 BLOB;
     ALTER TABLE favorites ADD COLUMN sound_enc_sha256 BLOB;",
];

/// The favorites on disk.
#[derive(Debug)]
pub(crate) struct StickerStore {
    connection: Connection,
}

impl StickerStore {
    /// Opens the store at `path`, creating it if needed.
    pub(crate) fn open(path: &Path) -> rusqlite::Result<Self> {
        Self::init(Connection::open(path)?)
    }

    #[cfg(test)]
    fn in_memory() -> rusqlite::Result<Self> {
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
        Ok(Self { connection })
    }

    /// The favorites, in order.
    pub(crate) fn load(&self) -> rusqlite::Result<Vec<Sticker>> {
        self.connection
            .prepare("SELECT * FROM favorites ORDER BY position")?
            .query_map([], sticker_from_row)?
            .collect()
    }

    /// Replaces the favorites with `stickers`, in their order.
    pub(crate) fn save(&mut self, stickers: &[Sticker]) -> rusqlite::Result<()> {
        let tx = self.connection.transaction()?;
        tx.execute("DELETE FROM favorites", [])?;
        for (position, sticker) in stickers.iter().enumerate() {
            let media = &sticker.media;
            let sound = media.sound.as_deref();
            tx.execute(
                "INSERT OR REPLACE INTO favorites (hash, position, mime, width, height, size,
                     direct_path, media_key, file_sha256, file_enc_sha256, lottie,
                     sound_mime, sound_size, sound_seconds, sound_direct_path,
                     sound_key, sound_sha256, sound_enc_sha256)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11,
                         ?12, ?13, ?14, ?15, ?16, ?17, ?18)",
                params![
                    sticker.hash,
                    i64::try_from(position).unwrap_or(i64::MAX),
                    media.mime,
                    media.width,
                    media.height,
                    media.size.and_then(|size| i64::try_from(size).ok()),
                    media.direct_path,
                    media.media_key,
                    media.file_sha256,
                    media.file_enc_sha256,
                    sticker.lottie,
                    sound.and_then(|sound| sound.mime.clone()),
                    sound
                        .and_then(|sound| sound.size)
                        .and_then(|size| i64::try_from(size).ok()),
                    sound.and_then(|sound| sound.seconds),
                    sound.map(|sound| sound.direct_path.clone()),
                    sound.map(|sound| sound.media_key.clone()),
                    sound.map(|sound| sound.file_sha256.clone()),
                    sound.map(|sound| sound.file_enc_sha256.clone()),
                ],
            )?;
        }
        tx.commit()
    }
}

fn sticker_from_row(row: &Row<'_>) -> rusqlite::Result<Sticker> {
    Ok(Sticker {
        hash: row.get("hash")?,
        lottie: row.get("lottie")?,
        media: Media {
            mime: row.get("mime")?,
            width: row.get("width")?,
            height: row.get("height")?,
            size: row
                .get::<_, Option<i64>>("size")?
                .and_then(|size| u64::try_from(size).ok()),
            direct_path: row.get("direct_path")?,
            media_key: row.get("media_key")?,
            file_sha256: row.get("file_sha256")?,
            file_enc_sha256: row.get("file_enc_sha256")?,
            sound: sound_from_row(row)?,
            ..Media::default()
        },
    })
}

/// A favorite's sound as the row keeps it, when a message brought one.
fn sound_from_row(row: &Row<'_>) -> rusqlite::Result<Option<Box<Media>>> {
    let Some(direct_path) = row.get::<_, Option<String>>("sound_direct_path")? else {
        return Ok(None);
    };
    Ok(Some(Box::new(Media {
        mime: row.get("sound_mime")?,
        size: row
            .get::<_, Option<i64>>("sound_size")?
            .and_then(|size| u64::try_from(size).ok()),
        seconds: row.get("sound_seconds")?,
        direct_path,
        media_key: row
            .get::<_, Option<Vec<u8>>>("sound_key")?
            .unwrap_or_default(),
        file_sha256: row
            .get::<_, Option<Vec<u8>>>("sound_sha256")?
            .unwrap_or_default(),
        file_enc_sha256: row
            .get::<_, Option<Vec<u8>>>("sound_enc_sha256")?
            .unwrap_or_default(),
        ..Media::default()
    })))
}

#[cfg(test)]
mod tests {
    use natizap_protocol::{Media, Sticker};

    use super::{MIGRATIONS, StickerStore};

    #[test]
    fn every_migration_runs() -> rusqlite::Result<()> {
        // A fresh store applies every migration: a broken one fails
        // here instead of silently dropping the feature to memory.
        let store = StickerStore::in_memory()?;
        let version: i64 = store
            .connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))?;
        assert_eq!(version, MIGRATIONS.len() as i64);
        Ok(())
    }

    fn sticker(byte: u8) -> Sticker {
        Sticker::of(Media {
            mime: Some("image/webp".into()),
            direct_path: format!("/v/{byte}"),
            media_key: vec![byte; 32],
            file_sha256: vec![byte; 32],
            file_enc_sha256: vec![byte; 32],
            ..Media::default()
        })
    }

    #[test]
    fn keeps_the_favorites_in_their_order() -> rusqlite::Result<()> {
        let mut store = StickerStore::in_memory()?;
        store.save(&[sticker(2), sticker(1)])?;
        assert_eq!(store.load()?, [sticker(2), sticker(1)]);
        Ok(())
    }

    #[test]
    fn keeps_a_stickers_sound() -> rusqlite::Result<()> {
        let mut with_sound = sticker(4);
        with_sound.media.sound = Some(Box::new(Media {
            mime: Some("audio/mp4".into()),
            size: Some(1234),
            seconds: Some(3),
            direct_path: "/v/sound".into(),
            media_key: vec![5; 32],
            file_sha256: vec![6; 32],
            file_enc_sha256: vec![7; 32],
            ..Media::default()
        }));
        let mut store = StickerStore::in_memory()?;
        store.save(&[with_sound.clone()])?;
        assert_eq!(store.load()?, [with_sound]);
        Ok(())
    }

    #[test]
    fn replaces_what_it_kept() -> rusqlite::Result<()> {
        let mut store = StickerStore::in_memory()?;
        store.save(&[sticker(1), sticker(2)])?;
        store.save(&[sticker(3)])?;
        assert_eq!(store.load()?, [sticker(3)]);
        Ok(())
    }
}
