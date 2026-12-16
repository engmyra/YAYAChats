//! Where each account keeps its data: the first in natizap's data folder
//! itself, as before there were several, and each other one in a folder
//! of its own under `accounts/`.

use std::fs;
use std::path::{Path, PathBuf};

use crate::AccountError;
use crate::logout::{LOGGED_OUT, delete_logged_out};

/// The folder holding the accounts added after the first.
const ACCOUNTS: &str = "accounts";
/// What an account was last known as, so it is named before it connects.
const KNOWN: &str = "account.conf";
/// Left in an account's folder when it is removed: its stores are open
/// until natizap ends, so the folder goes at the next start.
const FORGOTTEN: &str = "forgotten";

/// Which account, by the order it was added; the first is 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AccountId(u32);

impl AccountId {
    /// The account natizap was first linked to, kept in the data folder.
    pub const FIRST: Self = Self(1);

    /// Its number, as the user counts accounts.
    #[must_use]
    pub fn number(self) -> u32 {
        self.0
    }
}

/// One account's data folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountDir {
    /// The account.
    pub id: AccountId,
    /// Where its stores and settings live.
    pub path: PathBuf,
}

/// What an account was last known as.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Known {
    /// The name people see.
    pub name: Option<String>,
    /// Its phone number, written as its country does.
    pub phone: Option<String>,
}

impl AccountDir {
    /// What the account was known as when last connected.
    #[must_use]
    pub fn known(&self) -> Known {
        let text = fs::read_to_string(self.path.join(KNOWN)).unwrap_or_default();
        let field = |key: &str| {
            text.lines()
                .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
                .map(str::to_owned)
                .filter(|value| !value.is_empty())
        };
        Known {
            name: field("name"),
            phone: field("phone"),
        }
    }

    /// Keeps `known` for the next start.
    ///
    /// # Errors
    ///
    /// When the file cannot be written.
    pub fn remember(&self, known: &Known) -> Result<(), AccountError> {
        let line = |value: &Option<String>| value.as_deref().unwrap_or_default().replace('\n', " ");
        let text = format!("name={}\nphone={}\n", line(&known.name), line(&known.phone));
        let path = self.path.join(KNOWN);
        fs::write(&path, text).map_err(|source| AccountError::Io { path, source })
    }
}

/// Every account in natizap's data folder `root`, the first one first.
/// Folders of accounts removed in an earlier run are deleted, and so
/// is what an account explicitly logged out in an earlier run owned,
/// honouring the choice it left about its downloaded files (see
/// `logout`). Nothing here runs on a phone unlink alone: only the
/// marks the user's own Remove or Log out left behind.
#[must_use]
pub fn accounts(root: &Path) -> Vec<AccountDir> {
    let mut logged_out = false;
    if root.join(LOGGED_OUT).exists() {
        delete_logged_out(root, true);
        logged_out = true;
    }
    let mut found = vec![AccountDir {
        id: AccountId::FIRST,
        path: root.to_owned(),
    }];
    let Ok(entries) = fs::read_dir(root.join(ACCOUNTS)) else {
        if logged_out && !root.join("session.db").exists() {
            clear_cloud_sign_ins(root);
        }
        return found;
    };
    let mut others: Vec<AccountDir> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let number: u32 = entry.file_name().to_str()?.parse().ok()?;
            (number > 1 && entry.path().is_dir()).then(|| AccountDir {
                id: AccountId(number),
                path: entry.path(),
            })
        })
        .filter(|dir| {
            if dir.path.join(FORGOTTEN).exists() {
                if let Err(error) = fs::remove_dir_all(&dir.path) {
                    tracing::warn!(%error, path = %dir.path.display(), "could not delete a removed account");
                }
                return false;
            }
            // A logged-out account whose downloaded files are kept
            // keeps its folder, holding them, as a fresh slot.
            if dir.path.join(LOGGED_OUT).exists() {
                logged_out = true;
                delete_logged_out(&dir.path, false)
            } else {
                true
            }
        })
        .collect();
    others.sort_by_key(|dir| dir.id);
    // A log out that left no linked account behind also clears
    // the cloud sign-ins kept in the data folder, so Google and
    // OneDrive do not stay linked and restore does not show the
    // old account as connected. (The run that logged out already
    // disconnected them; this catches a mark an older build or a
    // crash left behind.) Local backup files stay: restoring one
    // is the user's choice, reconnecting the cloud is asked again.
    if logged_out
        && !root.join("session.db").exists()
        && others
            .iter()
            .all(|dir| !dir.path.join("session.db").exists())
    {
        clear_cloud_sign_ins(root);
    }
    found.extend(others);
    found
}

/// Deletes the cloud sign-in files in the data folder `root`:
/// the tokens, an unfinished upload's session and its staged
/// copy. Backup files themselves stay.
fn clear_cloud_sign_ins(root: &Path) {
    for name in ["cloud.conf", "cloud-upload.conf", "cloud-staging"] {
        let path = root.join(name);
        let gone = if path.is_dir() {
            fs::remove_dir_all(&path)
        } else {
            fs::remove_file(&path)
        };
        if let Err(error) = gone
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(%error, path = %path.display(), "could not clear a cloud sign-in");
        }
    }
}

/// Makes the folder of a new account after those in `existing`.
///
/// # Errors
///
/// When the folder cannot be created.
pub fn add_account(root: &Path, existing: &[AccountDir]) -> Result<AccountDir, AccountError> {
    // Numbers are never reused while a removed account's folder may linger.
    let taken = fs::read_dir(root.join(ACCOUNTS))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
        .chain(existing.iter().map(|dir| dir.id.0))
        .max()
        .unwrap_or(1);
    let id = AccountId(taken + 1);
    let path = root.join(ACCOUNTS).join(id.0.to_string());
    fs::create_dir_all(&path).map_err(|source| AccountError::Io {
        path: path.clone(),
        source,
    })?;
    Ok(AccountDir { id, path })
}

/// Marks `dir` to be deleted when natizap next starts.
///
/// # Errors
///
/// For the first account, whose folder is natizap's own, or when the mark
/// cannot be written.
pub fn forget_account(dir: &AccountDir) -> Result<(), AccountError> {
    if dir.id == AccountId::FIRST {
        return Err(AccountError::First);
    }
    let mark = dir.path.join(FORGOTTEN);
    fs::write(&mark, b"").map_err(|source| AccountError::Io { path: mark, source })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_numbers_in_order_and_forgets_at_the_next_start() -> Result<(), AccountError> {
        let root = std::env::temp_dir().join(format!("natizap-accounts-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let _ = fs::create_dir_all(&root);
        let first = accounts(&root);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].path, root);
        let second = add_account(&root, &first)?;
        assert_eq!(second.id.number(), 2);
        let third = add_account(&root, &accounts(&root))?;
        assert_eq!(third.id.number(), 3);
        assert!(matches!(
            forget_account(&first[0]),
            Err(AccountError::First)
        ));
        forget_account(&second)?;
        // Still there while this run lasts.
        assert!(second.path.exists());
        let left: Vec<u32> = accounts(&root).iter().map(|dir| dir.id.number()).collect();
        assert_eq!(left, [1, 3]);
        assert!(!second.path.exists());
        // A new account never takes a number already used.
        assert_eq!(add_account(&root, &accounts(&root))?.id.number(), 4);
        let _ = fs::remove_dir_all(&root);
        Ok(())
    }
}
