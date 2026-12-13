//! Messages translated on this computer, kept so each is translated
//! once: reopening a chat, or showing the original and translating
//! again, reads it back instead of running the models again.

use rusqlite::params;

use super::MessageStore;

/// One kept translation: the message, the language it was translated
/// into (`en`, `ar`, `pt`), the language it was in when told, and the
/// translation itself.
pub(crate) type KeptTranslation = (String, String, Option<String>, String);

impl MessageStore {
    /// Keeps `text` as message `message_id` translated into `into_lang`.
    pub(crate) fn keep_translation(
        &self,
        message_id: &str,
        into_lang: &str,
        from: Option<&str>,
        text: &str,
    ) -> rusqlite::Result<()> {
        self.connection
            .prepare_cached(
                "INSERT OR REPLACE INTO translations (message_id, into_lang, from_lang, text)
                 VALUES (?1, ?2, ?3, ?4)",
            )?
            .execute(params![message_id, into_lang, from, text])
            .map(drop)
    }

    /// Every translation kept.
    pub(crate) fn translations(&self) -> rusqlite::Result<Vec<KeptTranslation>> {
        self.connection
            .prepare_cached("SELECT message_id, into_lang, from_lang, text FROM translations")?
            .query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })?
            .collect()
    }
}
