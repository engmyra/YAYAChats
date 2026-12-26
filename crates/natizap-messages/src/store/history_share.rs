//! The recent text of a group, as sharing it with a member who
//! joined lately reads it: only what WhatsApp already accepted,
//! never a message still sending, failed, deleted or edited, and
//! never one whose author is unknown. Plain text only, as
//! WhatsApp's own sharing sends; photos and the rest stay behind.

use natizap_protocol::{ChatId, ContentKind, HistoryText};
use rusqlite::params_from_iter;

use super::MessageStore;

impl MessageStore {
    /// The newest `limit` shareable text messages filed under any of
    /// `chats` (a group's addresses), oldest first.
    pub(crate) fn recent_text_history(
        &self,
        chats: &[ChatId],
        limit: usize,
    ) -> rusqlite::Result<Vec<HistoryText>> {
        if chats.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let placeholders = vec!["?"; chats.len()].join(", ");
        let mut statement = self.connection.prepare(&format!(
            "SELECT id, from_me, sender, sent_at, text FROM messages
             WHERE chat IN ({placeholders})
               AND kind = ? AND text IS NOT NULL AND text <> ''
               AND deleted = 0 AND edited = 0 AND sent_at > 0
               AND delivery IN ('sent', 'delivered', 'read')
               AND id NOT LIKE 'local-%'
               AND (from_me = 1 OR sender IS NOT NULL)
             ORDER BY sent_at DESC, id DESC
             LIMIT ?"
        ))?;
        let mut params: Vec<rusqlite::types::Value> = chats
            .iter()
            .map(|chat| rusqlite::types::Value::Text(chat.as_str().to_owned()))
            .collect();
        params.push(rusqlite::types::Value::Text(
            ContentKind::Text.label().to_owned(),
        ));
        params.push(rusqlite::types::Value::Integer(
            i64::try_from(limit).unwrap_or(i64::MAX),
        ));
        let rows = statement.query_map(params_from_iter(params), |row| {
            Ok(HistoryText {
                id: row.get(0)?,
                from_me: row.get(1)?,
                sender: row
                    .get::<_, Option<String>>(2)?
                    .map(|sender| ChatId::new(&sender)),
                sent_at: row.get(3)?,
                text: row.get(4)?,
            })
        })?;
        let mut messages: Vec<HistoryText> = rows.collect::<Result<_, _>>()?;
        messages.reverse();
        Ok(messages)
    }
}

#[cfg(test)]
mod tests {
    use super::MessageStore;
    use natizap_protocol::ChatId;

    #[test]
    fn only_accepted_unedited_text_with_an_author_is_offered() -> rusqlite::Result<()> {
        let store = MessageStore::in_memory()?;
        store.connection.execute_batch(
            "INSERT INTO messages
                 (chat, id, from_me, sender, sent_at, kind, text, edited, deleted, delivery)
             VALUES
                 ('1@g.us', 'a', 0, '5511@s.whatsapp.net', 10, 'Message', 'old', 0, 0, 'sent'),
                 ('1@g.us', 'b', 1, NULL, 20, 'Message', 'mine', 0, 0, 'delivered'),
                 ('1@g.us', 'c', 0, '5511@s.whatsapp.net', 30, 'Message', 'edited', 1, 0, 'sent'),
                 ('1@g.us', 'd', 0, '5511@s.whatsapp.net', 40, 'Message', 'gone', 0, 1, 'sent'),
                 ('1@g.us', 'e', 1, NULL, 50, 'Message', 'sending', 0, 0, 'sending'),
                 ('1@g.us', 'f', 0, NULL, 60, 'Message', 'unknown author', 0, 0, 'sent'),
                 ('1@g.us', 'g', 0, '5511@s.whatsapp.net', 70, 'Photo', 'caption', 0, 0, 'sent'),
                 ('2@g.us', 'h', 0, '5511@s.whatsapp.net', 80, 'Message', 'other group', 0, 0, 'sent');",
        )?;
        let offered = store.recent_text_history(&[ChatId::new("1@g.us")], 25)?;
        let ids: Vec<&str> = offered.iter().map(|message| message.id.as_str()).collect();
        assert_eq!(ids, ["a", "b"]);
        // The newest one wins when fewer are asked for.
        let offered = store.recent_text_history(&[ChatId::new("1@g.us")], 1)?;
        assert_eq!(offered[0].id, "b");
        Ok(())
    }
}
