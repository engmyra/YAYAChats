//! People and businesses: the profile panel that opens from a
//! conversation's header, and your own profile.
//!
//! [`ProfilePanel`] shows a chat's full-size picture, name, number and about
//! line, and a business's public details, fetched when it opens; a
//! group's runs the group for an admin.
//! [`OwnProfile`] shows yours and changes your name, about and picture.

mod add_contact;
mod business_view;
mod crm;
mod encryption;
mod group_admin;
mod group_tools;
mod groups_in_common;
mod hours;
mod i18n;
mod members;
mod own;
mod panel;
mod sections;
mod upcoming;

pub use add_contact::ContactSaveRequested;
pub use crm::{ContactNotes, ContactNotesChanged, ContactNotesExportRequested, ContactTag};
pub use group_admin::{
    GroupLinkForwardRequested, GroupRenamed, HistoryShareRequested, InviteLinkSendRequested,
    MembersAddRequested,
};
pub use groups_in_common::GroupsInCommon;
pub use i18n::PT_BR;
pub use members::PersonOpened;
pub use own::{OwnProfile, OwnProfileAddAccount, OwnProfileClosed, OwnProfileLogOut};
pub use panel::{BusinessNamed, ChatWanted, ProfileClosed, ProfilePanel};
pub use sections::{
    BubbleToggled, ChatSettings, ChatSummary, DisappearingChosen, FavouriteToggled, MediaRequested,
    MuteToggled, StarredRequested, Tile, TileOpened,
};
pub use upcoming::Upcoming;
