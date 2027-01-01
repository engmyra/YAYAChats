//! Backups of natizap's local data: WhatsApp sends a linked device its
//! history once, so what is lost here cannot be synced again.
//!
//! [`Backups`] writes two backups — the whole data folder (full) and
//! the settings alone (light), each its own file and schedule — sealed
//! with a key only the user
//! keeps or with a password, into a folder they choose or the app's own
//! folder in their Google Drive or OneDrive, by a schedule or when
//! asked, and restores one; [`BackupSettings`] is its page in the
//! settings, also reachable from the pairing screen before linking, so
//! a restore can come first. A restore
//! is unpacked while natizap runs and put in place by [`finish_restore`]
//! when it starts again, before any store opens. The page also exports
//! the settings alone as one plain zip (no login keys, no app-lock
//! password) and imports one back the same staged way.

// Depending on natizap-sqlcipher puts sqlcipher.lib on the link search
// path for rusqlite (fix593); there is no Rust API to call.
use natizap_sqlcipher as _;

mod archive;
mod cloud;
mod i18n;
mod keeper;
mod key;
mod paths;
mod preferences;
mod settings;
mod settings_zip;
mod zipfile;

use std::path::{Path, PathBuf};

pub use i18n::PT_BR;
pub use keeper::{BackupBanner, Backups, CloudSignedIn, FullBackupDone};
pub use settings::{BackupSettings, MediaFolderPicked, RestoreSkipped};

/// Puts a restore unpacked before natizap last ended in place of the data
/// in `data_dir`; the link to the phone stays. Call it before any store
/// opens. Returns whether there was one.
///
/// # Errors
///
/// When the restore cannot be read or moved into place; the data then
/// stays as far as it was replaced.
pub fn finish_restore(data_dir: &Path) -> Result<bool, BackupError> {
    archive::finish(data_dir)
}

pub use archive::RestoreProgress;

/// Whether a staged restore waits to be put in place at startup, so
/// the start can show its progress instead of a silent wait.
#[must_use]
pub fn restore_pending(data_dir: &Path) -> bool {
    archive::restore_pending(data_dir)
}

/// [`finish_restore`], reporting files and bytes placed as it goes.
///
/// # Errors
///
/// As [`finish_restore`].
pub fn finish_restore_reporting(
    data_dir: &Path,
    progress: &(dyn Fn(RestoreProgress) + Sync),
) -> Result<bool, BackupError> {
    archive::finish_reporting(data_dir, progress)
}

/// The default media folder restored and downloaded media goes to
/// when no other folder is picked: `YAYAChats` in Downloads.
pub fn default_media_folder() -> Option<PathBuf> {
    archive::default_download_root()
}

/// Points every stored file path in the databases under `data_dir`
/// that starts with the folder `from` at `data_dir` instead: the
/// data folder itself was renamed (`natizap` to `YAYAChats`), and
/// the media paths the stores recorded name the old one. Call it
/// before any store opens. Rewriting paths already pointing at
/// `data_dir` changes nothing, so running it again is harmless.
///
/// # Errors
///
/// When a database cannot be opened or changed.
pub fn point_stored_paths(data_dir: &Path, from: &Path) -> Result<(), BackupError> {
    fn walk(dir: &Path, from: &Path, to: &Path) -> Result<(), BackupError> {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Ok(());
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, from, to)?;
            } else if path.extension().is_some_and(|kind| kind == "db") {
                paths::moved(&path, from, to)?;
            }
        }
        Ok(())
    }
    walk(data_dir, from, data_dir)
}

/// What can go wrong backing up or restoring.
#[derive(Debug, thiserror::Error)]
pub enum BackupError {
    /// A file could not be read or written.
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    /// A database could not be copied or changed.
    #[error("{path}: {source}")]
    Database {
        path: PathBuf,
        source: rusqlite::Error,
    },
    /// The backup could not be sealed.
    #[error("could not seal the backup: {0}")]
    Seal(String),
    /// What was typed is not a backup key.
    #[error("that is not a backup key")]
    BadKey,
    /// The key or password does not open this backup.
    #[error("this key or password does not open this backup")]
    WrongKey,
    /// The cloud account refused, or could not be reached.
    #[error("{0}")]
    Cloud(String),
    /// The file is not a natizap backup, or one from a newer version.
    #[error("this is not a YAYAChats backup this version can read")]
    NotABackup,
    /// Stale restore staging could not be cleared or moved aside.
    #[error(
        "an earlier restore left {0} behind and it could not be cleared; \
         close YAYAChats, delete that folder, and restore again"
    )]
    StagingBusy(PathBuf),
    /// The backup opened but its content is cut short or corrupt.
    #[error("the backup is damaged")]
    Damaged,
}

impl BackupError {
    pub(crate) fn io(path: &Path, source: std::io::Error) -> Self {
        Self::Io {
            path: path.to_owned(),
            source,
        }
    }

    pub(crate) fn database(path: &Path, source: rusqlite::Error) -> Self {
        Self::Database {
            path: path.to_owned(),
            source,
        }
    }
}
