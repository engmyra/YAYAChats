//! Where a channel post's file lives in a download root, laid out as
//! chat downloads are: the folder the user chose, or, with none
//! chosen, `YAYAChats` inside the system's Downloads folder; in
//! either, one folder per account (named by its account name, or its
//! phone number while no name is known), in it one per channel and
//! in that one per post date (`YYYY-MM-DD`, local). Files in the
//! older layouts — under the account's number, before date folders,
//! before each account got its own folder, in the other root, or in
//! natizap's own media folder — keep being found where they are.

use std::path::{Path, PathBuf};

use chrono::{Local, TimeZone as _};

/// The default download root: `YAYAChats` in the system's Downloads
/// folder — the known folder on Windows, `~/Downloads` on Linux and
/// macOS — or in the home folder's `Downloads` when the system names
/// no Downloads folder.
pub(crate) fn default_download_root() -> Option<PathBuf> {
    default_root(dirs::download_dir(), dirs::home_dir())
}

/// [`default_download_root`] from the folders the system named.
fn default_root(downloads: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
    downloads
        .map(|downloads| downloads.join("YAYAChats"))
        .or_else(|| home.map(|home| home.join("Downloads").join("YAYAChats")))
}

/// Whether `folder` is natizap's own media folder — `media`
/// inside the data folder `dir`, anything inside it, or another
/// account's or install's (`.../natizap/media`,
/// `.../accounts/<n>/media`) — and so can never be the chosen
/// download folder, however it got stored as the choice. The
/// messages crate drops such a choice at startup; reading it
/// afresh here must not bring it back.
pub(crate) fn is_own_media_folder(folder: &Path, dir: &Path) -> bool {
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
        .any(|pair| pair[0] == "natizap" && pair[1] == "media")
        || parts
            .windows(3)
            .any(|three| three[0] == "accounts" && three[2] == "media")
}

/// Every root a download may already be in, the one in use first:
/// choosing a folder, or stopping, does not orphan what the other
/// root holds.
pub(crate) fn download_roots(chosen: Option<&Path>) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for root in [
        chosen
            .filter(|folder| !is_own_media_folder(folder, Path::new("")))
            .map(Path::to_owned)
            .or_else(default_download_root),
        default_download_root(),
    ]
    .into_iter()
    .flatten()
    {
        if !roots.contains(&root) {
            roots.push(root);
        }
    }
    roots
}

/// Where a channel post's file lives in a download root: the
/// account's folder, then the channel's name, then the post's date,
/// then the file — as chat downloads are laid out. A date that
/// cannot be read keeps the channel's folder.
pub(crate) fn download_path(
    root: &Path,
    account: &str,
    channel: &str,
    sent_at: i64,
    file: &str,
) -> PathBuf {
    let folder = root.join(account).join(folder_name(channel));
    let folder = match date_folder_name(sent_at) {
        Some(date) => folder.join(date),
        None => folder,
    };
    folder.join(file)
}

/// Every place a channel post's file may already be, best first:
/// dated before undated, the root in use before the other, the
/// account's folder in use before its number and earlier names, then
/// where downloads went before each account got its own folder
/// (straight in the chosen folder; that layout never existed in the
/// default root, where a folder beside the accounts is another
/// account's), and natizap's own media folder last.
pub(crate) fn candidate_paths(
    roots: &[PathBuf],
    accounts: &[String],
    channel: &str,
    sent_at: i64,
    file: &str,
    chosen: Option<&Path>,
    internal: &Path,
) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for dated in [true, false] {
        for root in roots {
            for account in accounts {
                let path = if dated {
                    download_path(root, account, channel, sent_at, file)
                } else {
                    download_path(root, account, channel, 0, file)
                };
                if !paths.contains(&path) {
                    paths.push(path);
                }
            }
        }
    }
    if let Some(chosen) = chosen {
        let legacy = chosen.join(folder_name(channel)).join(file);
        if !paths.contains(&legacy) {
            paths.push(legacy);
        }
    }
    let internal = internal.join(file);
    if !paths.contains(&internal) {
        paths.push(internal);
    }
    paths
}

/// A post's date folder name, `YYYY-MM-DD` in local time, from when
/// it was sent in Unix seconds; nothing when that moment cannot be
/// read as a local date. Zero and before is no date at all, not the
/// first of January 1970.
fn date_folder_name(sent_at: i64) -> Option<String> {
    if sent_at <= 0 {
        return None;
    }
    Local
        .timestamp_opt(sent_at, 0)
        .single()
        .map(|sent| sent.format("%Y-%m-%d").to_string())
}

/// An account's download folders, the one downloads go into first and
/// the ones they may already be in after it: its account name while
/// one is known, else its phone number, with the number kept as a
/// place to look so what downloaded under it is still found once a
/// name is known.
pub(crate) fn account_folders(name: Option<&str>, phone: Option<&str>) -> Vec<String> {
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
pub(crate) fn updated_account_folders(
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
    usable.then(|| folder_name(name))
}

/// An account's download folder name from its phone number, however
/// it was written (`+55 11 98765-4321` or the address's digits): the
/// digits with their `+`, so every writing names the same folder.
fn phone_folder_name(raw: &str) -> Option<String> {
    let digits: String = raw.chars().filter(char::is_ascii_digit).collect();
    (!digits.is_empty()).then(|| format!("+{digits}"))
}

/// A channel's folder name: its name with what a path cannot hold
/// replaced, never empty, never a name Windows reserves for a
/// device, and short enough for the date folder and file under it.
pub(crate) fn folder_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let cleaned: String = cleaned
        .trim()
        .trim_matches('.')
        .trim()
        .chars()
        .take(80)
        .collect();
    let cleaned = cleaned.trim().trim_matches('.').trim();
    if cleaned.is_empty() {
        return "channel".to_owned();
    }
    let stem = cleaned
        .split('.')
        .next()
        .unwrap_or(cleaned)
        .to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit());
    if reserved {
        format!("{cleaned}_")
    } else {
        cleaned.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lays_downloads_out_by_account_then_channel_then_date() {
        let sent_at = Local
            .with_ymd_and_hms(2026, 12, 13, 9, 30, 0)
            .single()
            .expect("the test time exists")
            .timestamp();
        // A chosen folder holds the account's folder straight inside
        // it; the default root is YAYAChats in Downloads.
        assert_eq!(
            download_path(
                Path::new("/chosen"),
                "Mahmoud",
                "News / Daily",
                sent_at,
                "42-photo.jpg",
            ),
            Path::new("/chosen/Mahmoud/News _ Daily/2026-12-13/42-photo.jpg")
        );
        let default = default_root(Some(PathBuf::from("/home/ana/Downloads")), None)
            .expect("a Downloads folder was named");
        assert_eq!(default, Path::new("/home/ana/Downloads/YAYAChats"));
        assert_eq!(
            download_path(&default, "+260971234567", "News", sent_at, "42-photo.jpg"),
            Path::new("/home/ana/Downloads/YAYAChats/+260971234567/News/2026-12-13/42-photo.jpg")
        );
        // No Downloads folder named: the home folder's Downloads.
        assert_eq!(
            default_root(None, Some(PathBuf::from("/home/ana"))),
            Some(PathBuf::from("/home/ana/Downloads/YAYAChats"))
        );
        assert_eq!(default_root(None, None), None);
        // No date known: the channel's folder itself, never 1970.
        assert_eq!(
            download_path(Path::new("/chosen"), "Mahmoud", "News", 0, "42-photo.jpg"),
            Path::new("/chosen/Mahmoud/News/42-photo.jpg")
        );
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
            candidate_paths(
                &roots,
                &accounts,
                "News",
                sent_at,
                "42-photo.jpg",
                Some(Path::new("/chosen")),
                Path::new("/data/media/channels/News"),
            ),
            [
                PathBuf::from("/chosen/Mahmoud/News/2026-12-13/42-photo.jpg"),
                PathBuf::from("/chosen/+260971234567/News/2026-12-13/42-photo.jpg"),
                PathBuf::from("/home/ana/Downloads/YAYAChats/Mahmoud/News/2026-12-13/42-photo.jpg"),
                PathBuf::from(
                    "/home/ana/Downloads/YAYAChats/+260971234567/News/2026-12-13/42-photo.jpg"
                ),
                PathBuf::from("/chosen/Mahmoud/News/42-photo.jpg"),
                PathBuf::from("/chosen/+260971234567/News/42-photo.jpg"),
                PathBuf::from("/home/ana/Downloads/YAYAChats/Mahmoud/News/42-photo.jpg"),
                PathBuf::from("/home/ana/Downloads/YAYAChats/+260971234567/News/42-photo.jpg"),
                // Before each account got its own folder, then
                // natizap's own media folder.
                PathBuf::from("/chosen/News/42-photo.jpg"),
                PathBuf::from("/data/media/channels/News/42-photo.jpg"),
            ]
        );
        // With no folder chosen there is no pre-account layout to
        // look in: a folder beside the accounts in the default root
        // is another account's, never this channel's.
        let paths = candidate_paths(
            &roots[1..],
            &accounts,
            "News",
            sent_at,
            "42-photo.jpg",
            None,
            Path::new("/data/media/channels/News"),
        );
        assert!(
            !paths.contains(&PathBuf::from(
                "/home/ana/Downloads/YAYAChats/News/42-photo.jpg"
            )),
            "{paths:?}"
        );
    }
}
