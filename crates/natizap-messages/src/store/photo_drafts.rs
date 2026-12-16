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
        files: Vec::new(),
    })
}

impl MessageStore {
    /// Keeps `draft` in the index, replacing any draft with its id,
    /// and removes the chat's oldest drafts beyond
    /// [`MAX_DRAFTS_PER_CHAT`], returning their ids so the caller can
    /// delete their folders. `chats` is every address the chat is
    /// known under (its phone and LID addresses alike), so drafts kept
    /// under either count towards the one cap; `draft.chat` counts
    /// even when it is missing from `chats`. Oldest is by
    /// `updated_at`, which every save stamps afresh (the first
    /// `created_at` is kept), so it is when a draft was last saved;
    /// the draft just kept is never removed,
    /// even when its stamp is the oldest.
    pub(crate) fn keep_photo_draft(
        &self,
        draft: &PhotoDraft,
        chats: &[&str],
    ) -> rusqlite::Result<Vec<String>> {
        let tx = self.connection.unchecked_transaction()?;
        let kept = (|| {
            tx.prepare_cached(
                "INSERT INTO photo_drafts
                     (id, chat, created_at, updated_at, as_document, view_once)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(id) DO UPDATE SET
                     chat = excluded.chat,
                     updated_at = excluded.updated_at,
                     as_document = excluded.as_document,
                     view_once = excluded.view_once",
            )?
            .execute(params![
                draft.id,
                draft.chat,
                draft.created_at,
                draft.updated_at,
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
            // The cap, in the same transaction as the save: a chat
            // keeps its newest drafts, and a fourth save takes the
            // oldest away with it, files and index alike (the folder
            // is the caller's, from the ids returned).
            let mut addresses: Vec<&str> = chats.to_vec();
            if !addresses.contains(&draft.chat.as_str()) {
                addresses.push(&draft.chat);
            }
            let marks = vec!["?"; addresses.len()].join(", ");
            let mut statement = tx.prepare(&format!(
                "SELECT id FROM photo_drafts WHERE chat IN ({marks})
                 ORDER BY updated_at, id"
            ))?;
            let ids = statement
                .query_map(params_from_iter(addresses), |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            drop(statement);
            let excess = ids.len().saturating_sub(MAX_DRAFTS_PER_CHAT);
            let mut evicted = Vec::new();
            for id in ids.into_iter().filter(|id| id != &draft.id).take(excess) {
                tx.prepare_cached("DELETE FROM photo_draft_files WHERE draft_id = ?1")?
                    .execute(params![id])?;
                tx.prepare_cached("DELETE FROM photo_drafts WHERE id = ?1")?
                    .execute(params![id])?;
                evicted.push(id);
            }
            Ok::<Vec<String>, rusqlite::Error>(evicted)
        })();
        let evicted = kept?;
        tx.commit()?;
        Ok(evicted)
    }

    /// Every photo draft kept for any of `chats` (a chat may be known
    /// under more than one address), oldest first, files in order.
    pub(crate) fn photo_drafts(&self, chats: &[&str]) -> rusqlite::Result<Vec<PhotoDraft>> {
        let mut drafts = Vec::new();
        for chat in chats {
            let mut statement = self.connection.prepare_cached(
                "SELECT id, chat, created_at, updated_at, as_document, view_once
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
            "SELECT id, chat, created_at, updated_at, as_document, view_once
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
    fn a_fourth_draft_removes_the_oldest_of_that_chat_only() -> rusqlite::Result<()> {
        let store = MessageStore::in_memory()?;
        let chat = ["a@s.whatsapp.net", "a@lid"];
        // Three kept, one of them under the chat's other address.
        for (id, address, at) in [
            ("d1", "a@s.whatsapp.net", 1),
            ("d2", "a@lid", 2),
            ("d3", "a@s.whatsapp.net", 3),
        ] {
            assert!(
                store
                    .keep_photo_draft(&draft(id, address, at), &chat)?
                    .is_empty()
            );
        }
        store.keep_photo_draft(&draft("other", "b@g.us", 1), &["b@g.us"])?;
        // The fourth save removes the oldest, across both addresses,
        // and leaves another chat's draft alone.
        let evicted = store.keep_photo_draft(&draft("d4", "a@s.whatsapp.net", 4), &chat)?;
        assert_eq!(evicted, ["d1"]);
        let kept = store.photo_drafts(&chat)?;
        assert_eq!(
            kept.iter()
                .map(|draft| draft.id.as_str())
                .collect::<Vec<_>>(),
            ["d2", "d3", "d4"]
        );
        assert_eq!(store.photo_drafts(&["b@g.us"])?.len(), 1);
        // Saving an old draft again stamps it newest, so the next
        // fourth save removes the one now oldest, never the one just
        // saved even when its stamp somehow stays the oldest.
        assert!(
            store
                .keep_photo_draft(&draft("d2", "a@lid", 5), &chat)?
                .is_empty()
        );
        let evicted = store.keep_photo_draft(&draft("d5", "a@s.whatsapp.net", 6), &chat)?;
        assert_eq!(evicted, ["d3"]);
        let evicted = store.keep_photo_draft(&draft("d6", "a@s.whatsapp.net", 0), &chat)?;
        assert_eq!(evicted, ["d4"]);
        let kept = store.photo_drafts(&chat)?;
        assert_eq!(
            kept.iter()
                .map(|draft| draft.id.as_str())
                .collect::<Vec<_>>(),
            ["d6", "d2", "d5"]
        );
        Ok(())
    }
}
