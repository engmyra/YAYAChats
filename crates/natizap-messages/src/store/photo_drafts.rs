//! The index of photo drafts: which chat each belongs to and what its
//! files are called. The files themselves live under `drafts/<id>/`
//! beside the store (see `crate::photo_drafts`).

use rusqlite::params;

use super::MessageStore;
use crate::photo_drafts::{DraftFile, PhotoDraft};

impl MessageStore {
    /// Keeps `draft` in the index, replacing any draft with its id.
    pub(crate) fn keep_photo_draft(&self, draft: &PhotoDraft) -> rusqlite::Result<()> {
        let tx = self.connection.unchecked_transaction()?;
        let kept = (|| {
            tx.prepare_cached(
                "INSERT OR REPLACE INTO photo_drafts
                     (id, chat, created_at, as_document, view_once)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
            )?
            .execute(params![
                draft.id,
                draft.chat,
                draft.created_at,
                draft.as_document,
                draft.view_once,
            ])?;
            tx.prepare_cached("DELETE FROM photo_draft_files WHERE draft_id = ?1")?
                .execute(params![draft.id])?;
            for (place, file) in draft.files.iter().enumerate() {
                tx.prepare_cached(
                    "INSERT INTO photo_draft_files
                         (draft_id, place, name, stored, caption)
                         VALUES (?1, ?2, ?3, ?4, ?5)",
                )?
                .execute(params![
                    draft.id,
                    i64::try_from(place).unwrap_or(i64::MAX),
                    file.name,
                    file.stored,
                    file.caption,
                ])?;
            }
            Ok::<(), rusqlite::Error>(())
        })();
        kept?;
        tx.commit()
    }

    /// Every photo draft kept for any of `chats` (a chat may be known
    /// under more than one address), oldest first, files in order.
    pub(crate) fn photo_drafts(&self, chats: &[&str]) -> rusqlite::Result<Vec<PhotoDraft>> {
        let mut drafts = Vec::new();
        for chat in chats {
            let mut statement = self.connection.prepare_cached(
                "SELECT id, chat, created_at, as_document, view_once
                 FROM photo_drafts WHERE chat = ?1 ORDER BY created_at, id",
            )?;
            let rows = statement.query_map(params![chat], |row| {
                Ok(PhotoDraft {
                    id: row.get(0)?,
                    chat: row.get(1)?,
                    created_at: row.get(2)?,
                    as_document: row.get(3)?,
                    view_once: row.get(4)?,
                    files: Vec::new(),
                })
            })?;
            for draft in rows {
                let mut draft = draft?;
                if drafts.iter().any(|kept: &PhotoDraft| kept.id == draft.id) {
                    continue;
                }
                draft.files = self
                    .connection
                    .prepare_cached(
                        "SELECT name, stored, caption FROM photo_draft_files
                         WHERE draft_id = ?1 ORDER BY place",
                    )?
                    .query_map(params![draft.id], |row| {
                        Ok(DraftFile {
                            name: row.get(0)?,
                            stored: row.get(1)?,
                            caption: row.get(2)?,
                        })
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                drafts.push(draft);
            }
        }
        drafts.sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
        Ok(drafts)
    }

    /// Forgets the photo draft `id` from the index; its folder is the
    /// caller's to delete.
    pub(crate) fn forget_photo_draft(&self, id: &str) -> rusqlite::Result<()> {
        self.connection
            .prepare_cached("DELETE FROM photo_draft_files WHERE draft_id = ?1")?
            .execute(params![id])?;
        self.connection
            .prepare_cached("DELETE FROM photo_drafts WHERE id = ?1")?
            .execute(params![id])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(id: &str, chat: &str, created_at: i64) -> PhotoDraft {
        PhotoDraft {
            id: id.to_owned(),
            chat: chat.to_owned(),
            created_at,
            as_document: true,
            view_once: false,
            files: vec![
                DraftFile {
                    name: "a.jpg".to_owned(),
                    stored: "0-a.jpg".to_owned(),
                    caption: "look".to_owned(),
                },
                DraftFile {
                    name: "b.jpg".to_owned(),
                    stored: "1-b.jpg".to_owned(),
                    caption: String::new(),
                },
            ],
        }
    }

    #[test]
    fn keeps_a_photo_draft_until_it_is_forgotten() -> rusqlite::Result<()> {
        let store = MessageStore::in_memory()?;
        store.keep_photo_draft(&draft("d2", "a@s.whatsapp.net", 2))?;
        store.keep_photo_draft(&draft("d1", "a@s.whatsapp.net", 1))?;
        store.keep_photo_draft(&draft("d3", "b@g.us", 3))?;
        // Found under either address of the chat, oldest first, once.
        let kept = store.photo_drafts(&["a@s.whatsapp.net", "a@lid"])?;
        assert_eq!(
            kept.iter()
                .map(|draft| draft.id.as_str())
                .collect::<Vec<_>>(),
            ["d1", "d2"]
        );
        assert_eq!(kept[0].files[0].caption, "look");
        assert!(kept[0].as_document);
        store.forget_photo_draft("d1")?;
        let kept = store.photo_drafts(&["a@s.whatsapp.net"])?;
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].id, "d2");
        Ok(())
    }
}
