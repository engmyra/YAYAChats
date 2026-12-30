//! The channels on disk in `channels.db`: the ones followed and each one's
//! latest posts, so the Channels place opens at once and offline. Posts are
//! fetched again whenever a channel opens; the store keeps what was seen.

use std::path::Path;

use natizap_protocol::{
    Channel, ChannelAlbum, ChannelPost, ChatId, ContentKind, Forwarding, Media,
};
use rusqlite::{Connection, params};

/// Schema history: `MIGRATIONS[n]` upgrades a store from version `n` to
/// `n + 1`. Stores are migrated, never rebuilt.
const MIGRATIONS: &[&str] = &[
    "CREATE TABLE channels (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        description TEXT,
        followers INTEGER NOT NULL,
        verified INTEGER NOT NULL,
        invite TEXT,
        muted INTEGER NOT NULL
    );
    CREATE TABLE posts (
        channel TEXT NOT NULL,
        server_id INTEGER NOT NULL,
        sent_at INTEGER NOT NULL,
        kind TEXT,
        text TEXT,
        thumbnail BLOB,
        reactions TEXT NOT NULL,
        edited INTEGER NOT NULL,
        PRIMARY KEY (channel, server_id)
    );",
    // The whole attachment, not just its thumbnail, so a post kept
    // offline can still be downloaded when it is opened again.
    "ALTER TABLE posts ADD COLUMN media BLOB;",
    // The account's own reaction: WhatsApp sends only the totals, so
    // which one is ours is remembered here.
    "ALTER TABLE posts ADD COLUMN own_reaction TEXT;",
    // This channel's automatic-download rule: always, never, or NULL
    // to follow the account setting (off unless turned on).
    "ALTER TABLE channels ADD COLUMN auto_download TEXT;",
    // A zero kept before the count was really read meant unknown,
    // not no followers; -1 says unknown, so a zero read from
    // WhatsApp from now on is a real zero.
    "UPDATE channels SET followers = -1 WHERE followers = 0;",
    // Whether the post was forwarded into the channel, and how often:
    // 1 forwarded, 2 forwarded many times, NULL not forwarded.
    "ALTER TABLE posts ADD COLUMN forwarding INTEGER;",
    // The album a post belongs to (fix461): the parent post's
    // message id (its own, on the parent), this picture's place
    // in it, and how many pictures the parent expects. NULL
    // parent: not an album post.
    "ALTER TABLE posts ADD COLUMN album_parent TEXT;
     ALTER TABLE posts ADD COLUMN album_index INTEGER;
     ALTER TABLE posts ADD COLUMN album_expected INTEGER;",
    // Whether an album post is the parent itself (fix465):
    // pictures often carry no album index, so index alone
    // cannot tell parent from picture. NULL on rows kept
    // before this: expected set means parent, else picture.
    "ALTER TABLE posts ADD COLUMN album_is_parent INTEGER;",
];

/// How many posts of each channel are kept.
const KEPT_POSTS: i64 = 200;

/// A post as kept and shown: what it is, its words and its small picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Post {
    pub(crate) server_id: u64,
    pub(crate) sent_at: i64,
    /// What it carries besides text; `None` when taken back.
    pub(crate) kind: Option<ContentKind>,
    pub(crate) text: Option<String>,
    /// Its attachment, with the tiny preview inside it.
    pub(crate) media: Option<Media>,
    pub(crate) reactions: Vec<(String, u64)>,
    /// The reaction this account chose, remembered locally.
    pub(crate) own_reaction: Option<String>,
    pub(crate) edited: bool,
    /// Forwarded into the channel, and how often.
    pub(crate) forwarding: Option<Forwarding>,
    /// Its place in an album (fix461): the parent post itself
    /// (`index: None`, `expected` set) or one of its pictures.
    pub(crate) album: Option<ChannelAlbum>,
}

impl Post {
    pub(crate) fn of(post: ChannelPost) -> Self {
        let (kind, text, media, forwarding) = match post.content {
            Some(content) => (
                Some(content.kind),
                content.text,
                content.media,
                content.forwarding,
            ),
            None => (None, None, None, None),
        };
        Self {
            server_id: post.server_id,
            sent_at: post.sent_at,
            kind,
            text,
            media,
            reactions: post.reactions,
            own_reaction: None,
            edited: post.edited,
            forwarding,
            album: post.album,
        }
    }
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
        // Short lock wait: another copy holding the file must fail
        // fast into the in-memory fallback, never freeze startup
        // for SQLite's default wait.
        connection.busy_timeout(std::time::Duration::from_millis(500))?;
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

    /// Makes `channels` the ones followed, forgetting the posts of
    /// those no longer among them. A channel kept keeps its local
    /// automatic-download rule.
    pub(crate) fn follow(&mut self, channels: &[Channel]) -> rusqlite::Result<()> {
        let tx = self.connection.transaction()?;
        {
            let mut insert = tx.prepare_cached(
                "INSERT INTO channels
                    (id, name, description, followers, verified, invite, muted)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(id) DO UPDATE SET
                    name = excluded.name, description = excluded.description,
                    followers = CASE WHEN excluded.followers >= 0
                        THEN excluded.followers ELSE channels.followers END,
                    verified = excluded.verified,
                    invite = excluded.invite, muted = excluded.muted",
            )?;
            for channel in channels {
                insert.execute(params![
                    channel.id.as_str(),
                    channel.name,
                    channel.description,
                    // -1: WhatsApp did not say. The update above
                    // keeps a count already known over this -1, so
                    // one failed read does not blank the line.
                    channel
                        .followers
                        .map_or(-1, |count| i64::try_from(count).unwrap_or(i64::MAX)),
                    channel.verified,
                    channel.invite,
                    channel.muted,
                ])?;
            }
        }
        let ids: Vec<&str> = channels.iter().map(|channel| channel.id.as_str()).collect();
        if ids.is_empty() {
            tx.execute("DELETE FROM channels", [])?;
        } else {
            let marks = vec!["?"; ids.len()].join(",");
            tx.execute(
                &format!("DELETE FROM channels WHERE id NOT IN ({marks})"),
                rusqlite::params_from_iter(&ids),
            )?;
        }
        tx.execute(
            "DELETE FROM posts WHERE channel NOT IN (SELECT id FROM channels)",
            [],
        )?;
        tx.commit()
    }

    /// Keeps `channel`'s follower count, read on its own after
    /// the list landed; the rest of its row is untouched.
    pub(crate) fn set_followers(&mut self, channel: &ChatId, count: u64) -> rusqlite::Result<()> {
        self.connection.execute(
            "UPDATE channels SET followers = ?2 WHERE id = ?1",
            params![channel.as_str(), i64::try_from(count).unwrap_or(i64::MAX)],
        )?;
        Ok(())
    }

    /// Each channel's automatic-download rule, where one was set.
    pub(crate) fn auto_rules(&self) -> rusqlite::Result<Vec<(ChatId, String)>> {
        self.connection
            .prepare(
                "SELECT id, auto_download FROM channels
                 WHERE auto_download IS NOT NULL",
            )?
            .query_map([], |row| {
                Ok((
                    ChatId::new(&row.get::<_, String>("id")?),
                    row.get::<_, String>("auto_download")?,
                ))
            })?
            .collect()
    }

    /// Sets `channel`'s automatic-download rule, or clears it to
    /// follow the account setting.
    pub(crate) fn set_auto_rule(
        &mut self,
        channel: &ChatId,
        rule: Option<&str>,
    ) -> rusqlite::Result<()> {
        self.connection.execute(
            "UPDATE channels SET auto_download = ?2 WHERE id = ?1",
            params![channel.as_str(), rule],
        )?;
        Ok(())
    }

    /// The channels followed, by name.
    pub(crate) fn channels(&self) -> rusqlite::Result<Vec<Channel>> {
        self.connection
            .prepare("SELECT * FROM channels ORDER BY name COLLATE NOCASE")?
            .query_map([], |row| {
                Ok(Channel {
                    id: ChatId::new(&row.get::<_, String>("id")?),
                    name: row.get("name")?,
                    description: row.get("description")?,
                    // -1 is unknown; any other value, zero
                    // included, is the count WhatsApp sent.
                    followers: u64::try_from(row.get::<_, i64>("followers")?).ok(),
                    verified: row.get("verified")?,
                    invite: row.get("invite")?,
                    muted: row.get("muted")?,
                })
            })?
            .collect()
    }

    /// When each channel last posted, from the posts kept: the
    /// list's order (fix462), so it opens arranged as it was left
    /// even before WhatsApp answers. A channel with nothing kept
    /// is absent, not zero.
    pub(crate) fn last_posts(&self) -> rusqlite::Result<Vec<(ChatId, i64)>> {
        self.connection
            .prepare(
                "SELECT channel, MAX(sent_at) FROM posts
                 GROUP BY channel",
            )?
            .query_map([], |row| {
                Ok((
                    ChatId::new(&row.get::<_, String>(0)?),
                    row.get::<_, i64>(1)?,
                ))
            })?
            .collect()
    }

    /// Keeps `posts` of `channel`, the newer word replacing what was kept,
    /// and only its latest posts.
    pub(crate) fn keep(&mut self, channel: &ChatId, posts: &[Post]) -> rusqlite::Result<()> {
        let tx = self.connection.transaction()?;
        {
            let mut insert = tx.prepare_cached(
                "INSERT INTO posts
                    (channel, server_id, sent_at, kind, text, thumbnail,
                     reactions, edited, media, forwarding,
                     album_parent, album_index, album_expected, album_is_parent)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10,
                         ?11, ?12, ?13, ?14)
                 ON CONFLICT(channel, server_id) DO UPDATE SET
                    sent_at = excluded.sent_at, kind = excluded.kind,
                    text = excluded.text, thumbnail = excluded.thumbnail,
                    reactions = excluded.reactions, edited = excluded.edited,
                    media = excluded.media, forwarding = excluded.forwarding,
                    album_parent = excluded.album_parent,
                    album_index = excluded.album_index,
                    album_expected = excluded.album_expected,
                    album_is_parent = excluded.album_is_parent",
            )?;
            for post in posts {
                insert.execute(params![
                    channel.as_str(),
                    i64::try_from(post.server_id).unwrap_or(i64::MAX),
                    post.sent_at,
                    post.kind.map(ContentKind::label),
                    post.text,
                    post.media
                        .as_ref()
                        .and_then(|media| media.thumbnail.clone()),
                    reactions(&post.reactions),
                    post.edited,
                    post.media.as_ref().map(encode_media),
                    post.forwarding.map(|forwarding| match forwarding {
                        Forwarding::Once => 1,
                        Forwarding::Often => 2,
                    }),
                    post.album.as_ref().map(|album| album.parent.clone()),
                    post.album.as_ref().and_then(|album| album.index),
                    post.album.as_ref().and_then(|album| album.expected),
                    post.album.as_ref().map(|album| album.parent_post),
                ])?;
            }
        }
        tx.execute(
            "DELETE FROM posts WHERE channel = ?1 AND server_id NOT IN
                (SELECT server_id FROM posts WHERE channel = ?1
                    ORDER BY server_id DESC LIMIT ?2)",
            params![channel.as_str(), KEPT_POSTS],
        )?;
        tx.commit()
    }

    /// Remembers the account's reaction to a post, or that it took
    /// it back.
    pub(crate) fn set_own_reaction(
        &mut self,
        channel: &ChatId,
        server_id: u64,
        emoji: Option<&str>,
    ) -> rusqlite::Result<()> {
        self.connection.execute(
            "UPDATE posts SET own_reaction = ?3
             WHERE channel = ?1 AND server_id = ?2",
            params![
                channel.as_str(),
                i64::try_from(server_id).unwrap_or(i64::MAX),
                emoji,
            ],
        )?;
        Ok(())
    }

    /// `channel`'s posts kept, newest first.
    pub(crate) fn posts(&self, channel: &ChatId) -> rusqlite::Result<Vec<Post>> {
        self.connection
            .prepare("SELECT * FROM posts WHERE channel = ?1 ORDER BY server_id DESC")?
            .query_map(params![channel.as_str()], |row| {
                Ok(Post {
                    server_id: u64::try_from(row.get::<_, i64>("server_id")?).unwrap_or(0),
                    sent_at: row.get("sent_at")?,
                    kind: row
                        .get::<_, Option<String>>("kind")?
                        .and_then(|label| ContentKind::from_label(&label)),
                    text: row.get("text")?,
                    media: row
                        .get::<_, Option<Vec<u8>>>("media")?
                        .and_then(|bytes| decode_media(&bytes))
                        .or_else(|| {
                            // Kept before the attachment itself was: the
                            // preview alone still shows.
                            row.get::<_, Option<Vec<u8>>>("thumbnail")
                                .ok()
                                .flatten()
                                .map(|thumbnail| Media {
                                    thumbnail: Some(thumbnail),
                                    ..Media::default()
                                })
                        }),
                    reactions: parse_reactions(&row.get::<_, String>("reactions")?),
                    own_reaction: row.get("own_reaction")?,
                    edited: row.get("edited")?,
                    forwarding: row
                        .get::<_, Option<i64>>("forwarding")?
                        .and_then(|forwarding| match forwarding {
                            1 => Some(Forwarding::Once),
                            2 => Some(Forwarding::Often),
                            _ => None,
                        }),
                    album: row.get::<_, Option<String>>("album_parent")?.map(|parent| {
                        let expected = row
                            .get::<_, Option<i64>>("album_expected")
                            .ok()
                            .flatten()
                            .and_then(|count| u32::try_from(count).ok());
                        ChannelAlbum {
                            parent,
                            index: row.get("album_index").ok().flatten(),
                            // Rows kept before fix465 have no
                            // flag: a parent is the one expecting
                            // pictures; the rest are pictures,
                            // index or none.
                            parent_post: row
                                .get::<_, Option<bool>>("album_is_parent")
                                .ok()
                                .flatten()
                                .unwrap_or(expected.is_some()),
                            expected,
                        }
                    }),
                })
            })?
            .collect()
    }
}

/// An attachment as kept: length-prefixed fields, in a fixed order.
/// Only this crate reads it back, so the shape can stay this plain;
/// a field added later goes at the end and old rows read it as absent.
fn encode_media(media: &Media) -> Vec<u8> {
    fn put(bytes: &mut Vec<u8>, field: &[u8]) {
        bytes.extend_from_slice(&u32::try_from(field.len()).unwrap_or(u32::MAX).to_le_bytes());
        bytes.extend_from_slice(field);
    }
    fn text(bytes: &mut Vec<u8>, field: Option<&str>) {
        put(bytes, field.unwrap_or_default().as_bytes());
    }
    fn number(bytes: &mut Vec<u8>, field: Option<u64>) {
        put(
            bytes,
            &field.map_or_else(Vec::new, |n| n.to_le_bytes().to_vec()),
        );
    }
    let mut bytes = Vec::new();
    text(&mut bytes, media.mime.as_deref());
    text(&mut bytes, media.file_name.as_deref());
    number(&mut bytes, media.size);
    number(&mut bytes, media.width.map(u64::from));
    number(&mut bytes, media.height.map(u64::from));
    number(&mut bytes, media.seconds.map(u64::from));
    put(&mut bytes, media.thumbnail.as_deref().unwrap_or_default());
    number(&mut bytes, media.pages.map(u64::from));
    put(&mut bytes, &[u8::from(media.gif), u8::from(media.round)]);
    text(&mut bytes, Some(&media.direct_path));
    put(&mut bytes, &media.media_key);
    put(&mut bytes, &media.file_sha256);
    put(&mut bytes, &media.file_enc_sha256);
    bytes
}

fn decode_media(bytes: &[u8]) -> Option<Media> {
    fn take<'a>(bytes: &mut &'a [u8]) -> Option<&'a [u8]> {
        let (len, rest) = bytes.split_at_checked(4)?;
        let len = usize::try_from(u32::from_le_bytes(len.try_into().ok()?)).ok()?;
        let (field, rest) = rest.split_at_checked(len)?;
        *bytes = rest;
        Some(field)
    }
    fn text(bytes: &mut &[u8]) -> Option<Option<String>> {
        let field = take(bytes)?;
        Some((!field.is_empty()).then(|| String::from_utf8_lossy(field).into_owned()))
    }
    fn number(bytes: &mut &[u8]) -> Option<Option<u64>> {
        let field = take(bytes)?;
        Some(field.try_into().ok().map(u64::from_le_bytes))
    }
    fn small(bytes: &mut &[u8]) -> Option<Option<u32>> {
        Some(number(bytes)?.and_then(|n| u32::try_from(n).ok()))
    }
    let bytes = &mut &bytes[..];
    let mime = text(bytes)?;
    let file_name = text(bytes)?;
    let size = number(bytes)?;
    let width = small(bytes)?;
    let height = small(bytes)?;
    let seconds = small(bytes)?;
    let thumbnail = take(bytes)?.to_vec();
    let pages = small(bytes)?;
    let flags = take(bytes)?;
    Some(Media {
        mime,
        file_name,
        size,
        width,
        height,
        seconds,
        thumbnail: (!thumbnail.is_empty()).then_some(thumbnail),
        pages,
        gif: flags.first().is_some_and(|flag| *flag != 0),
        round: flags.get(1).is_some_and(|flag| *flag != 0),
        direct_path: text(bytes)?.unwrap_or_default(),
        media_key: take(bytes)?.to_vec(),
        file_sha256: take(bytes)?.to_vec(),
        file_enc_sha256: take(bytes)?.to_vec(),
        ..Media::default()
    })
}

/// Reactions as kept: one `emoji<TAB>count` line each.
fn reactions(reactions: &[(String, u64)]) -> String {
    reactions
        .iter()
        .map(|(emoji, count)| format!("{emoji}\t{count}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn parse_reactions(text: &str) -> Vec<(String, u64)> {
    text.lines()
        .filter_map(|line| {
            let (emoji, count) = line.split_once('\t')?;
            Some((emoji.to_owned(), count.parse().ok()?))
        })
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

    fn channel(id: &str, name: &str) -> Channel {
        Channel {
            id: ChatId::new(id),
            name: name.into(),
            description: None,
            followers: Some(1200),
            verified: true,
            invite: Some("0029Va".into()),
            muted: false,
        }
    }

    fn post(server_id: u64) -> Post {
        Post {
            server_id,
            sent_at: 1_700_000_000 + i64::try_from(server_id).unwrap_or(0),
            kind: Some(ContentKind::Photo),
            text: Some(format!("post {server_id}")),
            media: Some(Media {
                mime: Some("image/jpeg".into()),
                size: Some(1234),
                width: Some(800),
                height: Some(600),
                thumbnail: Some(vec![1, 2, 3]),
                direct_path: "/v/channel.jpg".into(),
                file_sha256: vec![7; 32],
                ..Media::default()
            }),
            reactions: vec![("❤️".into(), 40), ("👍".into(), 7)],
            own_reaction: None,
            edited: server_id == 2,
            forwarding: (server_id == 2).then_some(Forwarding::Once),
            album: (server_id == 2).then(|| ChannelAlbum {
                parent: "PARENT".into(),
                index: Some(1),
                parent_post: false,
                expected: None,
            }),
        }
    }

    #[test]
    fn keeps_channels_and_their_latest_posts() -> rusqlite::Result<()> {
        let mut store = Store::in_memory()?;
        let (news, art) = (
            channel("1@newsletter", "news"),
            channel("2@newsletter", "Art"),
        );
        store.follow(&[news.clone(), art.clone()])?;
        assert_eq!(
            store.channels()?,
            [art.clone(), news.clone()],
            "by name, any case"
        );

        store.keep(&news.id, &[post(1), post(2)])?;
        assert_eq!(
            store.last_posts()?,
            [(news.id.clone(), 1_700_000_002)],
            "the newest kept post's time, per channel"
        );
        store.keep(&news.id, &[post(3)])?;
        let posts = store.posts(&news.id)?;
        assert_eq!(posts, [post(3), post(2), post(1)]);

        store.follow(std::slice::from_ref(&art))?;
        assert_eq!(
            store.posts(&news.id)?.len(),
            0,
            "an unfollowed channel's posts go"
        );
        Ok(())
    }
    #[test]
    fn a_locked_store_fails_fast_instead_of_freezing_startup() {
        // Another copy holding the file: opening must give up in
        // well under SQLite's default wait, so the caller falls
        // back to memory instead of freezing.
        let path = std::env::temp_dir().join(format!(
            "yayachats-locked-{}-{}.db",
            std::process::id(),
            "channels"
        ));
        let _ = std::fs::remove_file(&path);
        let holder = Connection::open(&path).expect("holder opens");
        holder
            .execute_batch("BEGIN EXCLUSIVE; CREATE TABLE held (x);")
            .expect("holder locks");
        let started = std::time::Instant::now();
        let opened = Store::open(&path);
        assert!(opened.is_err(), "a locked store must not open");
        assert!(
            started.elapsed() < std::time::Duration::from_secs(3),
            "opening a locked store took {:?}",
            started.elapsed()
        );
        drop(holder);
        let _ = std::fs::remove_file(&path);
    }
}
