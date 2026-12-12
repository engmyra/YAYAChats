//! Where downloads live: in a folder the user chose, one folder per
//! account (named by its phone number), in it one per chat and in
//! that one per message date (`YYYY-MM-DD`, local), so their files
//! can be found by who sent them and when and outlive
//! natizap's own data; or, with none chosen, in natizap's media folder.
//! The chosen folder is the primary place, not a copy: the app reads,
//! plays and opens the file from there. What is already in natizap's
//! media folder stays there and keeps being found.

use std::path::{Path, PathBuf};

use chrono::{Local, TimeZone as _};
use gpui::Context;
use natizap_protocol::{ChatId, ContentKind};

use super::MessageLog;
use crate::export::file_name;
use crate::media::Fetch;

impl MessageLog {
    /// The folder downloads go into, if the user chose one. The
    /// binary tells the call desk of it, so recordings land beside
    /// the downloads.
    pub fn download_folder(&self) -> Option<&Path> {
        self.prefs.media_copies.as_deref()
    }

    /// Sends every download from now on into `folder`, or back to
    /// natizap's media folder with `None`, and keeps the choice. The
    /// setting keeps its old key, so a folder chosen when it only held
    /// copies is now where downloads live.
    pub(crate) fn set_download_folder(&mut self, folder: Option<PathBuf>, cx: &mut Context<Self>) {
        self.prefs.media_copies = folder;
        self.keep_prefs(cx);
    }

    /// Where `fetch`'s file goes when it downloads: the chosen folder's
    /// folder for its chat, under its own name (the next free name when
    /// one is taken, never replacing a file), or natizap's media folder.
    /// Stickers are not files to keep, and what opens only once must
    /// not be kept: both stay in the media folder.
    pub(super) fn download_target(&self, fetch: &Fetch) -> PathBuf {
        let Some(folder) = self.chat_folder(fetch) else {
            return fetch.path_in(&self.media_dir);
        };
        free_name(&folder, &fetch.save_name())
    }

    /// `fetch`'s file in the chosen folder, once it downloaded there:
    /// its date folder first, then where downloads went before date
    /// folders and before each account got its own folder, so files
    /// already there keep being found and opened where they are;
    /// nothing is moved or deleted. A document's own name can belong
    /// to another document, so only names carrying their message
    /// (photos, videos, voice notes) are trusted here; a document is
    /// found by the path recorded when it downloaded.
    pub(super) fn in_download_folder(&self, fetch: &Fetch) -> Option<PathBuf> {
        if fetch.kind == ContentKind::Document {
            return None;
        }
        [
            self.chat_folder(fetch),
            self.undated_chat_folder(fetch),
            self.legacy_chat_folder(fetch),
        ]
        .into_iter()
        .flatten()
        .map(|folder| folder.join(fetch.save_name()))
        .find(|path| path.exists())
    }

    /// The chosen folder's folder for `fetch`: the account's own
    /// folder, named by its phone number, then the chat's, then the
    /// message's local date. Nothing while the account's number is
    /// not known yet: a download then stays in natizap's media
    /// folder rather than mixing accounts in one chat folder. A
    /// message whose date cannot be read keeps the chat's folder
    /// itself, where downloads went before date folders.
    fn chat_folder(&self, fetch: &Fetch) -> Option<PathBuf> {
        let folder = self.undated_chat_folder(fetch)?;
        Some(match date_folder_name(fetch.sent_at) {
            Some(date) => folder.join(date),
            None => folder,
        })
    }

    /// The chat's folder itself, where downloads went before date
    /// folders. Looked in for files already there, and written to
    /// only for a message whose date cannot be read.
    fn undated_chat_folder(&self, fetch: &Fetch) -> Option<PathBuf> {
        if fetch.kind == ContentKind::Sticker || fetch.view_once {
            return None;
        }
        let folder = self.prefs.media_copies.as_ref()?;
        let account = self.account_folder.as_ref()?;
        Some(
            folder
                .join(account)
                .join(file_name(&self.chat_title(&fetch.origin.chat))),
        )
    }

    /// Where downloads went before each account got its own folder:
    /// straight in the chat's folder. Looked in, never written to, so
    /// files already there keep being found.
    fn legacy_chat_folder(&self, fetch: &Fetch) -> Option<PathBuf> {
        if fetch.kind == ContentKind::Sticker || fetch.view_once {
            return None;
        }
        let folder = self.prefs.media_copies.as_ref()?;
        Some(folder.join(file_name(&self.chat_title(&fetch.origin.chat))))
    }

    /// Learns the account's phone number from the connection, for its
    /// download folder.
    pub(super) fn refresh_own_phone(&mut self, cx: &mut Context<Self>) {
        if let Some(me) = self.protocol.read(cx).me() {
            self.account_folder = account_folder_name(me.phone.as_str());
        }
    }

    /// What `chat` is called: its title when it is on screen, else what
    /// the person is called, else its number.
    pub(super) fn chat_title(&self, chat: &ChatId) -> String {
        if let Some(open) = self
            .threads
            .values()
            .map(|thread| &thread.open)
            .find(|open| open.addresses.contains(chat))
        {
            return open.title.to_string();
        }
        self.names
            .get(chat)
            .and_then(|name| name.saved.clone().or_else(|| name.chosen.clone()))
            .or_else(|| chat.phone_number().map(|number| format!("+{number}")))
            .unwrap_or_else(|| chat.as_str().to_owned())
    }
}

/// A message's date folder name, `YYYY-MM-DD` in local time, from
/// when it was sent in Unix seconds; nothing when that moment
/// cannot be read as a local date.
fn date_folder_name(sent_at: i64) -> Option<String> {
    Local
        .timestamp_opt(sent_at, 0)
        .single()
        .map(|sent| sent.format("%Y-%m-%d").to_string())
}

/// `folder`/`name`, or the next free name beside it: a file already
/// there is never replaced.
fn free_name(folder: &Path, name: &str) -> PathBuf {
    let wanted = Path::new(name);
    let stem = wanted.file_stem().map_or_else(
        || name.to_owned(),
        |stem| stem.to_string_lossy().into_owned(),
    );
    let extension = wanted
        .extension()
        .map(|extension| format!(".{}", extension.to_string_lossy()));
    let mut target = folder.join(name);
    let mut copy = 1;
    while target.exists() {
        copy += 1;
        target = folder.join(format!(
            "{stem} ({copy}){}",
            extension.as_deref().unwrap_or_default()
        ));
    }
    target
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_the_next_free_name_without_replacing_a_file() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("natizap-folder-{}", std::process::id()));
        let chat = root.join(file_name("Ana / work: \"plans\""));
        std::fs::create_dir_all(&chat)?;

        let first = free_name(&chat, "plan.pdf");
        std::fs::write(&first, b"first")?;
        let second = free_name(&chat, "plan.pdf");

        assert_eq!(chat.file_name(), Some("Ana _ work_ _plans_".as_ref()));
        assert_eq!(first.file_name(), Some("plan.pdf".as_ref()));
        assert_eq!(second.file_name(), Some("plan (2).pdf".as_ref()));
        assert_eq!(std::fs::read(&first)?, b"first");
        std::fs::remove_dir_all(&root)
    }
}

/// An account's download folder name from its phone number, however it
/// was written (`+55 11 98765-4321` or the address's digits): the
/// digits with their `+`, so every writing names the same folder.
pub(super) fn account_folder_name(raw: &str) -> Option<String> {
    let digits: String = raw.chars().filter(char::is_ascii_digit).collect();
    (!digits.is_empty()).then(|| format!("+{digits}"))
}
