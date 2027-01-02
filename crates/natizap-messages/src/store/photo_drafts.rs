//! The index of photo drafts: which chat each belongs to and what its
//! files are called. The files themselves live under `drafts/<id>/`
//! beside the store (see `crate::photo_drafts`).

use rusqlite::{params, params_from_iter};

use super::MessageStore;
use crate::photo_drafts::{DraftFile, MAX_DRAFTS_PER_CHAT, PhotoDraft};

/// One `photo_drafts` row, its files not read yet.
fn draft_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<PhotoDraft> {
    Ok(PhotoDraft {
        id: row.get(0)?,
        chat: row.get(1)?,
        created_at: row.get(2)?,
        updated_at: row.get(3)?,
        as_document: row.get(4)?,
        view_once: row.get(5)?,
        separately: row.get(6)?,
        files: Vec::new(),
    })
}

impl MessageStore {
    /// Keeps `draft` in the index, replacing any draft with its id.
    /// A new draft for a chat already holding
    /// [`MAX_DRAFTS_PER_CHAT`] is not kept at all — `false`, and
    /// nothing written — so the caller can warn that it will not
    /// be saved as a draft; the drafts kept stay. `chats` is every
    /// address the chat is known under (its phone and LID
    /// addresses alike), so drafts kept under either count towards
    /// the one cap; `draft.chat` counts even when it is missing
    /// from `chats`.
    pub(crate) fn keep_photo_draft(
        &self,
        draft: &PhotoDraft,
        chats: &[&str],
    ) -> rusqlite::Result<bool> {
        let tx = self.connection.unchecked_transaction()?;
        let kept = (|| {
            let mut addresses: Vec<&str> = chats.to_vec();
            if !addresses.contains(&draft.chat.as_str()) {
                addresses.push(&draft.chat);
            }
            let marks = vec!["?"; addresses.len()].join(", ");
            let mut statement = tx.prepare(&format!(
                "SELECT id FROM photo_drafts WHERE chat IN ({marks})"
            ))?;
            let ids = statement
                .query_map(params_from_iter(&addresses), |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            drop(statement);
            if !ids.iter().any(|id| id == &draft.id) && ids.len() >= MAX_DRAFTS_PER_CHAT {
                return Ok::<bool, rusqlite::Error>(false);
            }
            tx.prepare_cached(
                "INSERT INTO photo_drafts
                     (id, chat, created_at, updated_at, as_document, view_once, separately)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(id) DO UPDATE SET
                     chat = excluded.chat,
                     updated_at = excluded.updated_at,
                     as_document = excluded.as_document,
                     view_once = excluded.view_once,
                     separately = excluded.separately",
            )?
            .execute(params![
                draft.id,
                draft.chat,
                draft.created_at,
                draft.updated_at,
                draft.as_document,
                draft.view_once,
                draft.separately,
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
            Ok::<bool, rusqlite::Error>(true)
        })();
        let kept = kept?;
        tx.commit()?;
        Ok(kept)
    }

    /// Every photo draft kept for any of `chats` (a chat may be known
    /// under more than one address), oldest first, files in order.
    pub(crate) fn photo_drafts(&self, chats: &[&str]) -> rusqlite::Result<Vec<PhotoDraft>> {
        let mut drafts = Vec::new();
        for chat in chats {
            let mut statement = self.connection.prepare_cached(
                "SELECT id, chat, created_at, updated_at, as_document, view_once, separately
                 FROM photo_drafts WHERE chat = ?1 ORDER BY created_at, id",
            )?;
            let rows = statement.query_map(params![chat], draft_row)?;
            for draft in rows {
                let mut draft = draft?;
                if drafts.iter().any(|kept: &PhotoDraft| kept.id == draft.id) {
                    continue;
                }
                draft.files = self.photo_draft_files(&draft.id)?;
                drafts.push(draft);
            }
        }
        drafts.sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
        Ok(drafts)
    }

    /// Every photo draft kept, for any chat, oldest first: what the
    /// chat list orders and previews from at startup, before any chat
    /// is opened.
    pub(crate) fn all_photo_drafts(&self) -> rusqlite::Result<Vec<PhotoDraft>> {
        let mut statement = self.connection.prepare_cached(
            "SELECT id, chat, created_at, updated_at, as_document, view_once, separately
             FROM photo_drafts ORDER BY created_at, id",
        )?;
        let rows = statement.query_map([], draft_row)?;
        let mut drafts = Vec::new();
        for draft in rows {
            let mut draft = draft?;
            draft.files = self.photo_draft_files(&draft.id)?;
            drafts.push(draft);
        }
        Ok(drafts)
    }

    /// One draft's files, in order.
    fn photo_draft_files(&self, id: &str) -> rusqlite::Result<Vec<DraftFile>> {
        self.connection
            .prepare_cached(
                "SELECT name, stored, caption FROM photo_draft_files
                 WHERE draft_id = ?1 ORDER BY place",
            )?
            .query_map(params![id], |row| {
                Ok(DraftFile {
                    name: row.get(0)?,
                    stored: row.get(1)?,
                    caption: row.get(2)?,
                })
            })?
            .collect()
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
            updated_at: created_at,
            as_document: true,
            view_once: false,
            separately: true,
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
        store.keep_photo_draft(&draft("d2", "a@s.whatsapp.net", 2), &["a@s.whatsapp.net"])?;
        store.keep_photo_draft(&draft("d1", "a@s.whatsapp.net", 1), &["a@s.whatsapp.net"])?;
        store.keep_photo_draft(&draft("d3", "b@g.us", 3), &["b@g.us"])?;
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
        assert!(kept[0].separately);
        // Re-keeping stamps updated_at and keeps the first created_at.
        let mut edited = draft("d1", "a@s.whatsapp.net", 9);
        edited.updated_at = 9;
        store.keep_photo_draft(&edited, &["a@s.whatsapp.net"])?;
        let kept = store.all_photo_drafts()?;
        let d1 = kept.iter().find(|draft| draft.id == "d1").unwrap();
        assert_eq!((d1.created_at, d1.updated_at), (1, 9));
        store.forget_photo_draft("d1")?;
        let kept = store.photo_drafts(&["a@s.whatsapp.net"])?;
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].id, "d2");
        Ok(())
    }

    #[test]
    fn a_fourth_draft_is_not_kept_and_the_three_stay() -> rusqlite::Result<()> {
        let store = MessageStore::in_memory()?;
        let chat = ["a@s.whatsapp.net", "a@lid"];
        // Three kept, one of them under the chat's other address.
        for (id, address, at) in [
            ("d1", "a@s.whatsapp.net", 1),
            ("d2", "a@lid", 2),
            ("d3", "a@s.whatsapp.net", 3),
        ] {
            assert!(store.keep_photo_draft(&draft(id, address, at), &chat)?);
        }
        store.keep_photo_draft(&draft("other", "b@g.us", 1), &["b@g.us"])?;
        // The fourth is refused across both addresses, the three
        // kept stay, and another chat's draft is untouched.
        assert!(!store.keep_photo_draft(&draft("d4", "a@s.whatsapp.net", 4), &chat)?);
        let kept = store.photo_drafts(&chat)?;
        assert_eq!(
            kept.iter()
                .map(|draft| draft.id.as_str())
                .collect::<Vec<_>>(),
            ["d1", "d2", "d3"]
        );
        assert_eq!(store.photo_drafts(&["b@g.us"])?.len(), 1);
        // Re-keeping one already held still works at the cap.
        assert!(store.keep_photo_draft(&draft("d2", "a@lid", 5), &chat)?);
        // Deleting one makes room for a new draft again.
        store.forget_photo_draft("d1")?;
        assert!(store.keep_photo_draft(&draft("d4", "a@s.whatsapp.net", 6), &chat)?);
        Ok(())
    }
}
