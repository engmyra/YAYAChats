//! The media index kept inside the download (media) folder:
//! `yayachats-media-index.json`, one JSON object per line, appended
//! as files land. It outlives the database: on a new device with no
//! backup, choosing this folder at pairing relinks every indexed
//! file to its exact message bubble — message id, chat, sender,
//! time, relative path, name, size, SHA-256, kind and caption —
//! so a file WhatsApp has since expired still opens from disk.
//! Append-only: nothing already in the folder is overwritten, and
//! on read the last line for a message wins.

use std::collections::HashMap;
use std::io::{Read as _, Write as _};
use std::path::{Component, Path, PathBuf};

use sha2::{Digest as _, Sha256};

pub(super) const INDEX_NAME: &str = "yayachats-media-index.json";

/// One indexed file, as written.
pub(super) struct Entry {
    pub(super) message_id: String,
    pub(super) chat: String,
    pub(super) chat_title: String,
    pub(super) sender: String,
    /// Direction: `sender` is empty in one-to-one chats both
    /// ways, so it can never name Download vs Sent. `None` is a
    /// line written before this field; export asks the store.
    pub(super) from_me: Option<bool>,
    pub(super) sent_at: i64,
    /// Path relative to the media folder, `/`-joined on every OS.
    pub(super) path: String,
    pub(super) name: String,
    pub(super) size: u64,
    pub(super) sha256: String,
    pub(super) kind: String,
    pub(super) caption: String,
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if (ch as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out
}

/// One index line parsed in order, key by key, so text inside a
/// caption or title can never stand in for a later field.
fn parse(line: &str) -> HashMap<String, String> {
    let mut fields = HashMap::new();
    let mut rest = line.trim().strip_prefix('{').unwrap_or(line);
    loop {
        rest = rest.trim_start();
        let Some(after) = rest.strip_prefix('"') else {
            break;
        };
        let Some((key, after)) = take_string(after) else {
            break;
        };
        let Some(after) = after.trim_start().strip_prefix(':') else {
            break;
        };
        let after = after.trim_start();
        let (value, after) = if let Some(after) = after.strip_prefix('"') {
            match take_string(after) {
                Some(pair) => pair,
                None => break,
            }
        } else {
            let end = after
                .find(|ch: char| !ch.is_ascii_digit() && ch != '-')
                .unwrap_or(after.len());
            (after[..end].to_owned(), &after[end..])
        };
        fields.insert(key, value);
        match after.trim_start().strip_prefix(',') {
            Some(next) => rest = next,
            None => break,
        }
    }
    fields
}

/// The unescaped string starting at `rest` (just past its opening
/// quote) and what follows its closing quote.
fn take_string(rest: &str) -> Option<(String, &str)> {
    let mut out = String::new();
    let mut chars = rest.char_indices();
    while let Some((at, ch)) = chars.next() {
        match ch {
            '"' => return Some((out, &rest[at + 1..])),
            '\\' => match chars.next()?.1 {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                '/' => out.push('/'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'b' => out.push('\u{8}'),
                'f' => out.push('\u{c}'),
                'u' => {
                    let hex: String = chars.by_ref().take(4).map(|(_, ch)| ch).collect();
                    let code = u32::from_str_radix(&hex, 16).ok()?;
                    if (0xd800..0xdc00).contains(&code) {
                        let low: String = chars.by_ref().take(6).map(|(_, ch)| ch).collect();
                        let low = u32::from_str_radix(low.strip_prefix("\\u")?, 16).ok()?;
                        let code = 0x10000 + ((code - 0xd800) << 10) + (low - 0xdc00);
                        out.push(char::from_u32(code)?);
                    } else {
                        out.push(char::from_u32(code)?);
                    }
                }
                _ => return None,
            },
            ch => out.push(ch),
        }
    }
    None
}

pub(super) fn hash_file(path: &Path) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).ok()?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Some(
        hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect(),
    )
}

/// Appends `entry` to the index in `root`. Never rewrites or
/// truncates what is there; a failure only loses this line.
pub(super) fn append(root: &Path, entry: &Entry) {
    let line = format!(
        "{{\"message_id\":\"{}\",\"chat\":\"{}\",\"chat_title\":\"{}\",\
         \"sender\":\"{}\",\"from_me\":{},\"sent_at\":{},\"path\":\"{}\",\"name\":\"{}\",\
         \"size\":{},\"sha256\":\"{}\",\"kind\":\"{}\",\"caption\":\"{}\"}}\n",
        escape(&entry.message_id),
        escape(&entry.chat),
        escape(&entry.chat_title),
        escape(&entry.sender),
        entry.from_me.map_or(-1, i64::from),
        entry.sent_at,
        escape(&entry.path),
        escape(&entry.name),
        entry.size,
        escape(&entry.sha256),
        escape(&entry.kind),
        escape(&entry.caption),
    );
    let _ = std::fs::create_dir_all(root);
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join(INDEX_NAME))
    {
        let _ = file.write_all(line.as_bytes());
    }
}

/// Every entry in `root`'s index, last line per message winning:
/// what exporting the hashed cache to normal folders reads.
pub(super) fn read_entries(root: &Path) -> Vec<Entry> {
    let Ok(text) = std::fs::read_to_string(root.join(INDEX_NAME)) else {
        return Vec::new();
    };
    let mut by_id: HashMap<String, Entry> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for line in text.lines() {
        let fields = parse(line);
        let (Some(message_id), Some(path)) = (fields.get("message_id"), fields.get("path")) else {
            continue;
        };
        if Path::new(path)
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
        {
            continue;
        }
        if !by_id.contains_key(message_id) {
            order.push(message_id.clone());
        }
        by_id.insert(
            message_id.clone(),
            Entry {
                message_id: message_id.clone(),
                chat: fields.get("chat").cloned().unwrap_or_default(),
                chat_title: fields
                    .get("chat_title")
                    .cloned()
                    .unwrap_or_else(|| "Chat".to_owned()),
                sender: fields.get("sender").cloned().unwrap_or_default(),
                from_me: match fields.get("from_me").map(String::as_str) {
                    Some("1") => Some(true),
                    Some("0") => Some(false),
                    _ => None,
                },
                sent_at: fields
                    .get("sent_at")
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(0),
                path: path.clone(),
                name: fields
                    .get("name")
                    .cloned()
                    .unwrap_or_else(|| "file".to_owned()),
                size: fields
                    .get("size")
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(0),
                sha256: fields.get("sha256").cloned().unwrap_or_default(),
                kind: fields.get("kind").cloned().unwrap_or_default(),
                caption: fields.get("caption").cloned().unwrap_or_default(),
            },
        );
    }
    order
        .into_iter()
        .filter_map(|id| by_id.remove(&id))
        .collect()
}

/// Every indexed file in `root` that is still there and still
/// itself: relative path kept inside the folder (no `..`, no
/// absolute path), size matching when recorded, SHA-256 matching
/// when recorded. Returns message id to file, last line winning,
/// with how many lines were skipped as missing or changed.
pub(super) fn read_verified(root: &Path) -> (Vec<(String, PathBuf)>, usize) {
    let Ok(text) = std::fs::read_to_string(root.join(INDEX_NAME)) else {
        return (Vec::new(), 0);
    };
    let mut by_id: HashMap<String, (PathBuf, i64, String)> = HashMap::new();
    for line in text.lines() {
        let fields = parse(line);
        let (Some(message_id), Some(relative)) = (fields.get("message_id"), fields.get("path"))
        else {
            continue;
        };
        let (message_id, relative) = (message_id.clone(), relative.clone());
        let relative = Path::new(&relative);
        if relative
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
        {
            continue;
        }
        // Rebuilt component by component: the index joins with
        // `/` on every OS, and a path keeping them is one
        // Explorer's `/select,` refuses (it opens Desktop).
        let mut path = root.to_path_buf();
        for part in relative.components() {
            path.push(part.as_os_str());
        }
        by_id.insert(
            message_id,
            (
                path,
                fields
                    .get("size")
                    .and_then(|size| size.parse().ok())
                    .unwrap_or(0),
                fields.get("sha256").cloned().unwrap_or_default(),
            ),
        );
    }
    let mut kept = Vec::new();
    let mut skipped = 0;
    for (message_id, (path, size, sha256)) in by_id {
        let verified = path
            .metadata()
            .is_ok_and(|meta| meta.is_file() && (size <= 0 || meta.len() == size as u64))
            // Exact id, path and size stand: hashing every file
            // at start (thousands of small ones add up to the same
            // gigabytes) starved disk and delayed opening chats
            // after a restore. Only a size-less entry hashes.
            && (size > 0
                || sha256.is_empty()
                || hash_file(&path).as_deref() == Some(sha256.as_str()));
        if verified {
            kept.push((message_id, path));
        } else {
            skipped += 1;
        }
    }
    (kept, skipped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_round_trips_through_its_line() {
        let root = std::env::temp_dir().join(format!("yaya-index-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("chat")).expect("folder");
        std::fs::write(root.join("chat/a b.pdf"), b"hello").expect("file");
        let entry = Entry {
            message_id: "ABC\"1".into(),
            chat: "123@g.us".into(),
            chat_title: "Site \"A\" \\ north".into(),
            sender: "456@s.whatsapp.net".into(),
            from_me: Some(false),
            sent_at: 1_700_000_000,
            path: "chat/a b.pdf".into(),
            name: "a b.pdf".into(),
            size: 5,
            sha256: hash_file(&root.join("chat/a b.pdf")).expect("hash"),
            kind: "Document".into(),
            caption: "line\nbreak".into(),
        };
        append(&root, &entry);
        // A line escaping the folder is never followed.
        std::fs::write(
            root.join(INDEX_NAME),
            format!(
                "{}{{\"message_id\":\"EVIL\",\"path\":\"../outside\"}}\n",
                std::fs::read_to_string(root.join(INDEX_NAME)).expect("index")
            ),
        )
        .expect("rewrite");
        let (kept, skipped) = read_verified(&root);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].0, "ABC\"1");
        assert_eq!(skipped, 0);
        let _ = std::fs::remove_dir_all(&root);
    }
}
