//! What a right click on a channel post offers, as on a chat message:
//! react, forward, download, open, show in folder, save as, copy its
//! text or the channel's link. Whether the channel's media downloads
//! automatically is not here: that is the channel's own setting, on
//! its name in the list beside (see `pane`).

use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{ClipboardItem, Context, EventEmitter, Pixels, Point, Window, point, px};
use natizap_protocol::{ContentKind, Forward};
use natizap_ui::{Icon, Menu, Tr as _};

use crate::feed::{ChannelFeed, QUICK_REACTIONS};
use crate::media::{Then, file_name};
use crate::store::Post;

/// The post's words, when it has any worth copying or forwarding: a
/// blank caption is neither.
pub(crate) fn post_text(post: &Post) -> Option<String> {
    post.text.clone().filter(|text| !text.trim().is_empty())
}

/// Whether the post can be sent on to chats: a deleted post has
/// nothing to send, everything else forwards as a chat message does.
pub(crate) fn forwardable(post: &Post) -> bool {
    post.kind.is_some() || post_text(post).is_some()
}

/// Whether the post is a photo whose picture itself can be copied.
pub(crate) fn copyable_image(post: &Post) -> bool {
    post.kind == Some(ContentKind::Photo) && post.media.is_some()
}

/// The open post menu: which post, where it was clicked, and whether
/// its reactions fly out beside it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PostMenu {
    pub(crate) server_id: u64,
    pub(crate) at: Point<Pixels>,
    pub(crate) react_open: bool,
}

/// The user wants to forward a channel post: the app asks which chats
/// to send it to, through the same picker a chat message forwards by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostForwardRequested {
    /// What to send again, in order: a single post, or every
    /// picture of an album card (fix539), each with its
    /// downloaded file when it is here, so forwarded copies
    /// show at once.
    pub forwards: Vec<(Forward, Option<PathBuf>)>,
}

impl EventEmitter<PostForwardRequested> for ChannelFeed {}

/// The user edited a channel photo and chose Send or Forward on its
/// preview: a channel cannot be posted to from here, so the app asks
/// which chats to send the edited copy to, through the same picker a
/// forward uses. The copy is only on this computer, so it is
/// uploaded as a new photo, not forwarded from the post's copy on
/// WhatsApp's servers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditedPhotoSendRequested {
    /// The edited copy on this computer.
    pub file: PathBuf,
    /// The post's caption, offered in the picker to keep or change.
    pub caption: Option<String>,
    /// Forward was chosen, rather than Send: only the picker's
    /// heading differs.
    pub forward: bool,
}

impl EventEmitter<EditedPhotoSendRequested> for ChannelFeed {}

impl ChannelFeed {
    /// Opens the menu of post `server_id` at `position`.
    pub(crate) fn open_post_menu(
        &mut self,
        server_id: u64,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.menu = Some(PostMenu {
            server_id,
            at: position,
            react_open: false,
        });
        cx.notify();
    }

    /// Asks the app to forward post `server_id` to chats the user
    /// picks, as a chat message forwards. From an album card
    /// (`whole_album`) every picture in the grid goes in the
    /// one picker (fix539) -- forwarding the card used to send
    /// its first picture alone. From the viewer the one
    /// picture showing goes alone, as before.
    pub(crate) fn forward_post(
        &mut self,
        server_id: u64,
        whole_album: bool,
        cx: &mut Context<Self>,
    ) {
        let item = self.items.iter().find(|item| {
            self.shown
                .get(item.head)
                .is_some_and(|post| post.server_id == server_id)
        });
        let caption = item.and_then(|item| item.caption(&self.shown));
        // The album's pictures in album order, when the card
        // itself is being forwarded and its pictures are here.
        let members: Vec<&Post> = if whole_album {
            item.filter(|item| item.album)
                .map(|item| {
                    item.members
                        .iter()
                        .filter_map(|member| self.shown.get(*member))
                        .filter(|post| post.kind.is_some() && post.media.is_some())
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let posts: Vec<&Post> = if members.is_empty() {
            let post = match item {
                Some(item) => item.representative(&self.shown),
                None => self.shown.iter().find(|post| post.server_id == server_id),
            };
            match post.filter(|post| forwardable(post) || caption.is_some()) {
                Some(post) => vec![post],
                None => return,
            }
        } else {
            members
        };
        let single = posts.len() == 1;
        let mut forwards: Vec<(Forward, Option<PathBuf>)> = posts
            .iter()
            .map(|post| {
                (
                    Forward {
                        kind: post.kind.unwrap_or(ContentKind::Text),
                        // An album's caption stays on the picture
                        // carrying it; a single post takes the
                        // card's caption, as before.
                        text: if single {
                            caption.clone().or_else(|| post.text.clone())
                        } else {
                            post_text(post)
                        },
                        media: post.media.clone(),
                        extra: None,
                    },
                    self.book
                        .read(cx)
                        .file_of(post.server_id)
                        .map(|path| path.to_owned()),
                )
            })
            .collect();
        // A caption no picture carries (the parent's words)
        // rides on the last picture, where an album shows it.
        if !single
            && forwards.iter().all(|(forward, _)| forward.text.is_none())
            && let Some((last, _)) = forwards.last_mut()
        {
            last.text = caption;
        }
        cx.emit(PostForwardRequested { forwards });
    }

    /// Copies post `server_id`: its words when it has any, else a
    /// photo's picture, downloading that first when it is not here.
    /// The one copy the post's button makes; its menu offers the
    /// words and the picture apart when it has both.
    pub(crate) fn copy_post(&mut self, server_id: u64, cx: &mut Context<Self>) {
        // An album copies its caption, else its first picture
        // (fix461), not the parent post's nothing.
        let item = self.items.iter().find(|item| {
            self.shown
                .get(item.head)
                .is_some_and(|post| post.server_id == server_id)
        });
        let (post, caption) = match item {
            Some(item) => (
                item.representative(&self.shown),
                item.caption(&self.shown),
            ),
            None => (
                self.shown.iter().find(|post| post.server_id == server_id),
                None,
            ),
        };
        let Some(post) = post else {
            return;
        };
        if let Some(text) = caption.or_else(|| post_text(post)) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        } else if copyable_image(post) {
            let server_id = post.server_id;
            self.book
                .update(cx, |book, cx| book.download(server_id, Then::CopyImage, cx));
        }
    }

    /// Asks where to save post `server_id`'s downloaded file, then
    /// copies it there.
    pub(crate) fn save_media_as(&mut self, server_id: u64, cx: &mut Context<Self>) {
        let Some(post) = self.shown.iter().find(|post| post.server_id == server_id) else {
            return;
        };
        let Some(dir) = dirs::download_dir().or_else(dirs::home_dir) else {
            tracing::warn!("no folder to offer for saving channel media");
            return;
        };
        let picking = cx.prompt_for_new_path(&dir, Some(&file_name(post)));
        cx.spawn(async move |this, cx| {
            let dest = match picking.await {
                Ok(Ok(Some(dest))) => dest,
                Ok(Ok(None)) | Err(_) => return,
                Ok(Err(error)) => {
                    tracing::warn!(%error, "could not ask where to save channel media");
                    return;
                }
            };
            let _ = this.update(cx, |feed, cx| {
                feed.book.update(cx, |book, cx| {
                    book.download(server_id, Then::SaveAs(dest), cx);
                });
            });
        })
        .detach();
    }

    /// The open post menu, if any, its reactions flying out beside it
    /// while they show, flipping to the menu's left when the window
    /// has no room on the right, as a chat's submenus do.
    pub(crate) fn post_menu(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let open = self.menu?;
        let server_id = open.server_id;
        let post = self.shown.iter().find(|post| post.server_id == server_id)?;
        let (here, busy, link) = {
            let book = self.book.read(cx);
            (
                book.file_of(server_id).is_some(),
                book.downloading(server_id),
                book.open_channel()
                    .and_then(|channel| channel.invite.clone())
                    .map(|invite| format!("https://whatsapp.com/channel/{invite}")),
            )
        };
        let (has_media, text, own) = (
            post.media.is_some() && post.kind.is_some(),
            post_text(post),
            post.own_reaction.clone(),
        );
        let forwardable = forwardable(post);
        let image = copyable_image(post);
        let view = cx.weak_entity();
        let act = |then: Then| {
            let view = view.clone();
            move |_: &mut Window, cx: &mut gpui::App| {
                let _ = view.update(cx, |feed, cx| {
                    feed.menu = None;
                    feed.book
                        .update(cx, |book, cx| book.download(server_id, then.clone(), cx));
                });
            }
        };
        let mut menu = Menu::new()
            .on_dismiss({
                let view = view.clone();
                move |_, cx| {
                    let _ = view.update(cx, |feed, cx| {
                        feed.menu = None;
                        cx.notify();
                    });
                }
            })
            .submenu(Icon::Emoji, cx.tr("React"), open.react_open, {
                let view = view.clone();
                move |_, cx| {
                    let _ = view.update(cx, |feed, cx| {
                        if let Some(menu) = &mut feed.menu {
                            menu.react_open = true;
                        }
                        cx.notify();
                    });
                }
            });
        if forwardable {
            let view = view.clone();
            menu = menu.action(Icon::Forward, cx.tr("Forward"), move |_, cx| {
                let _ = view.update(cx, |feed, cx| {
                    feed.menu = None;
                    feed.forward_post(server_id, true, cx);
                });
            });
        }
        if has_media {
            menu = menu.separator();
            if !here && !busy {
                menu = menu.action(
                    Icon::Download,
                    cx.tr("Download to download folder"),
                    act(Then::Keep),
                );
            }
            menu = menu
                .action(Icon::PopOut, cx.tr("Open file"), act(Then::Open))
                .action(
                    Icon::Archive,
                    cx.tr("Show in folder"),
                    act(Then::ShowInFolder),
                );
            if here {
                let saving = view.clone();
                menu = menu.action(
                    Icon::Archive,
                    cx.tr("Save as… to a folder you pick"),
                    move |_, cx| {
                        let _ = saving.update(cx, |feed, cx| {
                            feed.menu = None;
                            feed.save_media_as(server_id, cx);
                        });
                    },
                );
            }
        }
        if text.is_some() || image || link.is_some() {
            menu = menu.separator();
        }
        if let Some(text) = text {
            let view = view.clone();
            menu = menu.action(Icon::Copy, cx.tr("Copy text"), move |_, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                let _ = view.update(cx, |feed, cx| {
                    feed.menu = None;
                    cx.notify();
                });
            });
        }
        if image {
            menu = menu.action(Icon::Copy, cx.tr("Copy image"), act(Then::CopyImage));
        }
        if let Some(link) = link {
            let view = view.clone();
            menu = menu.action(Icon::Link, cx.tr("Copy channel link"), move |_, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(link.clone()));
                let _ = view.update(cx, |feed, cx| {
                    feed.menu = None;
                    cx.notify();
                });
            });
        }
        if !open.react_open {
            return Some(menu.at(open.at).into_any_element());
        }
        // The reactions, the account's own ticked; picking it again
        // takes it back, as the chips under the post do.
        let mut flyout = Menu::new();
        for emoji in QUICK_REACTIONS {
            let view = view.clone();
            let label = if own.as_deref() == Some(emoji) {
                format!("✓ {emoji}")
            } else {
                emoji.to_owned()
            };
            flyout = flyout.action(Icon::Emoji, label, move |_, cx| {
                let _ = view.update(cx, |feed, cx| {
                    feed.menu = None;
                    feed.book
                        .update(cx, |book, cx| book.react(server_id, emoji, cx));
                });
            });
        }
        let room = window.viewport_size().width - px(8.0);
        let flipped =
            open.at.x + menu.estimated_width() + px(4.0) + flyout.estimated_width() > room;
        // Flyout hangs absolute beside the menu; anchor stays
        // at the click so the menu never jumps.
        let anchor = open.at;
        // Hiding the flyout once the pointer moves away from it and
        // its parent, only while this menu is still the one showing,
        // so a hide counting down cannot close a flyout opened since.
        let at = open.at;
        Some(
            menu.flyout(flyout, flipped, move |_, cx| {
                let _ = view.update(cx, |feed, cx| {
                    if let Some(menu) = &mut feed.menu
                        && menu.server_id == server_id
                        && menu.at == at
                        && menu.react_open
                    {
                        menu.react_open = false;
                        cx.notify();
                    }
                });
            })
            .at(anchor)
            .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use natizap_protocol::{ContentKind, Media};

    use super::{copyable_image, forwardable, post_text};
    use crate::store::Post;

    fn post(kind: Option<ContentKind>, text: Option<&str>, media: bool) -> Post {
        Post {
            server_id: 1,
            sent_at: 0,
            kind,
            text: text.map(str::to_owned),
            media: media.then(Media::default),
            reactions: Vec::new(),
            own_reaction: None,
            edited: false,
            forwarding: None,
            album: None,
        }
    }

    #[test]
    fn a_deleted_post_copies_and_forwards_nothing() {
        let deleted = post(None, None, false);
        assert_eq!(post_text(&deleted), None);
        assert!(!forwardable(&deleted));
        assert!(!copyable_image(&deleted));
    }

    #[test]
    fn words_and_a_photo_copy_and_forward() {
        let words = post(Some(ContentKind::Text), Some("hello"), false);
        assert_eq!(post_text(&words).as_deref(), Some("hello"));
        assert!(forwardable(&words));
        assert!(!copyable_image(&words));

        let photo = post(Some(ContentKind::Photo), Some("  "), true);
        assert_eq!(post_text(&photo), None);
        assert!(forwardable(&photo));
        assert!(copyable_image(&photo));
    }
}
