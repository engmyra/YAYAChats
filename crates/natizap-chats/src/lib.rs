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
mod lid_asks;
mod list;
mod picker;
mod store;
mod switcher;
mod sync;
mod typing;
mod view;

pub use book::Mute;
pub use crm::{CrmEntry, CrmHit, CrmTag, FollowUp, FollowUpDue};
pub use i18n::PT_BR;
pub use keys::{GO_TO_CHAT, NEW_CHAT, hotkeys};
pub use label_settings::LabelSettings;
pub use lid_asks::{
    LID_ASK_CAP, LID_ASK_MIN_GAP_SECS, LID_ASK_RETRY_SECS, lid_ask_is_due, lid_ask_now,
    lid_asks_due, lid_asks_record,
};
pub use list::{ChatList, ChatRow};
pub use picker::{ChatPicker, ChatsPicked, PickerDismissed};
pub use switcher::{
    ChatSwitcher, NewChat, NewGroupRequested, PersonChosen, SwitchChat, WhatsAppLinkChosen,
};
pub use view::{
    AllMediaRequested, BubbleChatToggled, ChatAt, ChatForgotten, ChatHit, ChatHovered,
    ChatListView, ChatOpenedBeside, ChatOpenedInTab, ChatOpenedInWindow, ChatSelected,
    ChatSoundToggled, ChatStep, ChatTone, ChatToneChosen, ChatToneFileChosen, ContactAddRequested,
    DraggedChat, EarlierRequested, FilesDroppedOnChat, HideChatsRequested, HitChatsChanged,
    LetThroughToggled, LockPasswordRequested, LockedChatRequested, NewChatRequested, NextChat,
    NextUnreadChat, PreviewHiddenToggled, PreviousChat, QueryChanged, RecoverRequested,
    RecoverEntireRequested, SyncTodayRequested,
    SearchChatOpened, StatusRequested,
};
