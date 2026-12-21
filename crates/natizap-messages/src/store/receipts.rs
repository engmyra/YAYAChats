//! Who got and who read each message this account sent, and when: what a
//! message's info shows.

use natizap_protocol::ChatId;
use rusqlite::{Transaction, params};

use super::MessageStore;
use crate::message::Delivery;

/// What one person's phone said about a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Receipt {
    pub(crate) reader: ChatId,
    /// When it reached their phone, in Unix seconds.
    pub(crate) delivered_at: Option<i64>,
    /// When they read or played it.
    pub(crate) read_at: Option<i64>,
}

/// Keeps that `by` got (`delivery` delivered) or read the messages `ids`
/// at `at`. The first time of each kind stays: receipts can come again.
pub(super) fn keep(
    tx: &Transaction<'_>,
    ids: &[String],
    by: &ChatId,
    delivery: Delivery,
    at: i64,
) -> rusqlite::Result<()> {
    if by.as_str().is_empty() {
        return Ok(());
    }
    // Reading implies the message arrived, even with that receipt lost.
    let (delivered, read) = match delivery {
        Delivery::Read => (Some(at), Some(at)),
        _ => (Some(at), None),
    };
    let mut keep = tx.prepare_cached(
        "INSERT INTO receipts (message_id, reader, delivered_at, read_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (message_id, reader) DO UPDATE SET
            delivered_at = COALESCE(receipts.delivered_at, excluded.delivered_at),
            read_at = COALESCE(receipts.read_at, excluded.read_at)",
    )?;
    for id in ids {
        keep.execute(params![id, by.as_str(), delivered, read])?;
    }
    Ok(())
}

impl MessageStore {
    /// What each person's phone said about message `id`, those who read
    /// it first, earliest first.
    pub(crate) fn receipts(&self, id: &str) -> rusqlite::Result<Vec<Receipt>> {
        self.connection
            .prepare_cached(
                "SELECT reader, delivered_at, read_at FROM receipts WHERE message_id = ?1
                 ORDER BY read_at IS NULL, read_at, delivered_at",
            )?
            .query_map(params![id], |row| {
                Ok(Receipt {
                    reader: ChatId::new(&row.get::<_, String>(0)?),
                    delivered_at: row.get(1)?,
                    read_at: row.get(2)?,
                })
            })?
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use crate::message::MessageChange;

    use super::*;

    fn receipt(id: &str, by: &str, delivery: Delivery, at: i64) -> MessageChange {
        MessageChange::Progressed {
            chat: ChatId::new("1@g.us"),
            ids: vec![id.into()],
            delivery,
            by: ChatId::new(by),
            at,
        }
    }

    #[test]
    fn keeps_when_each_person_got_and_read_a_message() -> rusqlite::Result<()> {
        let mut store = MessageStore::in_memory()?;
        store.apply(&[
            receipt("m", "ana@lid", Delivery::Delivered, 10),
            receipt("m", "bia@lid", Delivery::Delivered, 11),
            receipt("m", "ana@lid", Delivery::Read, 20),
            // A late repeat changes nothing.
            receipt("m", "ana@lid", Delivery::Delivered, 30),
        ])?;
        let seen: Vec<(String, Option<i64>, Option<i64>)> = store
            .receipts("m")?
            .into_iter()
            .map(|r| (r.reader.as_str().to_owned(), r.delivered_at, r.read_at))
            .collect();
        assert_eq!(
            seen,
            [
                ("ana@lid".to_owned(), Some(10), Some(20)),
                ("bia@lid".to_owned(), Some(11), None)
            ]
        );
        Ok(())
    }
}
