//! Explicit log out: what the user chose, kept in a marker in the
//! account's folder, and the deletion that choice asks for — made
//! at the log out itself, with the marker left asking only for
//! whatever a still-open store or the log kept locked, which the
//! next start then deletes before any store opens. The first
//! account shares natizap's data folder with the app and the
//! other accounts, so only what it owns there goes;
//! an account added after it keeps its folder while its downloaded
//! files are kept, and loses the whole folder when they are not.
//!
//! Downloaded files are the exception the user is asked about, and
//! keeping them is the default: the files in `media/` (where
//! downloads lived before a download root, and where older ones
//! stayed), `recordings/`, and the account's own folders inside
//! the download roots (the folder the user chose and the default
//! `Downloads/YAYAChats`, named by the account's name and number).
//! The media cache inside
//! `media/` (`thumbs/`, `maps/`, `status/`, video posters, partial
//! files) and `avatars/` are cache, not downloads, and always go.

use std::fs;
use std::path::{Path, PathBuf};

use crate::{AccountDir, AccountError};

/// Left in an account's folder when the user explicitly logs it out:
/// its data here goes at the next start, as the log-out wording
/// says, honouring the choice written in the marker — or, when
/// linking again in the same run, the stores clear on pairing
/// with no `.bak` copy and the marker is consumed (see the done
/// files below). A marker with
/// nothing in it (written before the choice existed) keeps the
/// downloaded files, as the default does.
pub(crate) const LOGGED_OUT: &str = "logged-out";

/// Left beside the marker when linking again in the same run has
/// already cleared that store (messages, chats) with no `.bak`
/// copy, as the explicit log out asked. When both stand, the
/// stores' deletion is done: the next start removes marker and
/// done files, never the new account's stores — but the marker's
/// choice about the downloaded files is still honoured first
/// (see `delete_chosen_downloads`), unless it already was when
/// the user logged out. Marking a fresh log out removes them, so
/// they can never excuse a later one.
pub(crate) const LOGGED_OUT_MESSAGES_CLEARED: &str = "logged-out-messages-cleared";
pub(crate) const LOGGED_OUT_CHATS_CLEARED: &str = "logged-out-chats-cleared";

/// What an account owns in its folder and logging out always
/// deletes: its stores, its settings and its avatar cache. The
/// shared files beside the first account — themes, models, the
/// lock, backups, `accounts/` (the other accounts), the log — are
/// not in this list and stay. Database sidecars (`-wal`, `-shm`,
/// `-journal`, `.db.bak…`) go with their database. The guard test
/// below scans the codebase for store, settings and folder names
/// and fails on any this list and its shared counterpart do not
/// classify, so a new account-owned file cannot survive a log out
/// unnoticed.
const ALWAYS_DELETED: &[&str] = &[
    "session.db",
    "chats.db",
    "messages.db",
    "labels.conf",
    "crm.conf",
    "notifications.conf",
    "calls.conf",
    "conversation.conf",
    // A download-folder move kept to resume; its files follow
    // the downloads choice, the job itself never survives.
    "download-move.conf",
    "stickers.db",
    "status.db",
    "calls.db",
    "calendar.db",
    "tasks.db",
    "channels.db",
    "channels.conf",
    "communities.db",
    "account.conf",
    "avatars",
    // Cloud sign-in tokens and the kept backup password
    // (`backup.conf` is only the schedule and stays).
    "cloud.conf",
    // The user's own learned typing/spelling words (the generic
    // `dictionaries/` beside them stays), and the log, which
    // names chats and files.
    "learned-words.txt",
    "spelling.txt",
    "yayachats.log",
    // Photo drafts staged to send later, indexed by `messages.db`.
    "drafts",
    // The done files of an earlier log out cleared in the run.
    LOGGED_OUT_MESSAGES_CLEARED,
    LOGGED_OUT_CHATS_CLEARED,
];

/// Where an account's downloaded files live in its own folder:
/// deleted only when the user asked for the downloads to go too.
const DOWNLOADS: &[&str] = &["media", "media-cache", "recordings"];

/// The cache inside `media/`, always deleted: small copies, map
/// tiles and the last day's status files. The rest of `media/` —
/// the downloaded attachments themselves, `channels/`,
/// `status-saved/` and the favourite stickers' files — is
/// downloads, and follows the user's choice.
// `youtube` sits beside `maps` in `media/`: fetched link-preview
// thumbnails, cache like the rest.
const MEDIA_CACHE: &[&str] = &["thumbs", "maps", "status", "youtube"];

/// What the user chose when logging an account out, kept in the
/// marker so the next start honours it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogOutChoice {
    /// Delete the downloaded files too. Off by default: they stay.
    pub delete_downloads: bool,
    /// The download roots as they were when the user logged out:
    /// the folder they chose, if one is, and the default
    /// `Downloads/YAYAChats`. Downloads there live in a folder
    /// named by the account (see `account_folders`); only those
    /// folders are ever deleted, and only when
    /// `delete_downloads` holds.
    pub download_folders: Vec<PathBuf>,
    /// The account's folders inside each download root, named by
    /// its account name and its number (`+` and digits), and any
    /// earlier name it went by, if they were known.
    pub account_folders: Vec<String>,
    /// The downloaded files were already deleted when the user
    /// logged out (see `delete_downloads_now`), so no later start
    /// may delete them again: whatever stands in those folders
    /// then is the next account's.
    pub downloads_deleted: bool,
}

impl LogOutChoice {
    /// The marker's text. A download folder whose path holds a
    /// newline cannot be kept on one line and is left out; its
    /// downloads then stay, as keeping is the safe side.
    fn marker(&self) -> String {
        let mut text = format!(
            "delete_downloads={}\n",
            if self.delete_downloads { "yes" } else { "no" }
        );
        for folder in &self.download_folders {
            let folder = folder.to_string_lossy();
            if !folder.contains(['\n', '\r']) {
                text.push_str(&format!("download_folder={folder}\n"));
            }
        }
        for account in &self.account_folders {
            if account_folder_name(account) {
                text.push_str(&format!("account_folder={account}\n"));
            }
        }
        if self.downloads_deleted {
            text.push_str("downloads_deleted=yes\n");
        }
        text
    }

    /// The choice a marker's text holds; anything unreadable keeps
    /// the downloaded files.
    fn parse(text: &str) -> Self {
        let values = |key: &str| -> Vec<&str> {
            text.lines()
                .filter_map(|line| line.strip_prefix(key)?.strip_prefix('='))
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .collect()
        };
        Self {
            delete_downloads: values("delete_downloads").first() == Some(&"yes"),
            download_folders: values("download_folder")
                .into_iter()
                .map(PathBuf::from)
                .collect(),
            account_folders: values("account_folder")
                .into_iter()
                .filter(|account| account_folder_name(account))
                .map(str::to_owned)
                .collect(),
            downloads_deleted: values("downloads_deleted").first() == Some(&"yes"),
        }
    }
}

/// Whether `name` can be an account's folder in a download root:
/// one plain folder name — the account's name as the download
/// layout made it safe, or `+` and the number's digits — never a
/// path, so a marker can never point the deletion outside the
/// root, at the root itself, or at a folder of another shape.
fn account_folder_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', '\n', '\r', '\0'])
}

/// Marks `dir` as explicitly logged out by the user, with the
/// `choice` they made about the downloaded files: its data here
/// is deleted at the log out (see `delete_logged_out_now`), and
/// the marker remains only for whatever could not go then. The
/// first account is marked the same way; only what it owns in
/// the shared data folder goes.
///
/// # Errors
///
/// When the mark cannot be written.
pub fn mark_logged_out(dir: &AccountDir, choice: &LogOutChoice) -> Result<(), AccountError> {
    // A fresh log out is never excused by an earlier one's done
    // files: they go before the marker is written.
    for done in [LOGGED_OUT_MESSAGES_CLEARED, LOGGED_OUT_CHATS_CLEARED] {
        let _ = fs::remove_file(dir.path.join(done));
    }
    let mark = dir.path.join(LOGGED_OUT);
    fs::write(&mark, choice.marker()).map_err(|source| AccountError::Io { path: mark, source })
}

/// Deletes the downloaded files `choice` asks to go, now, while
/// the log out is happening: the account's own `media/` and
/// `recordings/`, and only its own folders inside the download
/// roots — never a root itself, never another account's folder.
/// Keeping them (the default) deletes nothing. On success the
/// marker is rewritten to say the downloads already went, so a
/// relink's new downloads in the same folders are never taken by
/// a later start; on failure the marker still asks, and the
/// next start tries again. The stores and settings are not
/// touched here: they go as the marker already asks.
pub fn delete_downloads_now(dir: &AccountDir, choice: &LogOutChoice) {
    if !choice.delete_downloads || choice.downloads_deleted {
        return;
    }
    if delete_chosen_downloads(&dir.path, choice) {
        let mark = dir.path.join(LOGGED_OUT);
        // Only this log out's marker is rewritten: a fresh log
        // out since (its marker differs) keeps its own choice.
        if fs::read_to_string(&mark).is_ok_and(|text| text == choice.marker()) {
            let done = LogOutChoice {
                downloads_deleted: true,
                ..choice.clone()
            };
            let _ = fs::write(&mark, done.marker());
        }
    }
}

/// Deletes the downloaded files `choice` asks to go from the
/// account folder `dir` and from its own folders inside the
/// download roots, and nothing else. Already deleted, or keeping
/// them, is done. Returns whether it is done; a failure is
/// logged and leaves the marker asking, so a later start
/// retries. No folder or number is guessed here: after a relink
/// the settings in `dir` are the new account's, so only what the
/// marker itself recorded is ever deleted.
fn delete_chosen_downloads(dir: &Path, choice: &LogOutChoice) -> bool {
    if !choice.delete_downloads || choice.downloads_deleted {
        return true;
    }
    let mut choice = choice.clone();
    choice
        .download_folders
        .retain(|folder| !is_own_media_folder(folder, dir));
    // A download root inside this account's folder holds other
    // accounts' downloads too: spare that subtree here, and
    // delete only this account's folders inside it below.
    let protected: Vec<PathBuf> = choice
        .download_folders
        .iter()
        .filter(|folder| folder.as_path() != dir && folder.starts_with(dir))
        .cloned()
        .collect();
    let mut done = true;
    for &name in DOWNLOADS {
        let path = dir.join(name);
        let gone = if name == "media" {
            delete_media(&path, true, &protected)
        } else {
            remove_tree_except(&path, &protected)
        };
        if let Err(error) = gone {
            done = false;
            tracing::warn!(%error, path = %path.display(), "could not delete a logged-out account's downloads");
        }
    }
    if !delete_external_downloads(&choice) {
        done = false;
    }
    if done {
        tracing::info!("logged-out account's downloaded files deleted, as chosen");
    }
    done
}

/// Calls off a logged-out mark, choice and all: the account linked
/// again in the same run, so its data stays. A removal mark is
/// never called off.
pub fn clear_logged_out(dir: &AccountDir) {
    let mark = dir.path.join(LOGGED_OUT);
    if let Err(error) = fs::remove_file(&mark)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(%error, path = %mark.display(), "could not call off a log-out deletion");
    }
}

/// Whether the entry `name` in an account's folder is the
/// account's to delete on log out, downloads following
/// `delete_downloads`. A database's sidecars and backups are its
/// own: `messages.db-wal`, `messages.db.bak-20260101`,
/// `messages.db.restore-aside`, and the like go with
/// `messages.db`.
fn account_owns(name: &str, delete_downloads: bool) -> bool {
    if ALWAYS_DELETED.contains(&name) || (delete_downloads && DOWNLOADS.contains(&name)) {
        return true;
    }
    // Log rotations (`yayachats.log.1`) and any stray `.bak` copy
    // of a store go with the account too.
    if name.starts_with("yayachats.log.") || name.contains(".bak-") || name.ends_with(".bak") {
        return true;
    }
    ALWAYS_DELETED
        .iter()
        .filter(|owned| owned.ends_with(".db"))
        .any(|owned| {
            name.strip_prefix(owned).is_some_and(|rest| {
                matches!(rest, "-wal" | "-shm" | "-journal")
                    // The SQLCipher key beside its database
                    // (`messages.db.key`) and the half-converted
                    // copy a conversion left (`messages.db.encrypted.tmp`)
                    // are the account's own too.
                    || rest == ".key"
                    || rest == ".encrypted.tmp"
                    || rest == ".bak"
                    || rest.starts_with(".bak-")
                    || rest.starts_with(".bak.")
                    || rest == ".restore-aside"
                    || rest.starts_with(".restore-aside.")
            })
        })
}

/// Deletes what the logged-out account in `dir` owns, honouring
/// the choice in its marker, and the marker once everything went;
/// a failure keeps the marker so the next start tries again, and
/// is logged either way. Returns whether the folder stays: the
/// first account's folder is natizap's own and always stays, and
/// another account's stays while its downloaded files are kept in
/// it, as a fresh slot to link again.
pub(crate) fn delete_logged_out(dir: &Path, first: bool) -> bool {
    delete_logged_out_inner(dir, first).0
}

/// Deletes what the logged-out account in `dir` owns now, while
/// the log out is happening, honouring the choice in its marker
/// exactly as the next start would. Returns whether it is done:
/// a store or the log still open in this run can keep its file
/// locked (on Windows it cannot be deleted under the app), and
/// then the marker stays asking and the next start deletes the
/// rest before any store opens — the caller asks restart-or-
/// close when no linked account remains, so that start is the
/// restart, or the next open after Close. The media-folder
/// choice lines of `conversation.conf` survive only where the
/// media is kept; remove-media clears them.
pub fn delete_logged_out_now(dir: &AccountDir, first: bool) -> bool {
    let done = delete_logged_out_inner(&dir.path, first).1;
    if done {
        tracing::info!("logged-out account's data deleted at log out");
    } else {
        tracing::warn!("some logged-out data is still locked; the marker stays for the next start");
    }
    done
}

/// `delete_logged_out`, also saying whether the deletion is
/// done (the marker consumed) or a failure left it asking.
fn delete_logged_out_inner(dir: &Path, first: bool) -> (bool, bool) {
    let mark = dir.join(LOGGED_OUT);
    // Linking again in the run the user logged out already
    // cleared both stores with no `.bak` copy, and what stands
    // here now is the new account's stores: they stay. The
    // marker's choice about the downloaded files is not excused
    // by that, though — keep-media off still deletes them (only
    // the old account's own folders, as recorded in the marker),
    // unless they already went when the user logged out. A
    // failure keeps marker and done files, so the next start
    // retries the downloads without touching the stores.
    let done = [
        dir.join(LOGGED_OUT_MESSAGES_CLEARED),
        dir.join(LOGGED_OUT_CHATS_CLEARED),
    ];
    if done.iter().all(|done| done.exists()) {
        let choice = LogOutChoice::parse(&fs::read_to_string(&mark).unwrap_or_default());
        if !delete_chosen_downloads(dir, &choice) {
            tracing::warn!(
                "logged-out downloads could not be deleted; the marker stays for the next start"
            );
            return (true, false);
        }
        // Pairing cleared only messages and chats; everything else
        // the logged-out account owned — its settings, labels/CRM,
        // notifications/calls/channels conf, stickers/status/calls/
        // calendar/tasks/channels/communities stores, avatars,
        // drafts, media cache — still stands here and would carry
        // into the new account forever once the marker is consumed.
        // It goes now, before any store opens. Spared: the new
        // account's session/messages/chats (already cleared and
        // relinked), its account.conf identity, and the media-folder
        // choice lines of conversation.conf (chosen at restore or
        // after linking); the rest of that file is the old
        // account's settings and goes.
        if !delete_relinked_leftovers(dir) {
            tracing::warn!(
                "logged-out leftovers could not be deleted; the marker stays for the next start"
            );
            return (true, false);
        }
        let _ = fs::remove_file(&mark);
        for done in &done {
            let _ = fs::remove_file(done);
        }
        tracing::info!("logged-out stores were cleared on relink; marker consumed");
        return (true, true);
    }
    let mut choice = LogOutChoice::parse(&fs::read_to_string(&mark).unwrap_or_default());
    // A marker written before the choice was kept, or one whose
    // folder or number could not be kept, still finds them where
    // they live until this deletion takes them: the chosen folder
    // in `conversation.conf`, the number in `account.conf`.
    if choice.download_folders.is_empty() {
        choice.download_folders = chosen_folder(dir).into_iter().collect();
    }
    // The app's own media folder is never an external download
    // root, however it got stored as the choice or in the marker:
    // what is in it goes with the account's own data.
    choice
        .download_folders
        .retain(|folder| !is_own_media_folder(folder, dir));
    if choice.account_folders.is_empty() {
        choice.account_folders = known_account_folder(dir).into_iter().collect();
    }
    // A download root is never deleted as a whole, and while one
    // sits inside this account's folder its other accounts'
    // downloads are not this account's to take either: spare that
    // subtree here, and delete only this account's folders inside
    // it below, when asked. A root that is the account's folder
    // or holds it spares nothing here; the account's own entries
    // are still its own.
    let protected: Vec<PathBuf> = choice
        .download_folders
        .iter()
        .filter(|folder| folder.as_path() != dir && folder.starts_with(dir))
        .cloned()
        .collect();
    let protected = protected.as_slice();
    // Downloads already deleted when the user logged out are not
    // deleted again: whatever stands there now is not theirs.
    // The folder of an account added after the first still goes
    // whole below when its downloads were asked to go.
    let delete_downloads = choice.delete_downloads && !choice.downloads_deleted;
    let mut failed = false;
    if first || !choice.delete_downloads {
        for entry in read_entries(dir) {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let path = entry.path();
            let gone = if name == "media" {
                delete_media(&path, delete_downloads, protected)
            } else if name == "conversation.conf" {
                // Keeping the media keeps its folder choice, so
                // existing files stay found. Removing the media
                // clears the choice with it: the next linking
                // stands behind the media window with nothing
                // preselected, instead of quietly reusing a
                // folder whose downloads were just deleted.
                trim_conversation_conf(&path, !choice.delete_downloads)
            } else if account_owns(name, delete_downloads) {
                remove_tree_except(&path, protected)
            } else {
                Ok(())
            };
            if let Err(error) = gone {
                failed = true;
                tracing::warn!(%error, path = %path.display(), "could not delete a logged-out account's data");
            }
        }
    }
    if delete_downloads {
        failed |= !delete_external_downloads(&choice);
    }
    if !first && choice.delete_downloads {
        // The whole folder goes, downloads and all; what the
        // chosen download folder held for other accounts was
        // spared above by deleting only this account's folder in
        // it, unless that folder sat inside this one, where the
        // folder going takes it as asked.
        match remove_tree(dir) {
            Ok(()) => {}
            Err(error) => {
                failed = true;
                tracing::warn!(%error, path = %dir.display(), "could not delete a logged-out account");
            }
        }
    }
    if !failed && let Err(error) = fs::remove_file(&mark) {
        // The folder of an account whose downloads went is already
        // gone, marker and all; that is the deletion done.
        if error.kind() != std::io::ErrorKind::NotFound {
            failed = true;
            tracing::warn!(%error, "could not clear a log-out mark");
        }
    }
    (first || !choice.delete_downloads || failed, !failed)
}

/// Deletes what a logged-out account owned besides the stores
/// pairing already cleared (messages, chats) and the new
/// account's session: every other `ALWAYS_DELETED` entry with its
/// sidecars, and the media cache (downloads follow the choice,
/// already honoured by the caller). `account.conf` stays — after
/// a relink it names the new account — and `conversation.conf`
/// keeps only its media-folder choice lines. Returns whether it
/// is done; a failure is logged and keeps the marker asking.
fn delete_relinked_leftovers(dir: &Path) -> bool {
    const SPARED: &[&str] = &[
        "session.db",
        "messages.db",
        "chats.db",
        "account.conf",
        "conversation.conf",
        LOGGED_OUT_MESSAGES_CLEARED,
        LOGGED_OUT_CHATS_CLEARED,
    ];
    let mut done = true;
    for entry in read_entries(dir) {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let path = entry.path();
        let gone = if name == "media" {
            delete_media(&path, false, &[])
        } else if SPARED.iter().any(|spared| {
            name == *spared
                || (spared.ends_with(".db")
                    && name
                        .strip_prefix(spared)
                        .is_some_and(|rest| matches!(rest, "-wal" | "-shm" | "-journal")))
        }) {
            Ok(())
        } else if account_owns(name, false) {
            remove_tree(&path)
        } else {
            Ok(())
        };
        if let Err(error) = gone {
            done = false;
            tracing::warn!(%error, path = %path.display(), "could not delete a logged-out account's leftovers");
        }
    }
    // After a relink the choice lines may be the new account's
    // own, made at the media window before scanning: they stay.
    if let Err(error) = trim_conversation_conf(&dir.join("conversation.conf"), true) {
        done = false;
        tracing::warn!(%error, "could not clear a logged-out account's settings");
    }
    done
}

/// `conversation.conf` keeps only its media lines; every other
/// line is the logged-out account's settings and goes. With
/// `keep_choice` the folder choice (`media_copies`,
/// `media_folder_chosen`) stays with the kept media; without it
/// (remove-media log out) the choice goes too, so nothing
/// preselects at the next linking. The storage mode lines stay
/// either way: they name how media is kept, not where the
/// deleted downloads were. No kept lines, no file.
fn trim_conversation_conf(conf: &Path, keep_choice: bool) -> std::io::Result<()> {
    let Ok(text) = fs::read_to_string(conf) else {
        return Ok(());
    };
    let kept: Vec<&str> = text
        .lines()
        .filter(|line| {
            (keep_choice
                && (line.starts_with("media_copies=") || line.starts_with("media_folder_chosen=")))
                || line.starts_with("media_storage=")
                || line.starts_with("media_cache=")
        })
        .collect();
    if kept.is_empty() {
        remove_tree(conf)
    } else {
        fs::write(conf, format!("{}\n", kept.join("\n")))
    }
}

/// Whether `folder` is natizap's own media folder — `media`
/// inside the data folder `dir`, anything inside it, or another
/// account's or install's (`.../natizap/media`,
/// `.../accounts/<n>/media`) — and so can never be the chosen
/// download folder, however it got stored as the choice. The
/// messages crate drops such a choice at startup; reading it
/// afresh here must not bring it back.
fn is_own_media_folder(folder: &Path, dir: &Path) -> bool {
    let media = dir.join("media");
    if folder == media || folder.starts_with(&media) {
        return true;
    }
    let parts: Vec<String> = folder
        .components()
        .filter_map(|part| match part {
            std::path::Component::Normal(name) => Some(name.to_string_lossy().to_lowercase()),
            _ => None,
        })
        .collect();
    parts
        .windows(2)
        .any(|pair| (pair[0] == "natizap" || pair[0] == "yayachats") && pair[1] == "media")
        || parts
            .windows(3)
            .any(|three| three[0] == "accounts" && three[2] == "media")
}

/// The download folder chosen in `dir`'s chat settings, if one is.
fn chosen_folder(dir: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(dir.join("conversation.conf")).ok()?;
    text.lines()
        .find_map(|line| line.strip_prefix("media_copies="))
        .map(str::trim)
        .filter(|folder| !folder.is_empty())
        .map(PathBuf::from)
        .filter(|folder| !is_own_media_folder(folder, dir))
}

/// The account's folder in the download folder, from the number
/// `dir` was last known by, if it was known.
fn known_account_folder(dir: &Path) -> Option<String> {
    let text = fs::read_to_string(dir.join("account.conf")).ok()?;
    let phone = text
        .lines()
        .find_map(|line| line.strip_prefix("phone="))?
        .trim();
    let digits: String = phone.chars().filter(char::is_ascii_digit).collect();
    (!digits.is_empty()).then(|| format!("+{digits}"))
}

/// Deletes this account's folders inside the download roots, and
/// nothing else there: never a root itself, never another
/// account's folder, never the downloads that predate account
/// folders and sit in chat folders straight in a chosen folder,
/// which no account can be told from another. Returns whether it
/// is done; an account whose name and number were never known
/// leaves the external downloads where they are, said in the log,
/// rather than guessing at a folder.
fn delete_external_downloads(choice: &LogOutChoice) -> bool {
    if choice.download_folders.is_empty() {
        return true;
    }
    if choice.account_folders.is_empty() {
        tracing::warn!(
            "the logged-out account's name and number are not known, so its downloads in the download folders stay"
        );
        return true;
    }
    let mut done = true;
    for folder in &choice.download_folders {
        for account in &choice.account_folders {
            let target = folder.join(account);
            if let Err(error) = remove_tree(&target) {
                done = false;
                tracing::warn!(%error, path = %target.display(), "could not delete a logged-out account's downloads");
            }
        }
        // The media index in the root is privacy metadata (chat,
        // sender, caption, path): keeping the media keeps it, so
        // existing files stay found; deleting the downloads
        // prunes this account's lines from it, and the file goes
        // when no account's lines remain. Other accounts sharing
        // the root keep their lines.
        if !prune_media_index(folder, &choice.account_folders) {
            done = false;
        }
    }
    done
}

/// Removes `accounts`' lines from the media index in download
/// root `folder` — a line is an account's when its relative
/// `path` starts with that account's folder. No index, or no
/// lines of theirs, is done; an index left empty is deleted.
fn prune_media_index(folder: &Path, accounts: &[String]) -> bool {
    let index = folder.join("yayachats-media-index.json");
    let Ok(text) = fs::read_to_string(&index) else {
        return true;
    };
    let prefixes: Vec<String> = accounts
        .iter()
        .map(|account| {
            let escaped = account.replace('\\', "\\\\").replace('"', "\\\"");
            format!("\"path\":\"{escaped}/")
        })
        .collect();
    let kept: Vec<&str> = text
        .lines()
        .filter(|line| !prefixes.iter().any(|prefix| line.contains(prefix.as_str())))
        .collect();
    if kept.len() == text.lines().count() {
        return true;
    }
    let gone = if kept.is_empty() {
        fs::remove_file(&index)
    } else {
        fs::write(&index, format!("{}\n", kept.join("\n")))
    };
    match gone {
        Ok(()) => true,
        Err(error) => {
            tracing::warn!(%error, path = %index.display(), "could not prune a logged-out account's media index");
            false
        }
    }
}

/// Deletes `media`'s cache, and the downloads in it too when
/// `delete_downloads` holds; `protected` is spared either way.
fn delete_media(
    media: &Path,
    delete_downloads: bool,
    protected: &[PathBuf],
) -> std::io::Result<()> {
    if delete_downloads {
        return remove_tree_except(media, protected);
    }
    let mut failed = None;
    for entry in read_entries(media) {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let cache =
            MEDIA_CACHE.contains(&name) || name.ends_with("-poster.jpg") || name.ends_with(".part");
        if cache && let Err(error) = remove_tree_except(&entry.path(), protected) {
            failed = Some(error);
        }
    }
    failed.map_or(Ok(()), Err)
}

fn read_entries(dir: &Path) -> Vec<fs::DirEntry> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .collect()
}

/// Removes `path` and what it holds, sparing each `protected` and the
/// way down to it. A link is removed as a link, never followed
/// into what it points at.
fn remove_tree_except(path: &Path, protected: &[PathBuf]) -> std::io::Result<()> {
    if protected.iter().any(|keep| path == keep) {
        return Ok(());
    }
    if protected.iter().any(|keep| keep.starts_with(path)) && path.is_dir() && !is_link(path) {
        let mut failed = None;
        for entry in read_entries(path) {
            if let Err(error) = remove_tree_except(&entry.path(), protected) {
                failed = Some(error);
            }
        }
        return failed.map_or(Ok(()), Err);
    }
    remove_tree(path)
}

fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
}

/// Removes `path` and what it holds; already gone is done.
fn remove_tree(path: &Path) -> std::io::Result<()> {
    let gone = if is_link(path) || !path.is_dir() {
        fs::remove_file(path)
    } else {
        fs::remove_dir_all(path)
    };
    match gone {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        gone => gone,
    }
}

#[cfg(test)]
mod tests;

/// Deletes YAYAChats' temporary preview files from the system
/// temp folder: drawn PDF pages (`yayachats-pdf/`), pasted and
/// edited pictures waiting to send, and draft copies made to
/// send. They hold private content outside the data folder, so
/// they go at log out and as stale leftovers at startup (the
/// running instance owns them; a second start that hands over
/// to it never reaches this). A file another program still
/// holds open stays for the next cleanup.
pub fn clean_temp_previews() {
    clean_temp_previews_in(&std::env::temp_dir());
}

fn clean_temp_previews_in(temp: &Path) {
    for entry in read_entries(temp) {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let ours = name == "yayachats-pdf"
            || name.starts_with("yayachats-pasted-")
            || name.starts_with("yayachats-edited-")
            || name.starts_with("yayachats-draft-send-");
        if ours && let Err(error) = remove_tree(&entry.path()) {
            tracing::warn!(%error, path = %entry.path().display(), "could not delete a temporary preview");
        }
    }
}
