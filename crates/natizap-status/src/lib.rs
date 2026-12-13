//! Status updates: everyone's posts of the last day, seen and unseen, the
//! viewer that plays them, replying to them, and posting your own.

mod book;
mod compose;
mod gallery;
mod i18n;
mod pane;
mod post;
mod read;
mod saver;
mod settings;
mod store;
mod viewer;

pub use book::{PostError, StatusBook};
pub use compose::{ComposerClosed, StatusComposer};
pub use i18n::PT_BR;
pub use pane::{PostRequested, SavedPlayRequested, StatusOpened, StatusPane};
pub use post::{Post, Poster};
pub use saver::SavedStatus;
pub use settings::StatusSettings;
pub use store::Viewer;
pub use viewer::{ReplyBody, StatusClosed, StatusPlayRequested, StatusReply, StatusViewer};
