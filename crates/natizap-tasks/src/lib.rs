//! Tasks: work to do, made by hand or from a message, with who it is
//! for, when it is due, how much it matters, a checklist inside it and
//! a reminder when its time comes. Kept per account in `tasks.db`;
//! [`TasksPane`] shows them in place of the chat list.

mod book;
mod i18n;
mod pane;
mod store;

pub use book::{ChecklistItem, NewTask, Priority, Status, Task, TaskBook, TaskDue, unix_now};
pub use i18n::PT_BR;
pub use pane::{TaskChatRequested, TaskSelected, TasksPane};
