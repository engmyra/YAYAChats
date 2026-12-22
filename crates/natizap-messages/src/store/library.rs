//! Reading everything a chat shared, for its media, docs and links, and
//! how far back to show a chat to reach one of them. The all-chats
//! browser reads one page at a time from here: it never holds every
//! chat's media at once, however long the history is.

use std::collections::HashMap;
use std::path::Path;

use natizap_protocol::{ChatId, ContentKind};
use rusqlite::params_from_iter;
use rusqlite::types::Value;

use super::{MessageStore, message_from_row};
use crate::library::{is_downloaded, web_links};
use crate::message::Message;

/// One shelf of the all-chats browser, as the store pages it.
/// Recordings are files in a folder, not messages, so they have
/// no shelf here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shelf {
    Media,
    Docs,
    Links,
    Starred,
    Status,
}

/// One page of the all-chats browser, and the filters it is read
/// under. Search, contacts, kind and dates are all applied here,
/// in the store, so the window only ever holds the page it shows.
#[derive(Debug, Clone)]
pub(crate) struct LibraryQuery {
    pub(crate) shelf: Shelf,
    /// Photos only or videos only, on the Media and Status
    /// shelves; `None` keeps both.
    pub(crate) kind: Option<ContentKind>,
    /// Words to find in a caption, a file name, a link or the
    /// chat's title, lower case; empty keeps everything.
    pub(crate) search: String,
    /// The contacts ticked in the browser (the sender, on the
    /// Status shelf); empty keeps every chat.
    pub(crate) chats: Vec<ChatId>,
    /// Sent at or after this Unix second, when set.
    pub(crate) from: Option<i64>,
    /// Sent before this Unix second, when set.
    pub(crate) until: Option<i64>,
    /// Which page, from 0, newest first.
    pub(crate) page: usize,
    pub(crate) page_size: usize,
    /// Also count every shelf's total and the shelf's contacts
    /// over the whole date range: needed when the tab, kind or
    /// dates change, not when only the page, search or ticked
    /// contacts do, so those reads stay narrow.
    pub(crate) index: bool,
}

/// How much each shelf holds in a date range, downloaded media
/// and docs only, as the tabs name them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ShelfTotals {
    pub(crate) media: usize,
    pub(crate) docs: usize,
    pub(crate) links: usize,
    pub(crate) starred: usize,
    pub(crate) status: usize,
}

/// One contact who has something on a shelf, and how much: every
/// such contact in the date range, not only those on the page
/// that happens to show, so an older contact is always in the
/// list to tick. On the Status shelf the contact is the sender,
/// with the name they posted under, for naming them.
#[derive(Debug, Clone)]
pub(crate) struct ContactCount {
    pub(crate) chat: ChatId,
    pub(crate) count: usize,
    pub(crate) author: Option<String>,
    pub(crate) from_me: bool,
}

/// One page read from the store: the page's messages, newest
/// first, how much the filters hold in all, and, when the query
/// asked for the index, the shelf's contacts and every shelf's
/// total in the date range.
#[derive(Debug, Default)]
pub(crate) struct LibraryPage {
    pub(crate) messages: Vec<Message>,
    pub(crate) total: usize,
    /// Links of the first message that belong to the page
    /// before: a message can hold several links, and a page can
    /// start among them.
    pub(crate) skip_first: usize,
    pub(crate) contacts: Option<Vec<ContactCount>>,
    pub(crate) totals: Option<ShelfTotals>,
}

impl MessageStore {
    /// Every photo, video, document and audio file in `chats`, and every
    /// message whose text may hold a link, newest first.
    pub(crate) fn library(&self, chats: &[ChatId]) -> rusqlite::Result<Vec<Message>> {
        let placeholders = vec!["?"; chats.len()].join(", ");
        self.connection
            .prepare(&format!(
                "SELECT * FROM messages WHERE chat IN ({placeholders}) AND deleted = 0
                 AND view_once IS NULL
                 AND (kind IN ('Photo', 'Video', 'Document', 'Audio') OR text LIKE '%.%'
                      OR starred = 1)
                 ORDER BY sent_at DESC"
            ))?
            .query_map(
                params_from_iter(chats.iter().map(ChatId::as_str)),
                message_from_row,
            )?
            .collect()
    }

    /// One page of every chat's shelf, newest first, under
    /// `query`'s filters, leaving out the chats filed under
    /// `excluded` (the locked ones, and their status updates)
    /// and channels (`…@newsletter`, which have their own screen
    /// and are not chats). Only downloaded media and docs count
    /// or show — a file recorded but no longer on this computer
    /// is not downloaded — while status photos and videos show
    /// downloaded or not, as their tab badges which, and links
    /// and starred messages need no download.
    ///
    /// The scan reads light rows one at a time and keeps only
    /// the page's message keys, the contacts and the counters,
    /// so memory stays bounded by the page and the number of
    /// chats, never by the whole history; the page's full
    /// messages are read back by key at the end. `title_of`
    /// names a chat for the search.
    pub(crate) fn library_page(
        &self,
        excluded: &[ChatId],
        query: &LibraryQuery,
        title_of: &dyn Fn(&ChatId) -> Option<String>,
    ) -> rusqlite::Result<LibraryPage> {
        let mut conditions = vec![
            "deleted = 0".to_owned(),
            "view_once IS NULL".to_owned(),
            "chat NOT LIKE '%@newsletter'".to_owned(),
            "(kind IN ('Photo', 'Video', 'Document', 'Audio') OR text LIKE '%.%' \
             OR starred = 1)"
                .to_owned(),
        ];
        let mut params: Vec<Value> = Vec::new();
        if !excluded.is_empty() {
            let marks = vec!["?"; excluded.len()].join(", ");
            conditions.push(format!("chat NOT IN ({marks})"));
            conditions.push(format!(
                "NOT (chat = 'status@broadcast' AND sender IN ({marks}))"
            ));
            for _ in 0..2 {
                params.extend(
                    excluded
                        .iter()
                        .map(|chat| Value::from(chat.as_str().to_owned())),
                );
            }
        }
        if let Some(from) = query.from {
            conditions.push("sent_at >= ?".to_owned());
            params.push(Value::from(from));
        }
        if let Some(until) = query.until {
            conditions.push("sent_at < ?".to_owned());
            params.push(Value::from(until));
        }
        if !query.index {
            // A page-only read narrows in SQL to the shelf and
            // the ticked contacts; an index read must see every
            // shelf for the totals and every contact for the
            // list, so it narrows only by date, above.
            conditions.push(
                match (query.shelf, query.kind) {
                    (Shelf::Media, Some(ContentKind::Photo)) => {
                        "chat <> 'status@broadcast' AND kind = 'Photo' \
                         AND media_file IS NOT NULL AND media_direct_path IS NOT NULL"
                    }
                    (Shelf::Media, Some(ContentKind::Video)) => {
                        "chat <> 'status@broadcast' AND kind = 'Video' \
                         AND media_file IS NOT NULL AND media_direct_path IS NOT NULL"
                    }
                    (Shelf::Media, _) => {
                        "chat <> 'status@broadcast' AND kind IN ('Photo', 'Video') \
                         AND media_file IS NOT NULL AND media_direct_path IS NOT NULL"
                    }
                    (Shelf::Docs, _) => {
                        "chat <> 'status@broadcast' \
                         AND kind IN ('Document', 'Audio') \
                         AND media_file IS NOT NULL AND media_direct_path IS NOT NULL"
                    }
                    (Shelf::Links, _) => "chat <> 'status@broadcast' AND text LIKE '%.%'",
                    (Shelf::Starred, _) => "chat <> 'status@broadcast' AND starred = 1",
                    (Shelf::Status, Some(ContentKind::Photo)) => {
                        "chat = 'status@broadcast' AND kind = 'Photo' \
                         AND media_direct_path IS NOT NULL"
                    }
                    (Shelf::Status, Some(ContentKind::Video)) => {
                        "chat = 'status@broadcast' AND kind = 'Video' \
                         AND media_direct_path IS NOT NULL"
                    }
                    (Shelf::Status, _) => {
                        "chat = 'status@broadcast' AND kind IN ('Photo', 'Video') \
                         AND media_direct_path IS NOT NULL"
                    }
                }
                .to_owned(),
            );
            if !query.chats.is_empty() {
                let marks = vec!["?"; query.chats.len()].join(", ");
                conditions.push(match query.shelf {
                    Shelf::Status => format!("sender IN ({marks})"),
                    _ => format!("chat IN ({marks})"),
                });
                params.extend(
                    query
                        .chats
                        .iter()
                        .map(|chat| Value::from(chat.as_str().to_owned())),
                );
            }
        }
        let page_size = query.page_size.max(1);
        let start = query.page.saturating_mul(page_size);
        let end = start.saturating_add(page_size);
        let mut page = LibraryPage {
            contacts: query.index.then(Vec::new),
            totals: query.index.then(ShelfTotals::default),
            ..LibraryPage::default()
        };
        let mut contacts: HashMap<ChatId, ContactCount> = HashMap::new();
        let mut title_matches: HashMap<ChatId, bool> = HashMap::new();
        let mut keys: Vec<(String, String)> = Vec::new();
        let mut statement = self.connection.prepare(&format!(
            "SELECT chat, id, sender, author, from_me, kind, text, media_name, \
             media_file, media_direct_path IS NOT NULL AS has_media, starred, link_url \
             FROM messages WHERE {} ORDER BY sent_at DESC, rowid DESC",
            conditions.join(" AND ")
        ))?;
        let mut rows = statement.query(params_from_iter(params))?;
        while let Some(row) = rows.next()? {
            let chat = ChatId::new(&row.get::<_, String>("chat")?);
            let status = chat.as_str() == "status@broadcast";
            let kind = match row.get::<_, String>("kind")?.as_str() {
                "Photo" => ContentKind::Photo,
                "Video" => ContentKind::Video,
                "Document" => ContentKind::Document,
                "Audio" => ContentKind::Audio,
                _ => ContentKind::Text,
            };
            let has_media: bool = row.get("has_media")?;
            // A media row with no attachment behind it cannot be
            // shelved, and one whose file is gone is not
            // downloaded: neither counts nor shows, so newer
            // missing files never crowd older downloaded ones
            // out of a page, a total or the contacts list.
            let shelf = if !has_media {
                None
            } else if status {
                matches!(kind, ContentKind::Photo | ContentKind::Video).then_some(Shelf::Status)
            } else if matches!(
                kind,
                ContentKind::Photo
                    | ContentKind::Video
                    | ContentKind::Document
                    | ContentKind::Audio
            ) && is_downloaded(
                row.get::<_, Option<String>>("media_file")?
                    .as_deref()
                    .map(Path::new),
            ) {
                Some(match kind {
                    ContentKind::Photo | ContentKind::Video => Shelf::Media,
                    _ => Shelf::Docs,
                })
            } else {
                None
            };
            let text: Option<String> = row.get("text")?;
            let links = if status || (!query.index && query.shelf != Shelf::Links) {
                0
            } else {
                text.as_deref().map_or(0, |text| web_links(text).len())
            };
            let starred: bool = row.get("starred")? && !status;
            if let Some(totals) = &mut page.totals {
                match shelf {
                    Some(Shelf::Media) => totals.media += 1,
                    Some(Shelf::Docs) => totals.docs += 1,
                    Some(Shelf::Status) => totals.status += 1,
                    _ => {}
                }
                totals.links += links;
                totals.starred += usize::from(starred);
            }
            let sender: Option<ChatId> = row
                .get::<_, Option<String>>("sender")?
                .map(|sender| ChatId::new(&sender));
            let contact = if status {
                sender.clone().unwrap_or_else(|| chat.clone())
            } else {
                chat.clone()
            };
            let kind_kept = query.kind.is_none_or(|kept| kept == kind);
            if query.index {
                let count = match query.shelf {
                    Shelf::Media | Shelf::Docs | Shelf::Status => {
                        usize::from(shelf == Some(query.shelf) && kind_kept)
                    }
                    Shelf::Links => links,
                    Shelf::Starred => usize::from(starred),
                };
                if count > 0 {
                    let entry = contacts
                        .entry(contact.clone())
                        .or_insert_with(|| ContactCount {
                            chat: contact.clone(),
                            count: 0,
                            author: row.get::<_, Option<String>>("author").ok().flatten(),
                            from_me: row.get::<_, bool>("from_me").unwrap_or_default(),
                        });
                    entry.count += count;
                }
            }
            let units = match query.shelf {
                Shelf::Media | Shelf::Docs | Shelf::Status => {
                    usize::from(shelf == Some(query.shelf) && kind_kept)
                }
                Shelf::Links => links,
                Shelf::Starred => usize::from(starred),
            };
            let media_name: Option<String> = row.get("media_name")?;
            let link_url: Option<String> = row.get("link_url")?;
            let author: Option<String> = row.get("author")?;
            if units == 0
                || !(query.chats.is_empty() || query.chats.contains(&contact))
                || !search_kept(
                    query,
                    &contact,
                    title_of,
                    &mut title_matches,
                    [
                        text.as_deref(),
                        media_name.as_deref(),
                        link_url.as_deref(),
                        author.as_deref(),
                    ],
                )
            {
                continue;
            }
            let before = page.total;
            page.total += units;
            if before < end && page.total > start {
                if before < start && keys.is_empty() {
                    page.skip_first = start - before;
                }
                let key = (chat.as_str().to_owned(), row.get::<_, String>("id")?);
                if keys.last() != Some(&key) {
                    keys.push(key);
                }
            }
        }
        drop(rows);
        drop(statement);
        if let Some(list) = &mut page.contacts {
            *list = contacts.into_values().collect();
        }
        let mut statement = self
            .connection
            .prepare("SELECT * FROM messages WHERE chat = ? AND id = ?")?;
        for (chat, id) in keys {
            page.messages
                .push(statement.query_row(rusqlite::params![chat, id], message_from_row)?);
        }
        Ok(page)
    }

    /// How many messages filed under any of `chats` were sent at or after
    /// `sent_at`: how far back the chat must show to reach a message sent
    /// then.
    pub(crate) fn count_since(&self, chats: &[ChatId], sent_at: i64) -> rusqlite::Result<usize> {
        let placeholders = vec!["?"; chats.len()].join(", ");
        let count: i64 = self.connection.query_row(
            &format!(
                "SELECT COUNT(*) FROM messages WHERE chat IN ({placeholders}) AND sent_at >= ?"
            ),
            params_from_iter(
                chats
                    .iter()
                    .map(|chat| rusqlite::types::Value::from(chat.as_str().to_owned()))
                    .chain([rusqlite::types::Value::from(sent_at)]),
            ),
            |row| row.get(0),
        )?;
        Ok(usize::try_from(count).unwrap_or_default())
    }
}

/// Whether a row is kept by the query's search: the words in its
/// text, file name, link or author, or in its chat's title. The
/// title answer is remembered per chat for the scan.
fn search_kept(
    query: &LibraryQuery,
    contact: &ChatId,
    title_of: &dyn Fn(&ChatId) -> Option<String>,
    title_matches: &mut HashMap<ChatId, bool>,
    fields: [Option<&str>; 4],
) -> bool {
    if query.search.is_empty() {
        return true;
    }
    if fields
        .into_iter()
        .flatten()
        .any(|field| field.to_lowercase().contains(&query.search))
    {
        return true;
    }
    *title_matches.entry(contact.clone()).or_insert_with(|| {
        title_of(contact).is_some_and(|title| title.to_lowercase().contains(&query.search))
    })
}
