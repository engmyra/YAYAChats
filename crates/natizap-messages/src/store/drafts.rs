//! What was written in each chat and not sent yet, kept across launches.

use rusqlite::params;

use super::MessageStore;

impl MessageStore {
    /// Keeps `text` as `chat`'s draft, or forgets its draft when `None`.
    pub(crate) fn keep_draft(
        &self,
        chat: &str,
        draft: Option<(&str, i64)>,
    ) -> rusqlite::Result<()> {
        match draft {
            Some((text, at)) => self
                .connection
                .prepare_cached(
                    "INSERT OR REPLACE INTO drafts (chat, text, updated_at) VALUES (?1, ?2, ?3)",
                )?
                .execute(params![chat, text, at]),
            None => self
                .connection
                .prepare_cached("DELETE FROM drafts WHERE chat = ?1")?
                .execute(params![chat]),
        }
        .map(drop)
    }

    /// Every draft kept, as `(chat, text, updated_at)`.
    pub(crate) fn drafts(&self) -> rusqlite::Result<Vec<(String, String, i64)>> {
        self.connection
            .prepare_cached("SELECT chat, text, updated_at FROM drafts")?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_a_draft_until_it_is_forgotten() -> rusqlite::Result<()> {
        let store = MessageStore::in_memory()?;
        store.keep_draft("a@s.whatsapp.net", Some(("see you", 100)))?;
        store.keep_draft("a@s.whatsapp.net", Some(("see you at 8", 200)))?;
        store.keep_draft("b@g.us", Some(("ok", 300)))?;
        store.keep_draft("b@g.us", None)?;
        assert_eq!(
            store.drafts()?,
            [(
                "a@s.whatsapp.net".to_owned(),
                "see you at 8".to_owned(),
                200
            )]
        );
        Ok(())
    }
}
