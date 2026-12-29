//! The calendar: plans agreed in chats, read on this computer by rules
//! and offered for the calendar, events linked to the people they are
//! with, and what is coming up with each person.
//!
//! [`Calendar`] hears every message through the protocol and keeps the
//! events in `calendar.db`; [`CalendarPane`] shows them in place of the
//! chat list.

mod calendar;
mod detect;
mod i18n;
mod pane;
mod store;
mod when;
mod words;

pub use calendar::{Calendar, ScheduledCallDue};
pub use detect::Suggestion;
pub use i18n::PT_BR;
pub use pane::{CalendarChatRequested, CalendarPane};
pub use store::{CallInvite, Event, NewEvent};
pub use when::When;
