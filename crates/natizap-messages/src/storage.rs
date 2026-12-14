//! What downloaded attachments take on disk, and freeing them: the
//! files the store records for messages, plus any others in this
//! account's folders in the download roots and natizap's own media
//! folder. Deleting a recorded file clears its recorded path (see
//! `MessageChange::MediaForgotten`), so its message shows as not
//! downloaded and can be fetched again; the message itself stays.
//!
//! A locked chat's files and what opens only once are counted in
//! the totals but kept out of the largest, duplicate and cleanup
//! lists, so they are never deleted as part of a sweep. A deleted
//! attachment is remembered as forgotten (see the store), so it
//! does not download again on its own and undo the cleanup; only
//! asking for it in its chat fetches it again.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use natizap_protocol::{ChatId, ContentKind};
use sha2::{Digest as _, Sha256};

use crate::store::MessageStore;

/// One downloaded file on disk.
#[derive(Debug, Clone)]
pub(crate) struct StoredFile {
    /// Where it is.
    pub(crate) path: PathBuf,
    /// Its size in bytes.
    pub(crate) size: u64,
    /// What it is, for the per-type totals.
    pub(crate) kind: FileKind,
    /// The chat it belongs to, when the store records it.
    pub(crate) chat: Option<ChatId>,
    /// That chat's name, or the download folder it was found in;
    /// locked chats are grouped under one unnamed heading.
    pub(crate) chat_title: String,
    /// The message it is the attachment of, when recorded.
    pub(crate) message_id: Option<String>,
    /// Its video or document still, deleted with it.
    pub(crate) poster: Option<PathBuf>,
    /// When its message was sent, or the file last changed for one
    /// no message records; Unix seconds. Cleanup counts from here.
    pub(crate) at: i64,
    /// Its chat is locked on this computer.
    pub(crate) locked: bool,
    /// It opens only once.
    pub(crate) view_once: bool,
}

impl StoredFile {
    /// Whether a sweep (duplicates, cleanup, largest) may take it:
    /// never a locked chat's file, never what opens only once.
    pub(crate) fn sweepable(&self) -> bool {
        !self.locked && !self.view_once
    }

    /// Its file name, for lists.
    pub(crate) fn name(&self) -> String {
        self.path.file_name().map_or_else(
            || self.path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        )
    }
}

/// What a stored file is, as the storage page groups it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum FileKind {
    Photos,
    Videos,
    Documents,
    Voice,
    Other,
}

impl FileKind {
    /// Every kind, in the page's order.
    pub(crate) const ALL: [Self; 5] = [
        Self::Photos,
        Self::Videos,
        Self::Documents,
        Self::Voice,
        Self::Other,
    ];

    /// Its heading on the page.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Photos => "Photos",
            Self::Videos => "Videos",
            Self::Documents => "Documents",
            Self::Voice => "Voice",
            Self::Other => "Other",
        }
    }

    fn of(kind: ContentKind) -> Self {
        match kind {
            ContentKind::Photo => Self::Photos,
            ContentKind::Video => Self::Videos,
            ContentKind::Document => Self::Documents,
            ContentKind::VoiceMessage | ContentKind::Audio => Self::Voice,
            _ => Self::Other,
        }
    }

    /// Guessed from a file name, for a file no message records.
    fn of_name(path: &Path) -> Self {
        let extension = path
            .extension()
            .map(|ext| ext.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        match extension.as_str() {
            "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp" | "heic" => Self::Photos,
            "mp4" | "mov" | "mkv" | "webm" | "3gp" => Self::Videos,
            "ogg" | "opus" | "mp3" | "m4a" | "aac" | "wav" | "flac" => Self::Voice,
            "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "zip" => {
                Self::Documents
            }
            _ => Self::Other,
        }
    }
}

/// One chat's stored files, for the per-chat list. `key` is what a
/// cleanup scoped to this chat matches: the chat's address, the
/// download folder's name, or empty for files no chat claims.
#[derive(Debug, Clone)]
pub(crate) struct ChatStorage {
    pub(crate) key: String,
    pub(crate) title: String,
    pub(crate) size: u64,
    pub(crate) count: usize,
    pub(crate) locked: bool,
}

/// Everything the scan found.
#[derive(Debug, Clone, Default)]
pub(crate) struct StorageReport {
    pub(crate) files: Vec<StoredFile>,
}

impl StorageReport {
    /// All of it, locked and view-once included.
    pub(crate) fn total(&self) -> u64 {
        self.files.iter().map(|file| file.size).sum()
    }

    /// Size and count for one kind.
    pub(crate) fn of_kind(&self, kind: FileKind) -> (u64, usize) {
        let files = self.files.iter().filter(|file| file.kind == kind);
        (files.clone().map(|file| file.size).sum(), files.count())
    }

    /// Per chat, largest first; locked chats as one unnamed row.
    pub(crate) fn by_chat(&self) -> Vec<ChatStorage> {
        let mut rows: HashMap<String, ChatStorage> = HashMap::new();
        for file in &self.files {
            let key = chat_key(file);
            let row = rows.entry(key.clone()).or_insert_with(|| ChatStorage {
                key,
                title: file.chat_title.clone(),
                size: 0,
                count: 0,
                locked: file.locked,
            });
            row.size += file.size;
            row.count += 1;
        }
        let mut rows: Vec<_> = rows.into_values().collect();
        rows.sort_by_key(|row| std::cmp::Reverse(row.size));
        rows
    }

    /// The largest sweepable files, largest first.
    pub(crate) fn largest(&self, count: usize) -> Vec<StoredFile> {
        let mut files: Vec<_> = self
            .files
            .iter()
            .filter(|file| file.sweepable())
            .cloned()
            .collect();
        files.sort_by_key(|file| std::cmp::Reverse(file.size));
        files.truncate(count);
        files
    }

    /// Files a cleanup would take: sweepable, older than `days`
    /// before `now` (Unix seconds), in the chat `key` names when
    /// given.
    pub(crate) fn cleanup(&self, days: i64, key: Option<&str>, now: i64) -> Vec<StoredFile> {
        let before = now - days * 24 * 3600;
        self.files
            .iter()
            .filter(|file| file.sweepable() && file.at < before)
            .filter(|file| key.is_none_or(|key| chat_key(file) == key))
            .cloned()
            .collect()
    }
}

/// What a cleanup scoped by chat matches `file` by.
pub(crate) fn chat_key(file: &StoredFile) -> String {
    if file.locked {
        return "locked".to_owned();
    }
    file.chat
        .as_ref()
        .map_or_else(|| file.chat_title.clone(), |chat| chat.as_str().to_owned())
}

/// Where the scan looks, besides the store itself.
#[derive(Debug, Clone)]
pub(crate) struct ScanRoots {
    /// natizap's own media folder.
    pub(crate) media_dir: PathBuf,
    /// The download roots: the folder in use (the chosen one, else
    /// `Downloads/YAYAChats`) and the other, where downloads may
    /// already be.
    pub(crate) download_roots: Vec<PathBuf>,
    /// This account's folders inside them, its name and number alike.
    pub(crate) account_folders: Vec<String>,
}

/// Scans the store at `store_path` and the folders in `roots`.
/// `titles` names chats by address; `locked` is every address the
/// locked chats go by. Runs off the UI thread: it stats every file.
pub(crate) fn scan(
    store_path: &Path,
    roots: &ScanRoots,
    titles: &HashMap<ChatId, String>,
    locked: &HashSet<ChatId>,
) -> StorageReport {
    let mut files: Vec<StoredFile> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    // The recorded files first: they know their chat and message.
    // One file can be recorded for several messages (a forward
    // shares it); it is counted once and deleting it clears every
    // recorded path to it.
    match MessageStore::open_reading(store_path).and_then(|store| store.stored_media()) {
        Ok(recorded) => {
            for record in recorded {
                let Ok(meta) = fs::metadata(&record.file) else {
                    continue; // Recorded but gone: nothing to free.
                };
                if !meta.is_file() || !seen.insert(record.file.clone()) {
                    continue;
                }
                let is_locked = locked.contains(&record.chat);
                files.push(StoredFile {
                    size: meta.len(),
                    kind: FileKind::of(record.kind),
                    chat_title: if is_locked {
                        "Locked chats".to_owned()
                    } else {
                        titles
                            .get(&record.chat)
                            .cloned()
                            .unwrap_or_else(|| record.chat.as_str().to_owned())
                    },
                    chat: Some(record.chat),
                    message_id: Some(record.id),
                    poster: record.poster,
                    at: record.sent_at,
                    locked: is_locked,
                    view_once: record.view_once,
                    path: record.file,
                });
            }
        }
        Err(error) => tracing::warn!(%error, "could not read the stored media"),
    }
    // Then whatever else sits in this account's folders in the
    // download roots: downloads whose message is gone, or files put
    // there by hand. Only this account's own folders are walked —
    // another account's folder beside them, named by its name or
    // number, is not this account's to count or delete, and neither
    // is a chat folder left from before each account got its own
    // folder, which cannot be told from another account's name
    // folder; files recorded for a message are counted above
    // wherever they are.
    for root in &roots.download_roots {
        for account in &roots.account_folders {
            walk(&root.join(account), true, &mut seen, &mut files);
        }
    }
    walk(&roots.media_dir, false, &mut seen, &mut files);
    StorageReport { files }
}

/// Adds the files under `dir` no message records. With `by_chat`,
/// `dir` holds one folder per chat and names them; without, the
/// files are natizap's own and no chat claims them. The derived
/// folders beside the attachments (thumbs, maps, stickers, status)
/// and video stills are not attachments and are left out.
fn walk(dir: &Path, by_chat: bool, seen: &mut HashSet<PathBuf>, files: &mut Vec<StoredFile>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if by_chat {
                walk_chat(&path, &name, seen, files);
            } else if !matches!(name.as_str(), "thumbs" | "maps" | "stickers" | "status") {
                walk(&path, false, seen, files);
            }
        } else if !by_chat {
            add_unrecorded(path, "Other files", seen, files);
        }
    }
}

fn walk_chat(dir: &Path, chat: &str, seen: &mut HashSet<PathBuf>, files: &mut Vec<StoredFile>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk_chat(&path, chat, seen, files);
        } else {
            add_unrecorded(path, chat, seen, files);
        }
    }
}

fn add_unrecorded(
    path: PathBuf,
    chat_title: &str,
    seen: &mut HashSet<PathBuf>,
    files: &mut Vec<StoredFile>,
) {
    if path
        .file_name()
        .is_some_and(|name| name.to_string_lossy().ends_with("-poster.jpg"))
    {
        return;
    }
    let Ok(meta) = fs::metadata(&path) else {
        return;
    };
    if !meta.is_file() || !seen.insert(path.clone()) {
        return;
    }
    let at = meta
        .modified()
        .ok()
        .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |since| i64::try_from(since.as_secs()).unwrap_or(0));
    files.push(StoredFile {
        size: meta.len(),
        kind: FileKind::of_name(&path),
        chat: None,
        chat_title: chat_title.to_owned(),
        message_id: None,
        poster: None,
        at,
        locked: false,
        view_once: false,
        path,
    });
}

/// Files with the same content: one is kept, the rest are copies.
#[derive(Debug, Clone)]
pub(crate) struct DuplicateGroup {
    pub(crate) size: u64,
    /// The copies, the one to keep first.
    pub(crate) files: Vec<StoredFile>,
}

impl DuplicateGroup {
    /// What deleting every copy but the first frees.
    pub(crate) fn waste(&self) -> u64 {
        self.size * u64::try_from(self.files.len().saturating_sub(1)).unwrap_or(0)
    }
}

/// How much hashing duplicates may do: only files sharing a size
/// are hashed at all, and past these the rest are left ungrouped
/// (`capped` says so) rather than reading a whole disk.
const MAX_HASHED_FILES: usize = 2_000;
const MAX_HASHED_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// Groups sweepable files by content. Runs off the UI thread.
pub(crate) fn duplicates(files: &[StoredFile]) -> (Vec<DuplicateGroup>, bool) {
    let mut by_size: HashMap<u64, Vec<&StoredFile>> = HashMap::new();
    for file in files
        .iter()
        .filter(|file| file.sweepable() && file.size > 0)
    {
        by_size.entry(file.size).or_default().push(file);
    }
    let mut groups = Vec::new();
    let (mut hashed_files, mut hashed_bytes, mut capped) = (0_usize, 0_u64, false);
    let mut sizes: Vec<_> = by_size
        .into_iter()
        .filter(|(_, files)| files.len() > 1)
        .collect();
    // The biggest waste first, so the cap spends itself there.
    sizes.sort_by_key(|(size, files)| {
        std::cmp::Reverse(size * u64::try_from(files.len()).unwrap_or(0))
    });
    for (size, candidates) in sizes {
        let mut by_hash: HashMap<Vec<u8>, Vec<StoredFile>> = HashMap::new();
        for file in candidates {
            if hashed_files >= MAX_HASHED_FILES || hashed_bytes + size > MAX_HASHED_BYTES {
                capped = true;
                continue;
            }
            hashed_files += 1;
            hashed_bytes += size;
            match hash(&file.path) {
                Some(digest) => by_hash.entry(digest).or_default().push(file.clone()),
                None => tracing::warn!(path = %file.path.display(), "could not hash a file"),
            }
        }
        for mut copies in by_hash.into_values().filter(|copies| copies.len() > 1) {
            copies.sort_by(|a, b| keep_first(a).cmp(&keep_first(b)));
            groups.push(DuplicateGroup {
                size,
                files: copies,
            });
        }
    }
    groups.sort_by_key(|group| std::cmp::Reverse(group.waste()));
    (groups, capped)
}

/// Which copy of a duplicated file is kept, best first: one in the
/// current `Download`/`Sent` layout over an older or stray folder,
/// then one a message records over an unrecorded stray (deleting
/// the recorded one would clear its message's path), then the
/// newest. The path breaks ties so the choice is stable.
fn keep_first(file: &StoredFile) -> (bool, bool, std::cmp::Reverse<i64>, PathBuf) {
    let in_layout = file
        .path
        .components()
        .any(|part| part.as_os_str() == "Download" || part.as_os_str() == "Sent");
    (
        !in_layout,
        file.message_id.is_none(),
        std::cmp::Reverse(file.at),
        file.path.clone(),
    )
}

fn hash(path: &Path) -> Option<Vec<u8>> {
    let mut file = fs::File::open(path).ok()?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).ok()?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Some(hasher.finalize().to_vec())
}

/// What a deletion did: how many files went, what that freed, how
/// many were already missing (gone before the deletion, freeing
/// nothing), the paths that are gone (deleted, or already
/// missing), and the ones that could not be deleted, with why. A
/// failure keeps its recorded path, so its message does not
/// download a second copy beside the file that stayed.
#[derive(Debug, Clone, Default)]
pub(crate) struct DeleteOutcome {
    pub(crate) deleted: usize,
    pub(crate) freed: u64,
    pub(crate) missing: usize,
    pub(crate) removed: Vec<PathBuf>,
    pub(crate) failures: Vec<(PathBuf, String)>,
}

/// Deletes `files` and their stills. Runs off the UI thread.
pub(crate) fn delete_files(files: &[StoredFile]) -> DeleteOutcome {
    let mut outcome = DeleteOutcome::default();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    for file in files {
        if !seen.insert(file.path.clone()) {
            continue;
        }
        match remove(&file.path) {
            Ok(()) => {
                outcome.deleted += 1;
                outcome.freed += file.size;
                outcome.removed.push(file.path.clone());
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                outcome.missing += 1;
                outcome.removed.push(file.path.clone());
            }
            Err(error) => {
                tracing::warn!(%error, path = %file.path.display(), "could not delete a file");
                outcome
                    .failures
                    .push((file.path.clone(), error.to_string()));
                continue;
            }
        }
        if let Some(poster) = &file.poster {
            let _ = remove(poster);
        }
    }
    outcome
}

/// Removes `path`, clearing a read-only mark first when that is
/// what refuses: on Windows a read-only file cannot be deleted
/// until the mark goes, and downloads copied or restored from
/// elsewhere often carry it.
fn remove(path: &Path) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) => {
            let readonly = fs::metadata(path).is_ok_and(|meta| meta.permissions().readonly());
            if !readonly {
                return Err(error);
            }
            let mut permissions = fs::metadata(path)?.permissions();
            #[allow(
                clippy::permissions_set_readonly_false,
                reason = "the user asked for this file to be deleted"
            )]
            permissions.set_readonly(false);
            fs::set_permissions(path, permissions)?;
            fs::remove_file(path)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored(path: PathBuf, size: u64) -> StoredFile {
        StoredFile {
            path,
            size,
            kind: FileKind::Photos,
            chat: None,
            chat_title: "Family".into(),
            message_id: None,
            poster: None,
            at: 0,
            locked: false,
            view_once: false,
        }
    }

    #[test]
    fn deleting_reports_what_went_what_was_missing_and_the_still() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("natizap-storage-{}", std::process::id()));
        std::fs::create_dir_all(&root)?;
        let kept = root.join("photo.jpg");
        let still = root.join("photo-poster.jpg");
        std::fs::write(&kept, b"12345")?;
        std::fs::write(&still, b"still")?;
        let mut with_still = stored(kept.clone(), 5);
        with_still.poster = Some(still.clone());
        let gone = stored(root.join("already-gone.jpg"), 99);

        let outcome = delete_files(&[with_still.clone(), gone, with_still]);

        assert_eq!(outcome.deleted, 1);
        assert_eq!(outcome.freed, 5);
        assert_eq!(outcome.missing, 1);
        assert_eq!(outcome.removed.len(), 2);
        assert!(outcome.failures.is_empty());
        assert!(!kept.exists());
        assert!(!still.exists());
        std::fs::remove_dir_all(&root)
    }

    #[test]
    fn duplicates_group_by_content_and_keep_the_layout_copy() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("natizap-duplicates-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let layout = root.join("Family").join("2026-12-14").join("Download");
        let stray = root.join("old");
        std::fs::create_dir_all(&layout)?;
        std::fs::create_dir_all(&stray)?;
        let kept = layout.join("photo.jpg");
        let extra = stray.join("photo (1).jpg");
        let different = stray.join("other.jpg");
        std::fs::write(&kept, b"same-bytes")?;
        std::fs::write(&extra, b"same-bytes")?;
        std::fs::write(&different, b"other-byte")?;
        let mut old_layout = stored(kept.clone(), 10);
        old_layout.at = 100;
        let mut new_stray = stored(extra, 10);
        new_stray.at = 200;
        new_stray.message_id = Some("recorded".into());
        let mut locked = stored(different, 10);
        locked.locked = true;

        let (groups, capped) = duplicates(&[new_stray, old_layout, locked]);

        assert!(!capped);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].files.len(), 2);
        assert_eq!(groups[0].files[0].path, kept);
        assert_eq!(groups[0].waste(), 10);
        std::fs::remove_dir_all(&root)
    }

    #[test]
    fn cleanup_takes_only_sweepable_files_older_than_asked() {
        let now = 200 * 24 * 3600;
        let mut old = stored(PathBuf::from("/old.jpg"), 10);
        old.at = now - 100 * 24 * 3600;
        let mut recent = stored(PathBuf::from("/recent.jpg"), 10);
        recent.at = now - 10 * 24 * 3600;
        let mut locked = stored(PathBuf::from("/locked.jpg"), 10);
        locked.at = old.at;
        locked.locked = true;
        let mut once = stored(PathBuf::from("/once.jpg"), 10);
        once.at = old.at;
        once.view_once = true;
        let report = StorageReport {
            files: vec![old, recent, locked, once],
        };
        let taken = report.cleanup(90, None, now);
        assert_eq!(taken.len(), 1);
        assert_eq!(taken[0].path, PathBuf::from("/old.jpg"));
    }
}
