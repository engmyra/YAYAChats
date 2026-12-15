//! Messages that open only once, opened.

use rusqlite::params;

use crate::message::ViewOnce;

/// Marks a view-once message opened and forgets its file and previews, so
/// nothing of it can show again.
pub(super) fn open(tx: &rusqlite::Transaction<'_>, message_id: &str) -> rusqlite::Result<()> {
    tx.prepare_cached(&format!(
        "UPDATE messages SET view_once = {opened}, media_file = NULL, media_poster = NULL,
             media_thumbnail = NULL, media_hd_thumbnail_path = NULL
         WHERE id = ?1 AND view_once = {sealed}",
        opened = ViewOnce::Opened.code(),
        sealed = ViewOnce::Sealed.code(),
    ))?
    .execute(params![message_id])
    .map(drop)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use natizap_protocol::{ChatId, ContentKind, Media};

    use crate::message::{Delivery, Message, MessageChange, ViewOnce};
    use crate::store::MessageStore;

    fn sealed_photo() -> Message {
        Message {
            chat: ChatId::new("1@s.whatsapp.net"),
            id: "once".into(),
            from_me: false,
            sender: None,
            author: None,
            sent_at: 10,
            kind: ContentKind::Photo,
            text: None,
            edited: false,
            deleted: false,
            delivery: Delivery::Sent,
            quote: None,
            media: Some(Media {
                direct_path: "/v/once".into(),
                thumbnail: Some(vec![1]),
                ..Media::default()
            }),
            media_file: Some(PathBuf::from("/tmp/once.jpg")),
            media_poster: None,
            starred: false,
            pinned_until: None,
            sender_phone: None,
            extra: None,
            forwarding: None,
            link: None,
            secret: None,
            view_once: Some(ViewOnce::Sealed),
        }
    }

    #[test]
    fn a_sealed_photo_stays_out_of_the_chats_media() -> rusqlite::Result<()> {
        let mut store = MessageStore::in_memory()?;
        let photo = sealed_photo();
        let chats = [photo.chat.clone()];
        store.apply(&[MessageChange::Received(photo)])?;

        let (count, newest) = store.media(&chats, 10)?;
        assert_eq!((count, newest.len()), (0, 0));
        assert_eq!(store.library(&chats)?.len(), 0);
        let kept = store.latest(&chats, 1)?.remove(0);
        assert_eq!(kept.view_once, Some(ViewOnce::Sealed));
        assert!(kept.media.is_some());
        Ok(())
    }

    fn phone_placeholder() -> Message {
        Message {
            media: None,
            media_file: None,
            view_once: Some(ViewOnce::OnPhone),
            ..sealed_photo()
        }
    }

    #[test]
    fn sealed_content_overwrites_the_phone_placeholder() -> rusqlite::Result<()> {
        let mut store = MessageStore::in_memory()?;
        let photo = sealed_photo();
        let chats = [photo.chat.clone()];
        // WhatsApp first tells linked devices only that a view-once
        // message came; the content itself can still arrive after,
        // live or with the history the phone resends.
        store.apply(&[MessageChange::Received(phone_placeholder())])?;
        store.apply(&[MessageChange::Received(photo)])?;

        let kept = store.latest(&chats, 1)?.remove(0);
        assert_eq!(kept.view_once, Some(ViewOnce::Sealed));
        assert!(kept.media.is_some());
        Ok(())
    }

    #[test]
    fn the_phone_placeholder_never_downgrades_sealed_content() -> rusqlite::Result<()> {
        let mut store = MessageStore::in_memory()?;
        let photo = sealed_photo();
        let chats = [photo.chat.clone()];
        store.apply(&[MessageChange::Received(photo)])?;
        store.apply(&[MessageChange::Received(phone_placeholder())])?;

        let kept = store.latest(&chats, 1)?.remove(0);
        assert_eq!(kept.view_once, Some(ViewOnce::Sealed));
        assert!(kept.media.is_some());
        Ok(())
    }

    #[test]
    fn once_opened_nothing_of_it_shows_even_if_the_history_brings_it_back() -> rusqlite::Result<()>
    {
        let mut store = MessageStore::in_memory()?;
        let photo = sealed_photo();
        let chats = [photo.chat.clone()];
        store.apply(&[MessageChange::Received(photo.clone())])?;
        store.apply(&[MessageChange::OpenedOnce {
            message_id: "once".into(),
        }])?;
        store.apply(&[MessageChange::Received(photo)])?;

        let kept = store.latest(&chats, 1)?.remove(0);
        assert_eq!(kept.view_once, Some(ViewOnce::Opened));
        assert_eq!(
            (kept.media, kept.media_file, kept.media_poster),
            (None, None, None)
        );
        Ok(())
    }
}
