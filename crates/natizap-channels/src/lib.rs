//! Channels: the ones the account follows, read as a feed of posts, reacted
//! to, followed by their link, muted and left.
//!
//! [`ChannelBook`] keeps the channels in `channels.db` and fetches their
//! posts through the protocol; [`ChannelsPane`] lists them in place of the
//! chat list and [`ChannelFeed`] shows the open one's posts.

mod album;
mod all_media;
mod book;
mod feed;
mod folder;
mod i18n;
mod media;
mod menu;
mod pane;
mod post_media;
mod settings;
mod store;
mod viewer;

pub use book::ChannelBook;
pub use feed::ChannelFeed;
pub use i18n::PT_BR;
pub use menu::{EditedPhotoSendRequested, PostForwardRequested};
pub use pane::ChannelsPane;
pub use settings::ChannelSettings;
pub use viewer::ChannelPlayRequested;
