//! Several WhatsApp accounts in one natizap, all connected at once.
//!
//! Each account keeps its data in a folder of its own ([`accounts`],
//! [`add_account`], [`forget_account`], [`mark_logged_out`]); the binary builds every account's
//! features and keeps them running. [`AccountBook`] is what the window
//! shows of them and where the user asks to switch, add or remove one,
//! and [`AccountSettings`] is its page in the settings.

mod book;
mod dirs;
mod i18n;
mod logout;
mod settings;

use std::path::PathBuf;

pub use book::{AccountAsked, AccountBook, AccountCard};
pub use dirs::{AccountDir, AccountId, Known, accounts, add_account, forget_account};
pub use i18n::PT_BR;
pub use logout::{
    LogOutChoice, clear_logged_out, delete_downloads_now, clean_temp_previews, delete_logged_out_now, mark_logged_out,
};
pub use settings::AccountSettings;

/// What can go wrong with an account's folder.
#[derive(Debug, thiserror::Error)]
pub enum AccountError {
    /// The folder could not be made or marked.
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    /// The first account's folder is natizap's own and stays.
    #[error("the first account cannot be removed")]
    First,
}
