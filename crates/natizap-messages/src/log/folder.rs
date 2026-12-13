//! Where downloads live: in the folder the user chose, or, with none
//! chosen, in `YAYAChats` inside the system's Downloads folder; in
//! either, one folder per account (named by its account name, or its
//! phone number while no name is known), in it one per chat and in
//! that one per message date (`YYYY-MM-DD`, local), so their files
//! can be found by who sent them and when and outlive natizap's own
//! data. That folder is the primary place, not a copy: the app reads,
//! plays and opens the file from there. What is already in natizap's
//! media folder, under the account's number, or in the other root
//! (the default while a folder is chosen, and the other way round)
//! stays there and keeps being found.

use std::path::{Path, PathBuf};

use chrono::{Local, TimeZone as _};
use gpui::Context;
use natizap_protocol::{ChatId, ContentKind};

use super::MessageLog;
use crate::export::file_name;
use crate::media::Fetch;

impl MessageLog {
    /// The folder downloads go into, if the user chose one.
    pub fn download_folder(&self) -> Option<&Path> {
        self.prefs.media_copies.as_deref()
    }

    /// Where downloads go: the chosen folder, else `YAYAChats` in the
    /// system's Downloads folder; nothing when neither the chosen
    /// folder nor a Downloads folder can be named, and downloads then
    /// stay in natizap's media folder.
    pub(crate) fn download_root(&self) -> Option<PathBuf> {
        self.prefs
            .media_copies
            .clone()
            .or_else(default_download_root)
    }

    /// Every root a download may already be in, the one in use first:
    /// choosing a folder, or stopping, does not orphan what the other
    /// root holds.
    pub fn download_roots(&self) -> Vec<PathBuf> {
        let mut roots = Vec::new();
        for root in [self.download_root(), default_download_root()]
            .into_iter()
            .flatten()
        {
            if !roots.contains(&root) {
                roots.push(root);
            }
        }
        roots
    }

    /// This account's folders inside a download root, the one
    /// downloads go into first and the ones they may already be in
    /// after it; what an explicit log out deletes there, and only
    /// there, when the user asks for the downloads to go too.
    pub fn account_download_folders(&self) -> Vec<String> {
        self.account_folders.clone()
    }

    /// Sends every download from now on into `folder`, or back to the
    /// default `Downloads/YAYAChats` with `None`, and keeps the
    /// choice. The setting keeps its old key, so a folder chosen when
    /// it only held copies is now where downloads live.
    pub(crate) fn set_download_folder(&mut self, folder: Option<PathBuf>, cx: &mut Context<Self>) {
        self.prefs.media_copies = folder;
        self.keep_prefs(cx);
    }

    /// Where `fetch`'s file goes when it downloads: the download
    /// root's folder for its chat, under its own name (the next free
    /// name when one is taken, never replacing a file), or natizap's
    /// media folder while no root or account folder is known.
    /// Stickers are not files to keep, and what opens only once must
    /// not be kept: both stay in the media folder.
    pub(super) fn download_target(&self, fetch: &Fetch) -> PathBuf {
        let Some(folder) = self.chat_folder(fetch) else {
            return fetch.path_in(&self.media_dir);
        };
        free_name(&folder, &fetch.save_name())
    }

    /// `fetch`'s file in a download root, once it downloaded there:
    /// its date folder first, then where downloads went before date
    /// folders, under the account's name and its number alike, in the
    /// root in use and the other root, and last where they went
    /// before each account got its own folder; so files already there
    /// keep being found and opened where they are, and nothing is
    /// moved or deleted. A document's own name can belong to another
    /// document, so only names carrying their message (photos,
    /// videos, voice notes) are trusted here; a document is found by
    /// the path recorded when it downloaded.
    pub(super) fn in_download_folder(&self, fetch: &Fetch) -> Option<PathBuf> {
        if fetch.kind == ContentKind::Document
            || fetch.kind == ContentKind::Sticker
            || fetch.view_once
        {
            return None;
        }
        candidate_folders(
            &self.download_roots(),
            &self.account_folders,
            &self.chat_title(&fetch.origin.chat),
            fetch.sent_at,
            self.prefs.media_copies.as_deref(),
        )
        .into_iter()
        .map(|folder| folder.join(fetch.save_name()))
        .find(|path| path.exists())
    }

    /// The download root's folder for `fetch`: the account's own
    /// folder, named by its account name or number, then the chat's,
    /// then the message's local date. Nothing while neither name nor
    /// number is known yet: a download then stays in natizap's media
    /// folder rather than mixing accounts in one chat folder. A
    /// message whose date cannot be read keeps the chat's folder
    /// itself, where downloads went before date folders.
    fn chat_folder(&self, fetch: &Fetch) -> Option<PathBuf> {
        let folder = self.undated_chat_folder(fetch)?;
        Some(dated(folder, fetch.sent_at))
    }

    /// The chat's folder itself, where downloads went before date
    /// folders. Looked in for files already there, and written to
    /// only for a message whose date cannot be read.
    fn undated_chat_folder(&self, fetch: &Fetch) -> Option<PathBuf> {
        if fetch.kind == ContentKind::Sticker || fetch.view_once {
            return None;
        }
        let root = self.download_root()?;
        let account = self.account_folders.first()?;
        Some(download_folder(
            &root,
            account,
            &self.chat_title(&fetch.origin.chat),
        ))
    }

    /// Learns the account's name and phone number from the
    /// connection, for its download folder.
    pub(super) fn refresh_own_account(&mut self, cx: &mut Context<Self>) {
        if let Some(me) = self.protocol.read(cx).me() {
            self.account_folders = updated_account_folders(
                &self.account_folders,
                me.name.as_deref(),
                Some(me.phone.as_str()),
            );
        }
    }

    /// What `chat` is called: its title when it is on screen, else
    /// what the chat list calls it (a group's name, open or not),
    /// else what the person is called, else its number.
    pub(super) fn chat_title(&self, chat: &ChatId) -> String {
        if let Some(open) = self
            .threads
            .values()
            .map(|thread| &thread.open)
            .find(|open| open.addresses.contains(chat))
        {
            return open.title.to_string();
        }
        if let Some(title) = self.titles.get(chat).filter(|title| !title.is_empty()) {
            return title.to_string();
        }
        self.names
            .get(chat)
            .and_then(|name| name.saved.clone().or_else(|| name.chosen.clone()))
            .or_else(|| chat.phone_number().map(|number| format!("+{number}")))
            .unwrap_or_else(|| chat.as_str().to_owned())
    }
}

/// The default download root: `YAYAChats` in the system's Downloads
/// folder — the known folder on Windows, `~/Downloads` on Linux and
/// macOS — or in the home folder's `Downloads` when the system names
/// no Downloads folder.
fn default_download_root() -> Option<PathBuf> {
    default_root(dirs::download_dir(), dirs::home_dir())
}

/// [`default_download_root`] from the folders the system named.
fn default_root(downloads: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
    downloads
        .map(|downloads| downloads.join("YAYAChats"))
        .or_else(|| home.map(|home| home.join("Downloads").join("YAYAChats")))
}

/// Every folder a chat's downloads may already be in, best first:
/// dated before undated, the root in use before the other, the
/// account's folder in use before its number and earlier names, and
/// the pre-account layout (straight in the chosen folder) last. That
/// layout only ever existed in a chosen folder, never in the default
/// root, where a folder beside the accounts is another account's.
fn candidate_folders(
    roots: &[PathBuf],
    accounts: &[String],
    chat: &str,
    sent_at: i64,
    chosen: Option<&Path>,
) -> Vec<PathBuf> {
    let mut folders = Vec::new();
    for dated_folder in [true, false] {
        for root in roots {
            for account in accounts {
                let folder = download_folder(root, account, chat);
                let folder = if dated_folder {
                    dated(folder, sent_at)
                } else {
                    folder
                };
                if !folders.contains(&folder) {
                    folders.push(folder);
                }
            }
        }
    }
    if let Some(chosen) = chosen {
        let legacy = chosen.join(file_name(chat));
        if !folders.contains(&legacy) {
            folders.push(legacy);
        }
    }
    folders
}

/// A chat's folder in a download root: the account's folder first,
/// then the chat's name, as a path a file can live under on any
/// system.
fn download_folder(root: &Path, account: &str, chat: &str) -> PathBuf {
    root.join(account).join(file_name(chat))
}

/// `folder` with the message's date folder inside it, or `folder`
/// itself when the date cannot be read.
fn dated(folder: PathBuf, sent_at: i64) -> PathBuf {
    match date_folder_name(sent_at) {
        Some(date) => folder.join(date),
        None => folder,
    }
}

/// A message's date folder name, `YYYY-MM-DD` in local time, from
/// when it was sent in Unix seconds; nothing when that moment
/// cannot be read as a local date. Zero and before is no date at
/// all, not the first of January 1970.
fn date_folder_name(sent_at: i64) -> Option<String> {
    if sent_at <= 0 {
        return None;
    }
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

/// An account's download folders, the one downloads go into first and
/// the ones they may already be in after it: its account name while
/// one is known, else its phone number, with the number kept as a
/// place to look so what downloaded under it is still found once a
/// name is known.
pub(super) fn account_folders(name: Option<&str>, phone: Option<&str>) -> Vec<String> {
    let mut folders = Vec::new();
    for folder in [
        account_folder_name(name, phone),
        phone.and_then(phone_folder_name),
    ]
    .into_iter()
    .flatten()
    {
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    folders
}

/// [`account_folders`] once the connection names the account, keeping
/// the folders it went by before — an earlier name, or the number
/// alone — as places to look, so a rename orphans nothing.
fn updated_account_folders(
    before: &[String],
    name: Option<&str>,
    phone: Option<&str>,
) -> Vec<String> {
    let mut folders = account_folders(name, phone);
    for folder in before {
        if !folders.contains(folder) {
            folders.push(folder.clone());
        }
    }
    folders
}

/// An account's download folder name: its account name, made safe for
/// a path, while one is known and can name a folder; else its phone
/// number. Nothing while neither is known.
fn account_folder_name(name: Option<&str>, phone: Option<&str>) -> Option<String> {
    name.and_then(name_folder_name)
        .or_else(|| phone.and_then(phone_folder_name))
}

/// An account name as a folder name, or nothing when it holds no
/// character a folder name can keep (only spaces, dots or what a path
/// cannot hold), so the number names the folder instead.
fn name_folder_name(name: &str) -> Option<String> {
    let usable = name
        .chars()
        .any(|c| !c.is_control() && !c.is_whitespace() && c != '.' && !"/\\:*?\"<>|".contains(c));
    usable.then(|| file_name(name))
}

/// An account's download folder name from its phone number, however
/// it was written (`+55 11 98765-4321` or the address's digits): the
/// digits with their `+`, so every writing names the same folder.
fn phone_folder_name(raw: &str) -> Option<String> {
    let digits: String = raw.chars().filter(char::is_ascii_digit).collect();
    (!digits.is_empty()).then(|| format!("+{digits}"))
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

    #[test]
    fn lays_downloads_out_by_account_then_chat_then_date() {
        use chrono::TimeZone as _;

        let sent_at = Local
            .with_ymd_and_hms(2026, 12, 13, 9, 30, 0)
            .single()
            .expect("the test time exists")
            .timestamp();
        // A chosen folder holds the account's folder straight inside
        // it; the default root is YAYAChats in Downloads.
        let chosen = dated(
            download_folder(Path::new("/chosen"), "Mahmoud", "Family / home"),
            sent_at,
        );
        assert_eq!(
            chosen,
            Path::new("/chosen/Mahmoud/Family _ home/2026-12-13")
        );
        let default = default_root(Some(PathBuf::from("/home/ana/Downloads")), None)
            .expect("a Downloads folder was named");
        assert_eq!(default, Path::new("/home/ana/Downloads/YAYAChats"));
        let default = dated(
            download_folder(&default, "+260971234567", "Family"),
            sent_at,
        );
        assert_eq!(
            default,
            Path::new("/home/ana/Downloads/YAYAChats/+260971234567/Family/2026-12-13")
        );
        // No Downloads folder named: the home folder's Downloads.
        assert_eq!(
            default_root(None, Some(PathBuf::from("/home/ana"))),
            Some(PathBuf::from("/home/ana/Downloads/YAYAChats"))
        );
        assert_eq!(default_root(None, None), None);
        // No date known: the chat's folder itself, never 1970.
        let undated = dated(
            download_folder(Path::new("/chosen"), "Mahmoud", "Family"),
            0,
        );
        assert_eq!(undated, Path::new("/chosen/Mahmoud/Family"));
    }

    #[test]
    fn names_the_account_folder_by_name_else_number() {
        assert_eq!(
            account_folder_name(Some("Mahmoud / work"), Some("+260 97 123-4567")),
            Some("Mahmoud _ work".into())
        );
        assert_eq!(
            account_folder_name(None, Some("+260 97 123-4567")),
            Some("+260971234567".into())
        );
        // A name no folder can be called falls back to the number.
        assert_eq!(
            account_folder_name(Some("  ...  "), Some("260971234567")),
            Some("+260971234567".into())
        );
        assert_eq!(account_folder_name(Some("CON"), None), Some("CON_".into()));
        assert_eq!(account_folder_name(None, Some("")), None);
        assert_eq!(account_folder_name(None, None), None);
        // The number stays a place to look once a name is known, and
        // an earlier name stays one after a rename.
        assert_eq!(
            account_folders(Some("Mahmoud"), Some("+260971234567")),
            ["Mahmoud", "+260971234567"]
        );
        assert_eq!(
            updated_account_folders(
                &["Mahmoud".into(), "+260971234567".into()],
                Some("M. Ahmed"),
                Some("+260971234567"),
            ),
            ["M. Ahmed", "+260971234567", "Mahmoud"]
        );
        assert_eq!(account_folders(None, None), Vec::<String>::new());
    }

    #[test]
    fn looks_where_downloads_already_are() {
        use chrono::TimeZone as _;

        let sent_at = Local
            .with_ymd_and_hms(2026, 12, 13, 9, 30, 0)
            .single()
            .expect("the test time exists")
            .timestamp();
        let roots = vec![
            PathBuf::from("/chosen"),
            PathBuf::from("/home/ana/Downloads/YAYAChats"),
        ];
        let accounts = vec!["Mahmoud".to_owned(), "+260971234567".to_owned()];
        assert_eq!(
            candidate_folders(
                &roots,
                &accounts,
                "Family",
                sent_at,
                Some(Path::new("/chosen"))
            ),
            [
                PathBuf::from("/chosen/Mahmoud/Family/2026-12-13"),
                PathBuf::from("/chosen/+260971234567/Family/2026-12-13"),
                PathBuf::from("/home/ana/Downloads/YAYAChats/Mahmoud/Family/2026-12-13"),
                PathBuf::from("/home/ana/Downloads/YAYAChats/+260971234567/Family/2026-12-13"),
                PathBuf::from("/chosen/Mahmoud/Family"),
                PathBuf::from("/chosen/+260971234567/Family"),
                PathBuf::from("/home/ana/Downloads/YAYAChats/Mahmoud/Family"),
                PathBuf::from("/home/ana/Downloads/YAYAChats/+260971234567/Family"),
                // Before each account got its own folder, in the
                // chosen folder only.
                PathBuf::from("/chosen/Family"),
            ]
        );
        // With no folder chosen there is no pre-account layout to
        // look in: a folder beside the accounts in the default root
        // is another account's, never this chat's.
        let folders = candidate_folders(&roots[1..], &accounts, "Family", sent_at, None);
        assert!(
            !folders.contains(&PathBuf::from("/home/ana/Downloads/YAYAChats/Family")),
            "{folders:?}"
        );
    }
}
