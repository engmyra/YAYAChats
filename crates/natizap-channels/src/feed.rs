//! The open channel: its posts, newest at the bottom as in a chat, each
//! with its picture, words, time and reactions, and its header with the
//! follower count and the mute and unfollow buttons.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use chrono::{Local, TimeZone as _};
use gpui::prelude::*;
use gpui::{
    Context, Entity, FontWeight, Image, ImageFormat, ListAlignment, ListState, MouseButton,
    SharedString, Window, div, list, px, rgb, svg,
};
use natizap_protocol::Forwarding;
use natizap_ui::theme::{ActiveTheme as _, DISPLAY_FONT, Theme};
use natizap_ui::{Button, ButtonSize, ButtonVariant, Icon, PhotoEdit, Tr as _, verified_seal};

use crate::album::{self, FeedItem};
use crate::book::ChannelBook;
use crate::menu::{copyable_image, forwardable, post_text};
use crate::pane::followers;
use crate::store::Post;

/// The reactions offered on every post, as on the phone.
pub(crate) const QUICK_REACTIONS: [&str; 6] = ["👍", "❤️", "😂", "😮", "😢", "🙏"];

/// The posts of the channel open in the `ChannelBook`.
pub struct ChannelFeed {
    pub(crate) book: Entity<ChannelBook>,
    /// The post menu open, if any.
    pub(crate) menu: Option<crate::menu::PostMenu>,
    list: ListState,
    /// Each post's picture, decoded once, by post.
    pub(crate) pictures: HashMap<u64, Arc<Image>>,
    /// The viewer over the channel's media, when open.
    pub(crate) viewer: Option<crate::viewer::Viewer>,
    /// A photo being edited over the window, from the viewer.
    pub(crate) editing_photo: Option<Entity<PhotoEdit>>,
    /// The posts the list was last laid out for, oldest first.
    pub(crate) shown: Vec<Post>,
    /// Those posts folded into cards (fix461): an album's
    /// pictures are one card, everything else its own.
    pub(crate) items: Vec<FeedItem>,
    /// Posts whose every reaction is shown, not just the first few.
    expanded: HashSet<u64>,
}

impl std::fmt::Debug for ChannelFeed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChannelFeed")
            .field("posts", &self.shown.len())
            .finish_non_exhaustive()
    }
}

impl ChannelFeed {
    /// Shows the channel open in `book`.
    pub fn new(book: Entity<ChannelBook>, cx: &mut Context<Self>) -> Self {
        cx.observe(&book, |feed, _, cx| {
            feed.follow(cx);
            feed.settle_viewer(cx);
            cx.notify();
        })
        .detach();
        let mut feed = Self {
            book,
            menu: None,
            list: ListState::new(0, ListAlignment::Bottom, px(400.0)),
            pictures: HashMap::new(),
            viewer: None,
            editing_photo: None,
            shown: Vec::new(),
            items: Vec::new(),
            expanded: HashSet::new(),
        };
        feed.follow(cx);
        feed
    }

    /// Lays the list out again when the posts changed.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let mut posts = self.book.read(cx).posts().to_vec();
        posts.reverse();
        if posts == self.shown {
            return;
        }
        for post in &posts {
            if let Some(bytes) = post
                .media
                .as_ref()
                .and_then(|media| media.thumbnail.as_ref())
            {
                self.pictures.entry(post.server_id).or_insert_with(|| {
                    Arc::new(Image::from_bytes(ImageFormat::Jpeg, bytes.clone()))
                });
            }
        }
        // Cards, not posts: an album's pictures are one card
        // (fix461), so the list counts cards.
        let items = album::items(&posts);
        let head_id = |posts: &[Post], at: Option<&FeedItem>| {
            at.and_then(|item| posts.get(item.head))
                .map(|post| post.server_id)
        };
        let grew_at_end =
            head_id(&self.shown, self.items.last()) != head_id(&posts, items.last());
        let same_start =
            head_id(&self.shown, self.items.first()) == head_id(&posts, items.first());
        if same_start && !grew_at_end && self.items.len() == items.len() {
            // Only counts changed: keep the place and every height.
            self.list.splice(0..items.len(), items.len());
        } else {
            let top = self.list.logical_scroll_top();
            let earlier = items.len().saturating_sub(self.items.len());
            self.list.reset(items.len());
            // Earlier posts arrived above: the card at the top stays put.
            if !self.items.is_empty() && !grew_at_end {
                self.list.scroll_to(gpui::ListOffset {
                    item_ix: top.item_ix + earlier,
                    offset_in_item: top.offset_in_item,
                });
            }
        }
        self.shown = posts;
        self.items = items;
    }

    fn post(&self, index: usize, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = *cx.theme();
        let Some(item) = self.items.get(index) else {
            return div().into_any_element();
        };
        let Some(post) = self.shown.get(item.head) else {
            return div().into_any_element();
        };
        let server_id = post.server_id;
        let picture = self.pictures.get(&server_id).cloned();
        // An album's parent carries no words of its own and is
        // not a deleted post (fix461): its card is the grid.
        let label = if item.album {
            None
        } else {
            match (&post.text, post.kind, &post.media) {
                (_, None, _) => Some(cx.tr("This post was deleted")),
                (None, Some(kind), None) => Some(cx.tr(kind.label())),
                _ => None,
            }
        };
        let tile = if item.album {
            let members: Vec<&Post> = item
                .members
                .iter()
                .filter_map(|member| self.shown.get(*member))
                .collect();
            Some(crate::post_media::album_tile(
                &self.book,
                &members,
                item.total(&self.shown),
                &self.pictures,
                theme,
                cx,
            ))
        } else {
            post.media
                .as_ref()
                .map(|_| crate::post_media::tile(&self.book, post, picture.clone(), theme, cx))
        };
        // A media post's card fills the feed column, as in a social
        // feed, its picture full-width inside it and the caption and
        // reactions below.
        let picture = item.album || crate::post_media::picture_ratio(post).is_some();
        // Caption, reactions and forwarding once for the whole
        // album (fix461), however many pictures it holds.
        let caption = item.caption(&self.shown);
        let card_reactions = item.reactions(&self.shown);
        let own_reaction = item.own_reaction(&self.shown);
        let forwarding = if item.album {
            item.members
                .iter()
                .filter_map(|member| self.shown.get(*member))
                .find_map(|member| member.forwarding)
                .or(post.forwarding)
        } else {
            post.forwarding
        };
        let edited_any = post.edited
            || item
                .members
                .iter()
                .filter_map(|member| self.shown.get(*member))
                .any(|member| member.edited);
        let time = Local
            .timestamp_opt(post.sent_at, 0)
            .single()
            .map_or_else(String::new, |moment| moment.format("%H:%M").to_string());
        let edited = edited_any.then(|| cx.tr("Edited"));
        let card = div()
            .id(("post", server_id))
            .group("post")
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |feed, event: &gpui::MouseDownEvent, _, cx| {
                    feed.open_post_menu(server_id, event.position, cx);
                }),
            )
            .relative()
            .w_full()
            .max_w(px(640.0))
            .flex()
            .flex_col()
            .rounded_xl()
            .bg(rgb(theme.raised))
            .map(|card| theme.glass_low(card))
            .map(|card| {
                if picture {
                    // The picture fills the card to a 4px rim; the
                    // caption and reactions below pad themselves.
                    card.p_1().gap_1()
                } else {
                    card.px_3().py_2().gap_1p5()
                }
            })
            .children(forwarding.map(|forwarding| {
                div().flex().when(picture, |row| row.px_2().pt_1()).child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .rounded_full()
                        .bg(rgb(theme.pane))
                        .px(px(8.0))
                        .py(px(2.0))
                        .text_size(px(12.0))
                        .italic()
                        .text_color(rgb(theme.muted))
                        .child(
                            svg()
                                .path(Icon::Forward.path())
                                .size(px(14.0))
                                .text_color(rgb(theme.muted)),
                        )
                        .child(cx.tr(match forwarding {
                            Forwarding::Once => "Forwarded",
                            Forwarding::Often => "Forwarded many times",
                        })),
                )
            }))
            .children(tile)
            .children(label.map(|label| {
                div()
                    .italic()
                    .text_size(px(13.0))
                    .text_color(rgb(theme.muted))
                    .child(label)
            }))
            .children(caption.map(|text| {
                div()
                    .text_size(px(14.5))
                    .line_height(px(21.0))
                    .when(picture, |caption| caption.px_2().pt_1())
                    .child(text)
            }))
            .when(!card_reactions.is_empty(), |card| {
                card.child(div().when(picture, |row| row.px_2()).child(reactions(
                    server_id,
                    &card_reactions,
                    own_reaction.clone(),
                    self.expanded.contains(&server_id),
                    theme,
                    cx,
                )))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(11.5))
                    .text_color(rgb(theme.muted))
                    .when(picture, |row| row.px_2().pb_1())
                    .children(edited)
                    .child(div().flex_1())
                    .child(time)
                    .child(post_actions(item, &self.shown, cx)),
            )
            .child(quick_reactions(server_id, own_reaction, theme, cx));
        div()
            .w_full()
            .px_4()
            .py_1()
            .flex()
            .justify_center()
            .child(card)
            .into_any_element()
    }

    fn header(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let theme = *cx.theme();
        let channel = self.book.read(cx).open_channel()?.clone();
        let (muting, leaving) = (channel.id.clone(), channel.id.clone());
        let muted = channel.muted;
        Some(
            div()
                .flex_none()
                .h(px(64.0))
                .px_5()
                .flex()
                .items_center()
                .gap_3()
                .bg(rgb(theme.panel))
                .border_b_1()
                .border_color(rgb(theme.line))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .truncate()
                                        .font_family(DISPLAY_FONT)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_size(px(16.0))
                                        .child(channel.name.clone()),
                                )
                                .when(channel.verified, |name| {
                                    name.child(verified_seal(16.0, theme))
                                }),
                        )
                        .children(followers(channel.followers, cx).map(|followers| {
                            div()
                                .truncate()
                                .text_size(px(12.5))
                                .text_color(rgb(theme.muted))
                                .child(followers)
                        })),
                )
                .child(
                    Button::new("channel-mute")
                        .icon(Icon::Muted)
                        .variant(ButtonVariant::Ghost)
                        .round()
                        .selected(muted)
                        .tooltip(cx.tr(if muted {
                            "Unmute updates"
                        } else {
                            "Mute updates"
                        }))
                        .on_click(cx.listener(move |feed, _, _, cx| {
                            feed.book
                                .update(cx, |book, cx| book.set_muted(&muting, !muted, cx));
                        })),
                )
                .child(
                    Button::new("channel-unfollow")
                        .label(cx.tr("Unfollow"))
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Secondary)
                        .on_click(cx.listener(move |feed, _, _, cx| {
                            feed.book.update(cx, |book, cx| book.unfollow(&leaving, cx));
                        })),
                ),
        )
    }
}

/// Copy and forward, on every post that has something to copy or
/// send on: the same actions its right-click menu offers, without
/// having to know the menu is there. Forward goes through the chats'
/// picker, as the menu's does.
fn post_actions(
    item: &FeedItem,
    posts: &[Post],
    cx: &mut Context<ChannelFeed>,
) -> impl IntoElement + use<> {
    // The card answers to its head (an album's parent). Copy
    // takes its first picture and caption; Forward sends the
    // whole album (fix539).
    let Some(head) = posts.get(item.head) else {
        return div();
    };
    let server_id = head.server_id;
    let post = item.representative(posts).unwrap_or(head);
    let copy = if item.caption(posts).is_some() || post_text(post).is_some() {
        Some(cx.tr("Copy text"))
    } else if copyable_image(post) {
        Some(cx.tr("Copy image"))
    } else {
        None
    };
    div()
        .flex()
        .items_center()
        .gap_0p5()
        .children(copy.map(|tooltip| {
            Button::new(SharedString::from(format!("post-copy-{server_id}")))
                .icon(Icon::Copy)
                .variant(ButtonVariant::Ghost)
                .size(ButtonSize::Small)
                .round()
                .tooltip(tooltip)
                .on_click(cx.listener(move |feed, _, _, cx| {
                    feed.copy_post(server_id, cx);
                }))
        }))
        .when(forwardable(post), |row| {
            row.child(
                Button::new(SharedString::from(format!("post-forward-{server_id}")))
                    .icon(Icon::Forward)
                    .label(cx.tr("Forward"))
                    .variant(ButtonVariant::Secondary)
                    .size(ButtonSize::Small)
                    .tooltip(cx.tr("Forward"))
                    .on_click(cx.listener(move |feed, _, _, cx| {
                        feed.forward_post(server_id, true, cx);
                    })),
            )
        })
}

/// How many counted reactions show before the rest fold behind a
/// `+N` chip: a popular post can carry dozens, and a long side-by-side
/// row of them crowds the post out.
const SHOWN_REACTIONS: usize = 3;

/// The counted reactions, compact: the leading emojis stacked over one
/// another with the total, then a few counted chips, wrapping inside a
/// capped width. Clicking a chip chooses it, or takes it back when it
/// is already the account's.
fn reactions(
    server_id: u64,
    counted: &[(String, u64)],
    own: Option<String>,
    expanded: bool,
    theme: Theme,
    cx: &mut Context<ChannelFeed>,
) -> impl IntoElement + use<> {
    let total: u64 = counted.iter().map(|(_, count)| count).sum();
    let shown = if expanded {
        counted.len()
    } else {
        counted.len().min(SHOWN_REACTIONS)
    };
    let folded = counted.len() - shown;
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_1p5()
        .max_w(px(340.0))
        .child(
            div()
                .flex()
                .items_center()
                .pl_1()
                .pr_2()
                .py_0p5()
                .rounded_full()
                .bg(rgb(theme.pane))
                .border_1()
                .border_color(rgb(theme.line))
                .children(
                    counted
                        .iter()
                        .take(5)
                        .enumerate()
                        .map(|(place, (emoji, _))| {
                            div()
                                .size(px(20.0))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .bg(rgb(theme.raised))
                                .border_1()
                                .border_color(rgb(theme.line))
                                .text_size(px(12.0))
                                .when(place > 0, |disc| disc.ml(px(-6.0)))
                                .child(emoji.clone())
                        }),
                )
                .child(
                    div()
                        .ml_1p5()
                        .text_size(px(12.5))
                        .text_color(rgb(theme.muted))
                        .child(count(total)),
                ),
        )
        .children(
            counted
                .iter()
                .take(shown)
                .enumerate()
                .map(|(index, (emoji, amount))| {
                    let chosen = emoji.clone();
                    let mine = own.as_deref() == Some(emoji.as_str());
                    div()
                        .id(SharedString::from(format!("reaction-{server_id}-{index}")))
                        .px_1p5()
                        .py_0p5()
                        .flex()
                        .items_center()
                        .gap_1()
                        .rounded_full()
                        .when(mine, |chip| chip.bg(theme.selection))
                        .when(!mine, |chip| chip.bg(rgb(theme.pane)))
                        .border_1()
                        .border_color(rgb(if mine { theme.accent } else { theme.line }))
                        .text_size(px(12.5))
                        .cursor_pointer()
                        .hover(|chip| chip.border_color(rgb(theme.accent)))
                        .on_click(cx.listener(move |feed, _, _, cx| {
                            feed.book
                                .update(cx, |book, cx| book.react(server_id, &chosen, cx));
                        }))
                        .child(emoji.clone())
                        .child(div().text_color(rgb(theme.muted)).child(count(*amount)))
                }),
        )
        .when(counted.len() > SHOWN_REACTIONS, |row| {
            row.child(
                div()
                    .id(("reactions-more", server_id))
                    .px_1p5()
                    .py_0p5()
                    .rounded_full()
                    .bg(rgb(theme.pane))
                    .border_1()
                    .border_color(rgb(theme.line))
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .cursor_pointer()
                    .hover(|chip| chip.border_color(rgb(theme.accent)))
                    .on_click(cx.listener(move |feed, _, _, cx| {
                        if !feed.expanded.remove(&server_id) {
                            feed.expanded.insert(server_id);
                        }
                        // Heights change: lay the list out again.
                        feed.shown.clear();
                        feed.follow(cx);
                        cx.notify();
                    }))
                    .child(if expanded {
                        "−".to_owned()
                    } else {
                        format!("+{folded}")
                    }),
            )
        })
}

/// A reaction count as a person reads it: `999`, `1.2K`, `3.4M`.
fn count(amount: u64) -> String {
    match amount {
        0..=999 => amount.to_string(),
        1_000..=999_999 => format!("{:.1}K", amount as f64 / 1_000.0),
        _ => format!("{:.1}M", amount as f64 / 1_000_000.0),
    }
}

/// The reactions to choose from, floating over the post's top corner
/// while the pointer is over it, clear of a picture's download disc;
/// the account's own is ringed. Floating, it reserves no row of its
/// own under every post.
fn quick_reactions(
    server_id: u64,
    own: Option<String>,
    theme: Theme,
    cx: &mut Context<ChannelFeed>,
) -> impl IntoElement + use<> {
    div()
        .absolute()
        .top_2()
        .right(px(44.0))
        .flex()
        .gap_0p5()
        .p_0p5()
        .rounded_full()
        .bg(rgb(theme.panel))
        .map(|pill| theme.glass(pill))
        .invisible()
        .group_hover("post", Styled::visible)
        .children(QUICK_REACTIONS.iter().map(|&emoji| {
            let mine = own.as_deref() == Some(emoji);
            div()
                .id(SharedString::from(format!("react-{server_id}-{emoji}")))
                .size(px(28.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_1()
                .border_color(rgb(if mine { theme.accent } else { theme.line }))
                .when(mine, |button| button.bg(theme.selection))
                .cursor_pointer()
                .hover(|button| button.bg(theme.hover))
                .on_click(cx.listener(move |feed, _, _, cx| {
                    feed.book
                        .update(cx, |book, cx| book.react(server_id, emoji, cx));
                }))
                .child(emoji)
        }))
}

impl Render for ChannelFeed {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let (fetching, reached_start) = {
            let book = self.book.read(cx);
            (book.fetching(), book.reached_start())
        };
        let header = self.header(cx);
        let earlier = (!reached_start && !self.shown.is_empty()).then(|| {
            div().flex().justify_center().py_2().child(
                Button::new("channel-earlier")
                    .label(cx.tr(if fetching {
                        "Loading…"
                    } else {
                        "Earlier posts"
                    }))
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Ghost)
                    .on_click(cx.listener(|feed, _, _, cx| {
                        feed.book.update(cx, ChannelBook::fetch_earlier);
                    })),
            )
        });
        let posts = list(
            self.list.clone(),
            cx.processor(|feed, index, _, cx| feed.post(index, cx)),
        )
        .size_full();
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(rgb(theme.pane))
            .text_color(rgb(theme.text))
            .children(header)
            .children(self.media_bar(cx))
            .children(earlier)
            .child(div().flex_1().min_h_0().py_2().child(posts))
            .children(self.post_menu(window, cx))
            // Editing hides the viewer (its state kept, back on close)
            // so it cannot paint over the editor or steal its keyboard.
            .children(if self.editing_photo.is_none() {
                self.viewer_view(window, cx)
            } else {
                None
            })
            .children(self.photo_editor_view(window, cx))
            .when(self.shown.is_empty() && fetching, |feed| {
                feed.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(rgb(theme.muted))
                        .child(cx.tr("Loading…")),
                )
            })
    }
}
