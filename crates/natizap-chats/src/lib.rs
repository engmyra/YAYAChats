//! The chat list: every conversation, ordered like on the phone, with unread
//! counts, pins, mutes and the archive.
//!
//! [`ChatList`] keeps the chats in sync with WhatsApp and cached on disk;
//! [`ChatListView`] renders them.

mod actions;
mod book;
mod crm;
mod filters;
mod follow_ups;
mod i18n;
mod keys;
mod label_settings;
mod label_sync;
mod labels;
mod list;
mod picker;
mod store;
mod switcher;
mod sync;
mod typing;
mod view;

pub use book::Mute;
pub use crm::{CrmEntry, CrmTag, FollowUp, FollowUpDue};
pub use i18n::PT_BR;
pub use keys::{GO_TO_CHAT, NEW_CHAT, hotkeys};
pub use label_settings::LabelSettings;
pub use list::{ChatList, ChatRow};
pub use picker::{ChatPicker, ChatsPicked, PickerDismissed};
pub use switcher::{ChatSwitcher, NewChat, NewGroupRequested, PersonChosen, SwitchChat};
pub use view::{
    AllMediaRequested, BubbleChatToggled, ChatAt, ChatForgotten, ChatHit, ChatHovered,
    ChatListView, ChatOpenedBeside, ChatOpenedInTab, ChatOpenedInWindow, ChatSelected,
    ChatSoundToggled, ChatStep, ChatTone, ChatToneChosen, ContactAddRequested, DraggedChat,
    EarlierRequested, FilesDroppedOnChat, HideChatsRequested, HitChatsChanged, LetThroughToggled,
    LockPasswordRequested, LockedChatRequested, NewChatRequested, NextChat, NextUnreadChat,
    PreviewHiddenToggled, PreviousChat, QueryChanged, RecoverRequested, SearchChatOpened,
    StatusRequested,
};
