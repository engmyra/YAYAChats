//! GIFs: the ones sent and received in every chat, kept on this computer
//! as the tray's GIF tab lists them, favorites first, and found by what
//! their captions say and who sent them. Nothing is looked up online.

mod inline;

use std::collections::HashMap;
use std::path::Path;

use natizap_protocol::{ChatId, PersonName};

pub(crate) use inline::{InlineGif, Retired};

use crate::items::{MediaView, media_view};
use crate::message::Message;
use crate::store::MessageStore;
use crate::text_search::folded;

/// A GIF the tray offers.
#[derive(Debug, Clone)]
pub(crate) struct Gif {
    pub(crate) media: MediaView,
    /// Its caption and the names of its chat and sender, folded the way
    /// a search is.
    words: String,
}

/// Every GIF there is, and which are favorites.
#[derive(Debug, Clone, Default)]
pub(crate) struct GifShelf {
    /// Newest first.
    gifs: Vec<Gif>,
    /// The ids of favorites' messages, the newest kept first.
    favorites: Vec<String>,
}

impl GifShelf {
    /// Reads the GIFs and favorites in the store at `path`, naming chats
    /// and senders by `names` for the search.
    ///
    /// Blocks on the store; run it off the UI thread.
    pub(crate) fn read(path: &Path, names: &HashMap<ChatId, PersonName>) -> Self {
        let read = MessageStore::open_reading(path)
            .and_then(|store| Ok((store.gifs()?, store.gif_favorites()?)));
        match read {
            Ok((messages, favorites)) => Self {
                gifs: messages
                    .iter()
                    .filter_map(|message| gif(message, names))
                    .collect(),
                favorites,
            },
            Err(error) => {
                tracing::warn!(%error, "could not read the GIFs");
                Self::default()
            }
        }
    }

    /// Whether the GIF of message `message_id` is a favorite.
    pub(crate) fn is_favorite(&self, message_id: &str) -> bool {
        self.favorites.iter().any(|favorite| favorite == message_id)
    }

    /// Keeps the GIF of message `message_id` among favorites, first, or
    /// takes it out.
    pub(crate) fn set_favorite(&mut self, message_id: &str, favorite: bool) {
        self.favorites.retain(|kept| kept != message_id);
        if favorite {
            self.favorites.insert(0, message_id.to_owned());
        }
    }

    /// The GIFs whose words hold `query`, favorites first.
    pub(crate) fn shown(&self, query: &str) -> Vec<&Gif> {
        let query = folded(query.trim());
        let matches = |gif: &&Gif| query.is_empty() || gif.words.contains(&query);
        let favorites = self.favorites.iter().filter_map(|id| {
            self.gifs
                .iter()
                .find(|gif| gif.media.fetch.message_id == *id)
        });
        let others = self
            .gifs
            .iter()
            .filter(|gif| !self.is_favorite(&gif.media.fetch.message_id));
        favorites.chain(others).filter(matches).collect()
    }
}

/// `message`'s GIF, as the tray offers it.
fn gif(message: &Message, names: &HashMap<ChatId, PersonName>) -> Option<Gif> {
    let media = media_view(message)?;
    let name = |address: &ChatId| {
        names
            .get(address)
            .map(|name| [name.saved.as_deref(), name.chosen.as_deref()])
    };
    let words = [message.text.as_deref(), message.author.as_deref()]
        .into_iter()
        .chain(name(&message.chat).into_iter().flatten())
        .chain(message.sender.as_ref().and_then(name).into_iter().flatten())
        .flatten()
        .collect::<Vec<_>>()
        .join(" ");
    Some(Gif {
        media,
        words: folded(&words),
    })
}

#[cfg(test)]
mod tests {
    use natizap_protocol::{ContentKind, Media};

    use super::*;
    use crate::testing::text_message;

    fn message(id: &str, caption: Option<&str>, chat: &str) -> Message {
        let mut message = text_message(id, 1, false, "");
        message.chat = ChatId::new(chat);
        message.kind = ContentKind::Video;
        message.text = caption.map(str::to_owned);
        message.media = Some(Media {
            gif: true,
            direct_path: format!("/v/{id}"),
            ..Media::default()
        });
        message
    }

    fn shelf() -> GifShelf {
        let names = HashMap::from([(
            ChatId::new("ana@s.whatsapp.net"),
            PersonName {
                saved: Some("Ana Souza".into()),
                chosen: None,
                business: None,
                username: None,
            },
        )]);
        let messages = [
            message("party", Some("Festa!"), "bob@s.whatsapp.net"),
            message("cat", None, "ana@s.whatsapp.net"),
            message("dog", Some("good boy"), "bob@s.whatsapp.net"),
        ];
        GifShelf {
            gifs: messages
                .iter()
                .filter_map(|message| gif(message, &names))
                .collect(),
            favorites: Vec::new(),
        }
    }

    fn ids(gifs: &[&Gif]) -> Vec<String> {
        gifs.iter()
            .map(|gif| gif.media.fetch.message_id.clone())
            .collect()
    }

    #[test]
    fn finds_gifs_by_caption_and_by_who_sent_them() {
        let shelf = shelf();
        assert_eq!(ids(&shelf.shown("")), ["party", "cat", "dog"]);
        assert_eq!(ids(&shelf.shown("festa")), ["party"]);
        assert_eq!(ids(&shelf.shown("souza")), ["cat"]);
        assert!(shelf.shown("nothing").is_empty());
    }

    #[test]
    fn lists_favorites_first_the_newest_kept_first() {
        let mut shelf = shelf();
        shelf.set_favorite("dog", true);
        shelf.set_favorite("cat", true);
        assert_eq!(ids(&shelf.shown("")), ["cat", "dog", "party"]);
        shelf.set_favorite("cat", false);
        assert_eq!(ids(&shelf.shown("")), ["dog", "party", "cat"]);
        assert!(shelf.is_favorite("dog") && !shelf.is_favorite("cat"));
    }
}
