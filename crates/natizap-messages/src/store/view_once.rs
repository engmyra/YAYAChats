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
            local_note: None,
            separate: false,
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
            local_note: None,
            separate: false,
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
    fn a_stub_under_the_other_address_meets_its_sealed_content() -> rusqlite::Result<()> {
        // The stub filed under the LID, the content under the phone
        // number (or the other way round): one message, and it opens.
        for stub_first in [true, false] {
            let mut store = MessageStore::in_memory()?;
            let mut stub = phone_placeholder();
            stub.chat = ChatId::new("208@lid");
            let photo = sealed_photo();
            let chats = [stub.chat.clone(), photo.chat.clone()];
            let (first, second) = if stub_first {
                (stub, photo)
            } else {
                (photo, stub)
            };
            store.apply(&[MessageChange::Received(first)])?;
            store.apply(&[MessageChange::Received(second)])?;

            let kept = store.latest(&chats, 10)?;
            assert_eq!(kept.len(), 1, "stub first: {stub_first}");
            assert_eq!(kept[0].view_once, Some(ViewOnce::Sealed));
            assert!(kept[0].media.is_some());
        }
        Ok(())
    }

    #[test]
    fn a_stub_with_its_media_here_stands_sealed() -> rusqlite::Result<()> {
        // A row stuck as the phone-only placeholder although the
        // media columns are filled (filed before the resealing
        // migration, or under the other address): reading it back
        // stands it sealed, so it opens here.
        let mut store = MessageStore::in_memory()?;
        let mut stuck = sealed_photo();
        stuck.view_once = Some(ViewOnce::OnPhone);
        stuck.media.as_mut().expect("media").media_key = vec![7];
        let chats = [stuck.chat.clone()];
        store.apply(&[MessageChange::Received(stuck)])?;

        let kept = store.latest(&chats, 1)?.remove(0);
        assert_eq!(kept.view_once, Some(ViewOnce::Sealed));
        assert!(kept.media.is_some());
        assert!(kept.media_file.is_some());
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
