//! Finding messages by their text, in one chat or in every chat, through
//! the trigram index (`messages_fts`).

use natizap_protocol::ChatId;
use rusqlite::params_from_iter;
use rusqlite::types::Value;

use super::{MessageStore, dedupe_by_id, message_from_row};
use crate::message::Message;
use crate::text_search::{Case, Kind, folded};

/// The fewest characters the trigram index can look up; shorter queries
/// read the chat's messages one by one.
const TRIGRAM: usize = 3;

/// `query` as the trigram index takes it: each word a phrase of its own,
/// every one required, in any order (fix353d).
fn fts_query(query: &str) -> String {
    query
        .split_whitespace()
        .map(|word| format!("\"{}\"", word.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" AND ")
}

/// Every way of writing `query` with each letter small or capital.
fn spellings(query: &str) -> Vec<String> {
    query.chars().fold(vec![String::new()], |spelled, ch| {
        let lower: String = ch.to_lowercase().collect();
        let upper: String = ch.to_uppercase().collect();
        let forms = if lower == upper {
            vec![lower]
        } else {
            vec![lower, upper]
        };
        spelled
            .iter()
            .flat_map(|start| forms.iter().map(move |form| format!("{start}{form}")))
            .collect()
    })
}

impl MessageStore {
    /// The messages whose text holds `query`, newest first, at most
    /// `limit`: in `chats` when given, else in every chat but status
    /// updates.
    pub(crate) fn search(
        &self,
        chats: Option<&[ChatId]>,
        query: &str,
        case: Case,
        kind: Kind,
        limit: usize,
    ) -> rusqlite::Result<Vec<Message>> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(Vec::new());
        }
        if kind == Kind::Notes {
            // Only the local note beside a message answers
            // (fix463): its text, file name and photo text are
            // not looked at, however well they match.
            let mut found: Vec<Message> = self
                .note_matches(chats, query, Kind::Any, limit.saturating_mul(4))?
                .into_iter()
                .filter(|message| {
                    // A topic item note (fix482) is not on the
                    // message row; its SQL word test already ran.
                    message.local_note.as_deref().is_none_or(|note| {
                        case.finds_words(note, query)
                            || matches!(case, Case::Insensitive)
                    })
                })
                .collect();
            found.sort_by_key(|message| std::cmp::Reverse(message.sent_at));
            let mut found = dedupe_by_id(found);
            found.truncate(limit);
            return Ok(found);
        }
        if kind == Kind::Topics {
            // Only saved messages answer (fix470), by their own
            // words or their topic's name.
            let mut found = self.topic_matches(chats, query, limit.saturating_mul(4))?;
            found.sort_by_key(|message| std::cmp::Reverse(message.sent_at));
            let mut found = dedupe_by_id(found);
            found.truncate(limit);
            return Ok(found);
        }
        let mut values: Vec<Value> = Vec::new();
        let (source, matching) = if query.chars().count() >= TRIGRAM {
            // Quoted FTS5 phrases, one a word, all of them required.
            values.push(Value::from(fts_query(query)));
            (
                "messages_fts JOIN messages ON messages.rowid = messages_fts.rowid",
                "messages_fts MATCH ?".to_owned(),
            )
        } else {
            // Too short for the index. SQLite folds ASCII letters only, so
            // every way of writing the query's one or two characters is
            // looked for, at most four.
            let spellings = match case {
                Case::Sensitive => vec![query.to_owned()],
                Case::Insensitive => spellings(query),
            };
            let tests = vec![
                "instr(messages.text, ?) > 0 OR instr(messages.media_name, ?) > 0";
                spellings.len()
            ]
            .join(" OR ");
            values.extend(
                spellings
                    .into_iter()
                    .flat_map(|spelling| [Value::from(spelling.clone()), Value::from(spelling)]),
            );
            ("messages", format!("({tests})"))
        };
        let scope = scope(chats, &mut values);
        // A case-sensitive search drops some of what the index finds, so
        // it asks for more to fill `limit`.
        let asked = match case {
            Case::Sensitive => limit.saturating_mul(4),
            Case::Insensitive => limit,
        };
        values.push(Value::from(i64::try_from(asked).unwrap_or(i64::MAX)));
        let found: Vec<Message> = self
            .connection
            .prepare(&format!(
                "SELECT messages.* FROM {source}
                 WHERE {matching} AND {scope} AND {kind} AND messages.deleted = 0
                 ORDER BY messages.sent_at DESC LIMIT ?",
                kind = kind.sql()
            ))?
            .query_map(params_from_iter(values), message_from_row)?
            .collect::<rusqlite::Result<_>>()?;
        let mut found: Vec<Message> = found
            .into_iter()
            .filter(|message| {
                let name = message
                    .media
                    .as_ref()
                    .and_then(|media| media.file_name.as_deref());
                [message.text.as_deref(), name, message.local_note.as_deref()]
                    .into_iter()
                    .flatten()
                    .any(|text| case.finds_words(text, query))
            })
            .take(limit)
            .collect();
        for noted in self.note_matches(chats, query, kind, limit)? {
            if !found.iter().any(|message| message.id == noted.id) {
                found.push(noted);
            }
        }
        for photo in self.photo_matches(chats, query, kind, limit)? {
            if !found.iter().any(|message| message.id == photo.id) {
                found.push(photo);
            }
        }
        found.sort_by_key(|message| std::cmp::Reverse(message.sent_at));
        // Copies under both addresses found once.
        let mut found = dedupe_by_id(found);
        found.truncate(limit);
        Ok(found)
    }

    /// Messages saved to a topic whose words or topic name hold
    /// every word of `query`, newest first (fix470).
    fn topic_matches(
        &self,
        chats: Option<&[ChatId]>,
        query: &str,
        limit: usize,
    ) -> rusqlite::Result<Vec<Message>> {
        let words: Vec<String> = query
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let tests = vec![
            "(instr(lower(messages.text), ?) > 0 \
              OR instr(lower(messages.local_note), ?) > 0 \
              OR instr(lower(topic_messages.note), ?) > 0 \
              OR instr(lower(topics.name), ?) > 0)";
            words.len()
        ]
        .join(" AND ");
        let mut values: Vec<Value> = words
            .into_iter()
            .flat_map(|word| {
                [
                    Value::from(word.clone()),
                    Value::from(word.clone()),
                    Value::from(word.clone()),
                    Value::from(word),
                ]
            })
            .collect();
        let scope = scope(chats, &mut values);
        values.push(Value::from(i64::try_from(limit).unwrap_or(i64::MAX)));
        self.connection
            .prepare(&format!(
                "SELECT messages.* FROM topic_messages
                 JOIN topics ON topics.id = topic_messages.topic_id
                 JOIN messages ON messages.chat = topic_messages.chat
                    AND messages.id = topic_messages.message_id
                 WHERE {tests} AND {scope} AND messages.deleted = 0
                 ORDER BY messages.sent_at DESC LIMIT ?"
            ))?
            .query_map(params_from_iter(values), message_from_row)?
            .collect()
    }

    /// The messages whose local note (fix263) holds `query`,
    /// newest first. Notes are not in the text index — they are
    /// this computer's alone — so they are read directly; few
    /// messages carry one. Capitals fold for ASCII, as the short
    /// query path does.
    fn note_matches(
        &self,
        chats: Option<&[ChatId]>,
        query: &str,
        kind: Kind,
        limit: usize,
    ) -> rusqlite::Result<Vec<Message>> {
        // Every word, in any order (fix353d, fix463): the whole
        // query as one phrase missed a note holding its words
        // apart. Capitals fold for ASCII here; the caller checks
        // the case rule on what this returns.
        let words: Vec<String> = query
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let tests = vec![
            "(instr(lower(messages.local_note), ?) > 0 \
              OR EXISTS (SELECT 1 FROM topic_messages \
                WHERE topic_messages.chat = messages.chat \
                AND topic_messages.message_id = messages.id \
                AND instr(lower(topic_messages.note), ?) > 0))";
            words.len()
        ]
        .join(" AND ");
        let mut values: Vec<Value> = words
            .into_iter()
            .flat_map(|word| [Value::from(word.clone()), Value::from(word)])
            .collect();
        let scope = scope(chats, &mut values);
        values.push(Value::from(i64::try_from(limit).unwrap_or(i64::MAX)));
        self.connection
            .prepare(&format!(
                "SELECT messages.* FROM messages
                 WHERE {tests}
                   AND {scope} AND {kind} AND messages.deleted = 0
                 ORDER BY messages.sent_at DESC LIMIT ?",
                kind = kind.sql()
            ))?
            .query_map(params_from_iter(values), message_from_row)?
            .collect()
    }

    /// Stored messages in `chats` sent in `[from, until)`, oldest
    /// first, by id and send time: the search calendar's days. Only
    /// what this computer already holds; nothing is fetched.
    pub(crate) fn messages_between(
        &self,
        chats: &[ChatId],
        from: i64,
        until: i64,
    ) -> rusqlite::Result<Vec<(String, i64)>> {
        if chats.is_empty() {
            return Ok(Vec::new());
        }
        let mut values = Vec::new();
        let scope = scope(Some(chats), &mut values);
        values.push(Value::from(from));
        values.push(Value::from(until));
        self.connection
            .prepare(&format!(
                "SELECT messages.id, messages.sent_at FROM messages
                 WHERE {scope} AND messages.deleted = 0
                   AND messages.sent_at >= ? AND messages.sent_at < ?
                 ORDER BY messages.sent_at ASC, messages.rowid ASC"
            ))?
            .query_map(params_from_iter(values), |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?
            .collect()
    }

    /// The photos whose text, as read, holds `query`, newest first. Read
    /// text has no reliable capitals nor accents, so neither counts.
    fn photo_matches(
        &self,
        chats: Option<&[ChatId]>,
        query: &str,
        kind: Kind,
        limit: usize,
    ) -> rusqlite::Result<Vec<Message>> {
        let mut values = vec![Value::from(folded(query))];
        let scope = scope(chats, &mut values);
        values.push(Value::from(i64::try_from(limit).unwrap_or(i64::MAX)));
        self.connection
            .prepare(&format!(
                "SELECT messages.* FROM photo_text
                 JOIN messages ON messages.id = photo_text.message_id
                 WHERE instr(photo_text.folded, ?) > 0 AND {scope} AND {kind}
                   AND messages.deleted = 0
                 ORDER BY messages.sent_at DESC LIMIT ?",
                kind = kind.sql()
            ))?
            .query_map(params_from_iter(values), message_from_row)?
            .collect()
    }
}

/// The SQL test keeping messages in `chats` when given, else in every chat
/// but status updates; its values go on `values`.
fn scope(chats: Option<&[ChatId]>, values: &mut Vec<Value>) -> String {
    match chats {
        Some(chats) => {
            values.extend(
                chats
                    .iter()
                    .map(|chat| Value::from(chat.as_str().to_owned())),
            );
            format!("messages.chat IN ({})", vec!["?"; chats.len()].join(", "))
        }
        None => "messages.chat NOT LIKE '%@broadcast'".to_owned(),
    }
}
