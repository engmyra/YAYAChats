//! Conversations: every message natizap has seen, the open chat's messages
//! and sending new ones.
//!
//! [`MessageLog`] stores history and live messages and keeps the open chat
//! current; [`ConversationView`] renders it with a composer and plays voice
//! notes inside their bubbles.

mod authors;
mod bubble;
mod call_bubble;
mod carousel;
mod day;
mod downloads_view;
mod emoji;
mod export;
mod fuel;
mod extra_view;
mod first_page;
mod gifs;
mod health;
mod hold;
mod i18n;
mod items;
mod keys;
mod library;
mod log;
mod manager;
mod map;
mod media;
mod media_browser;
mod media_view;
mod message;
mod office;
mod overview;
mod pdf;
mod photo_drafts;
mod poll;
mod poll_composer;
mod poll_view;
mod presence;
mod preview;
mod quote;
mod repeat;
mod rich_text;
mod round_video;
mod search_view;
mod selection;
mod send_preview;
mod settings_view;
mod storage;
mod storage_view;
mod store;
mod summary;
mod sync;
#[cfg(test)]
mod testing;
mod text_pill;
mod text_search;
mod thumbs;
mod topics;
mod view;
mod voice;
mod youtube;
mod voice_view;

pub use downloads_view::DownloadSettings;
pub use hold::ArchivedHold;
pub use i18n::PT_BR;
pub use keys::{FindInChat, hotkeys};
pub use log::{
    ChatDownloadRule, DownloadFolderChanged, FileSendRequested, ForwardRequested, MessageLog,
    MessageAccepted, MessageDeleted, MessageRecord, MessageSent, OpenChat, Pane, ReminderDue,
    SendFailed, StoredStatus,
    TaskRequested, TypingIndicatorsChanged, TypingLook,
};
/// Store fallback/notice banners for the store at `path`, for the
/// shell to show even with no chat open.
#[must_use]
pub fn store_banners(path: &std::path::Path) -> Vec<String> {
    health::banners(path)
}

/// Recent store-health notes for Copy diagnostics.
#[must_use]
pub fn store_notes(path: &std::path::Path) -> Vec<String> {
    health::recent_notes(path)
}

pub use overview::{ChatOverview, MediaTile, TileImage};
pub use topics::{
    Topic, TopicAlbumItem, TopicBook, TopicEntry, TopicItemForward, TopicMessageOpened,
    TopicPreviewOpened, TopicReminderSet,
    TopicSummaryShare,
    TopicsPane,
};
pub use search_view::{MessageSearch, NoteChatOpened, SearchHitOpened};
pub use settings_view::ChatSettings;
pub use storage_view::StorageSettings;
pub use view::{
    CallRequested, ChatClosed, ChatRequested, ContactsRequested, ConversationView, DocumentMedia,
    WhatsAppLinkRequested,
    DocumentTabClosed, DocumentTabRequested, DraftsChanged, DraggedPane, GroupInviteJoinRequested,
    HeaderNotes, HeaderTag, MaximizeToggled, MediaBrowserChanged, MuteRequested, PlanDismissed,
    PlanOffer, PlanTaken, PlayRequested, ProfileRequested, RecordingReturnRequested,
    ScheduledCallCalendarRequested, ScheduledCallJoinRequested, StickerFavoriteToggled, Tiling,
    VoiceBar,
};
