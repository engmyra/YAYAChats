//! A channel album in the feed (fix461): the parent post and its
//! pictures folded into one card, as the phone shows them, instead
//! of a post per picture. The grouping key is the album mark
//! WhatsApp itself sends (see `ChannelAlbum`): pictures join only
//! the parent they name, never a neighbour that merely arrived at
//! about the same time.

use std::collections::HashMap;

use crate::store::Post;

/// One card in the feed: a single post, or an album's parent with
/// its pictures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeedItem {
    /// The post the card answers to: the album's parent when it is
    /// here (its reactions and time are the album's), else the
    /// first picture, else the post itself. An index into the
    /// posts the item was built from.
    pub(crate) head: usize,
    /// The album's pictures, in album order; the post itself for a
    /// single post, and empty for an album whose pictures are not
    /// in the page shown yet.
    pub(crate) members: Vec<usize>,
    /// Whether this card is an album, even with one picture of it
    /// here so far.
    pub(crate) album: bool,
}

impl FeedItem {
    /// The card's caption, shown once under the grid: the first
    /// picture carrying words, in album order, else the head's.
    pub(crate) fn caption(&self, posts: &[Post]) -> Option<String> {
        self.members
            .iter()
            .filter_map(|member| posts.get(*member))
            .find_map(|post| post.text.clone().filter(|text| !text.trim().is_empty()))
            .or_else(|| {
                posts
                    .get(self.head)
                    .and_then(|post| post.text.clone())
                    .filter(|text| !text.trim().is_empty())
            })
    }

    /// The card's reactions, shown once: the parent's, where
    /// WhatsApp counts them; without the parent in the page, the
    /// pictures' added together by emoji, most chosen first.
    pub(crate) fn reactions(&self, posts: &[Post]) -> Vec<(String, u64)> {
        let head = posts.get(self.head);
        if !self.album
            || head.is_some_and(|post| post.album.as_ref().is_some_and(|a| a.parent_post))
        {
            return head.map_or_else(Vec::new, |post| post.reactions.clone());
        }
        let mut merged: Vec<(String, u64)> = Vec::new();
        for member in &self.members {
            let Some(post) = posts.get(*member) else {
                continue;
            };
            for (emoji, count) in &post.reactions {
                match merged.iter_mut().find(|(shown, _)| shown == emoji) {
                    Some((_, total)) => *total += count,
                    None => merged.push((emoji.clone(), *count)),
                }
            }
        }
        merged.sort_by_key(|reaction| std::cmp::Reverse(reaction.1));
        merged
    }

    /// The account's own reaction on the card, from the head or
    /// the first picture carrying one.
    pub(crate) fn own_reaction(&self, posts: &[Post]) -> Option<String> {
        posts
            .get(self.head)
            .and_then(|post| post.own_reaction.clone())
            .or_else(|| {
                self.members
                    .iter()
                    .filter_map(|member| posts.get(*member))
                    .find_map(|post| post.own_reaction.clone())
            })
    }

    /// How many pictures the album holds: what the parent expects,
    /// or the pictures here, whichever is more (a page can hold
    /// only part of an album, and the parent can be in an earlier
    /// page than its pictures).
    pub(crate) fn total(&self, posts: &[Post]) -> usize {
        let expected = posts
            .get(self.head)
            .and_then(|post| post.album.as_ref())
            .and_then(|album| album.expected)
            .map_or(0, |count| count as usize);
        expected.max(self.members.len())
    }

    /// The post a copy or forward of the card sends: the first
    /// picture, never the parent, which carries no picture.
    pub(crate) fn representative<'a>(&self, posts: &'a [Post]) -> Option<&'a Post> {
        self.members
            .first()
            .and_then(|member| posts.get(*member))
            .or_else(|| posts.get(self.head))
    }
}

/// The `+N` over an album grid's fourth tile, when the album
/// holds more than the four tiles shown: the covered fourth
/// picture counts in the number, as on the phone -- 19 pictures
/// show four tiles and `+16`.
pub(crate) fn overlay(total: usize) -> Option<usize> {
    (total > 4).then(|| total - 3)
}

/// Folds `posts` (oldest first) into feed cards: an album's
/// pictures join their parent's card at the place the album first
/// appears, in album order; every other post is its own card.
pub(crate) fn items(posts: &[Post]) -> Vec<FeedItem> {
    let mut items: Vec<FeedItem> = Vec::new();
    let mut albums: HashMap<&str, usize> = HashMap::new();
    for (index, post) in posts.iter().enumerate() {
        let Some(album) = &post.album else {
            items.push(FeedItem {
                head: index,
                members: vec![index],
                album: false,
            });
            continue;
        };
        let place = *albums.entry(album.parent.as_str()).or_insert_with(|| {
            items.push(FeedItem {
                head: index,
                members: Vec::new(),
                album: true,
            });
            items.len() - 1
        });
        let item = &mut items[place];
        if album.parent_post {
            // The parent: the card answers to it, whenever in the
            // page it stands. Pictures join as members even with
            // no album index (fix465).
            item.head = index;
        } else {
            item.members.push(index);
        }
    }
    for item in &mut items {
        if !item.album {
            continue;
        }
        item.members.sort_by_key(|member| {
            let post = &posts[*member];
            (
                post.album.as_ref().and_then(|album| album.index).unwrap_or(i32::MAX),
                post.server_id,
            )
        });
        // No parent in the page: the first picture heads the card.
        if posts[item.head]
            .album
            .as_ref()
            .is_some_and(|album| !album.parent_post)
            && let Some(first) = item.members.first()
        {
            item.head = *first;
        }
    }
    items
}

#[cfg(test)]
mod tests {
    use natizap_protocol::{ChannelAlbum, ContentKind};

    use super::{items, overlay};
    use crate::store::Post;

    fn post(server_id: u64, album: Option<ChannelAlbum>, text: Option<&str>) -> Post {
        Post {
            server_id,
            sent_at: server_id as i64,
            kind: Some(ContentKind::Photo),
            text: text.map(str::to_owned),
            media: None,
            reactions: Vec::new(),
            own_reaction: None,
            edited: false,
            forwarding: None,
            album,
        }
    }

    fn parent(expected: u32) -> Option<ChannelAlbum> {
        Some(ChannelAlbum {
            parent: "ALBUM".into(),
            index: None,
            parent_post: true,
            expected: Some(expected),
        })
    }

    fn child(index: i32) -> Option<ChannelAlbum> {
        Some(ChannelAlbum {
            parent: "ALBUM".into(),
            index: Some(index),
            parent_post: false,
            expected: None,
        })
    }

    #[test]
    fn nineteen_pictures_fold_into_one_card_with_plus_sixteen() {
        let mut posts = vec![post(1, parent(19), None)];
        posts[0].reactions = vec![("❤️".into(), 40)];
        for index in 0..19 {
            posts.push(post(
                2 + index as u64,
                child(index),
                (index == 0).then_some("the caption"),
            ));
        }
        // A plain photo right after the album stays its own post:
        // time alone never groups.
        posts.push(post(99, None, None));

        let cards = items(&posts);
        assert_eq!(cards.len(), 2);
        assert_eq!(cards[0].members.len(), 19);
        assert_eq!(cards[0].total(&posts), 19);
        assert_eq!(overlay(cards[0].total(&posts)), Some(16));
        assert_eq!(cards[0].caption(&posts).as_deref(), Some("the caption"));
        assert_eq!(cards[0].reactions(&posts), [("❤️".to_owned(), 40)]);
        assert!(!cards[1].album);
    }

    #[test]
    fn pictures_with_no_index_are_members_not_parents() {
        // fix465, Boss live: real album pictures carry no
        // message index. Read as parents they left the card
        // with no members: "0 photos" and no caption.
        let unindexed = || {
            Some(ChannelAlbum {
                parent: "ALBUM".into(),
                index: None,
                parent_post: false,
                expected: None,
            })
        };
        let mut posts = vec![post(1, parent(3), None)];
        for server_id in 2..=4 {
            let caption = (server_id == 2).then_some("the caption");
            posts.push(post(server_id, unindexed(), caption));
        }
        let cards = items(&posts);
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].members.len(), 3);
        assert_eq!(cards[0].total(&posts), 3);
        assert_eq!(cards[0].caption(&posts).as_deref(), Some("the caption"));
        assert_eq!(posts[cards[0].head].server_id, 1);
    }

    #[test]
    fn pictures_without_the_parent_still_fold_by_parent_id() {
        // The parent is in an earlier page: the pictures group by
        // the id they name, in album order, not page order.
        let posts = vec![
            post(5, child(2), None),
            post(3, child(0), Some("words")),
            post(4, child(1), None),
        ];
        let cards = items(&posts);
        assert_eq!(cards.len(), 1);
        let order: Vec<u64> = cards[0]
            .members
            .iter()
            .map(|member| posts[*member].server_id)
            .collect();
        assert_eq!(order, [3, 4, 5]);
        assert_eq!(cards[0].head, 1, "the first picture heads it");
        assert_eq!(overlay(4), None);
        assert_eq!(overlay(5), Some(2));
    }
}
