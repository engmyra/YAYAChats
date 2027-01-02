//! Photo drafts: files staged in the send preview and kept for later,
//! with their captions and the chat they were meant for. The files are
//! copied under `drafts/<id>/` in the account's data folder, beside
//! `messages.db`, whose `photo_drafts` tables index them, so a draft
//! survives a restart and the originals may move or go away.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// How many staged-file drafts one chat keeps at most. A further
/// one is not saved at all — the ones kept stay — and the user is
/// warned, so nothing staged vanishes silently. Unsent text is
/// separate: one draft per chat, kept in the store's `drafts` table.
pub(crate) const MAX_DRAFTS_PER_CHAT: usize = 3;

/// Said when a staged draft cannot be kept because the chat
/// already holds [`MAX_DRAFTS_PER_CHAT`] of them. The save
/// answers with this text and the conversation shows it.
pub(crate) const DRAFT_LIMIT_WARNING: &str = "This chat already has 3 saved drafts, so this one will not be saved as a draft. Send or delete a saved draft first.";

/// One file of a photo draft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DraftFile {
    /// The name it had when staged, shown in the preview and sent.
    pub(crate) name: String,
    /// Its name inside the draft's folder: its place, then `name` made
    /// safe for every filesystem, so two files sharing a name keep both.
    pub(crate) stored: String,
    /// Its caption, empty for none.
    pub(crate) caption: String,
}

/// Files kept to send to one chat later.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PhotoDraft {
    pub(crate) id: String,
    /// The chat they were staged in.
    pub(crate) chat: String,
    /// When it was first saved, in Unix seconds.
    pub(crate) created_at: i64,
    /// When it last changed, in Unix seconds: every keeping stamps it,
    /// so the chat list orders the chat by it, as for a text draft.
    pub(crate) updated_at: i64,
    /// Every file goes as a document.
    pub(crate) as_document: bool,
    /// The one photo or video may be opened only once.
    pub(crate) view_once: bool,
    /// Each picture separately, not one album (fix607).
    pub(crate) separately: bool,
    pub(crate) files: Vec<DraftFile>,
}

impl PhotoDraft {
    /// Where its files live, under the drafts folder `root`.
    pub(crate) fn dir(&self, root: &Path) -> PathBuf {
        root.join(&self.id)
    }

    /// Its files on disk, in order, each with its caption and name.
    pub(crate) fn staged(&self, root: &Path) -> Vec<(PathBuf, String, String)> {
        let dir = self.dir(root);
        self.files
            .iter()
            .map(|file| {
                (
                    dir.join(&file.stored),
                    file.caption.clone(),
                    file.name.clone(),
                )
            })
            .collect()
    }

    /// What the chat list and the bar over the composer say of it: the
    /// first file's caption, else its name, with how many files wait
    /// when more than one does.
    pub(crate) fn preview(&self) -> String {
        let first = self.files.first();
        let label = first
            .map(|file| file.caption.trim())
            .filter(|caption| !caption.is_empty())
            .map_or_else(
                || first.map_or_else(String::new, |file| file.name.clone()),
                str::to_owned,
            );
        if self.files.len() > 1 {
            format!("{label} · {}", self.files.len())
        } else {
            label
        }
    }

    /// Whether every file is still on disk.
    pub(crate) fn whole(&self, root: &Path) -> bool {
        !self.files.is_empty() && self.staged(root).iter().all(|(path, _, _)| path.is_file())
    }
}

/// The drafts folder of the account whose store is at `store_path`.
pub(crate) fn drafts_dir(store_path: &Path) -> PathBuf {
    store_path
        .parent()
        .map_or_else(|| PathBuf::from("drafts"), |dir| dir.join("drafts"))
}

/// A fresh draft id: when, which process, and a count, so two drafts
/// saved in the same moment never share a folder.
pub(crate) fn new_id() -> String {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis());
    format!(
        "{millis}-{}-{}",
        std::process::id(),
        COUNT.fetch_add(1, Ordering::Relaxed)
    )
}

/// Copies `sources` (path and caption each) into `root/<id>/`, returning
/// what was kept. On any failure the folder goes again: a draft is
/// whole or it is not kept.
pub(crate) fn copy_in(
    root: &Path,
    id: &str,
    sources: &[(PathBuf, String)],
) -> std::io::Result<Vec<DraftFile>> {
    if sources.is_empty() || !plain_id(id) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "a photo draft needs files and a plain id",
        ));
    }
    let dir = root.join(id);
    std::fs::create_dir_all(&dir)?;
    let kept = (|| {
        let mut files = Vec::with_capacity(sources.len());
        for (place, (source, caption)) in sources.iter().enumerate() {
            let name = source.file_name().map_or_else(
                || "file".to_owned(),
                |name| name.to_string_lossy().into_owned(),
            );
            let stored = format!("{place}-{}", safe_name(&name));
            std::fs::copy(source, dir.join(&stored))?;
            files.push(DraftFile {
                name,
                stored,
                caption: caption.clone(),
            });
        }
        Ok(files)
    })();
    if kept.is_err() {
        let _ = std::fs::remove_dir_all(&dir);
    }
    kept
}

/// Keeps `sources` in the draft folder `root/<id>/`, updating a draft
/// already there in place: a source already in that folder stays where
/// it is (only its caption may have changed), the rest are copied in,
/// and files no longer staged are removed. This is what makes keeping
/// the draft on every change cheap after the first copy.
pub(crate) fn copy_in_replacing(
    root: &Path,
    id: &str,
    sources: &[(PathBuf, String)],
) -> std::io::Result<Vec<DraftFile>> {
    if sources.is_empty() || !plain_id(id) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "a photo draft needs files and a plain id",
        ));
    }
    let dir = root.join(id);
    std::fs::create_dir_all(&dir)?;
    let mut files = Vec::with_capacity(sources.len());
    for (place, (source, caption)) in sources.iter().enumerate() {
        let file_name = source.file_name().map_or_else(
            || "file".to_owned(),
            |name| name.to_string_lossy().into_owned(),
        );
        if source.parent() == Some(dir.as_path()) {
            // Already kept here: its stored name carries its old place
            // in front of the name it was staged under.
            let name = file_name
                .split_once('-')
                .filter(|(old, _)| old.bytes().all(|byte| byte.is_ascii_digit()))
                .map_or(file_name.as_str(), |(_, rest)| rest)
                .to_owned();
            files.push(DraftFile {
                name,
                stored: file_name,
                caption: caption.clone(),
            });
            continue;
        }
        let stored = format!("{place}-{}", safe_name(&file_name));
        let target = dir.join(&stored);
        if target != *source {
            std::fs::copy(source, &target)?;
        }
        files.push(DraftFile {
            name: file_name,
            stored,
            caption: caption.clone(),
        });
    }
    // Whatever was kept before and is staged no longer goes.
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let kept = files
                .iter()
                .any(|file| entry.file_name().to_string_lossy() == file.stored);
            if !kept {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    Ok(files)
}

/// Copies a draft's `files` (path and caption each) out to a folder of
/// their own in the temporary folder, under their own names again, so
/// the draft itself can be deleted before the copies are read to send.
pub(crate) fn copy_out(
    files: &[(PathBuf, Option<String>)],
) -> std::io::Result<Vec<(PathBuf, Option<String>)>> {
    let dir = std::env::temp_dir().join(format!("yayachats-draft-send-{}", new_id()));
    std::fs::create_dir_all(&dir)?;
    let mut copied = Vec::with_capacity(files.len());
    for (source, caption) in files {
        let name = source.file_name().map_or_else(
            || "file".to_owned(),
            |name| name.to_string_lossy().into_owned(),
        );
        // Back to the name it was staged under: the place copy_in put
        // in front of it comes off.
        let name = name
            .split_once('-')
            .filter(|(place, _)| place.bytes().all(|byte| byte.is_ascii_digit()))
            .map_or(name.as_str(), |(_, rest)| rest)
            .to_owned();
        let mut target = dir.join(&name);
        let mut suffix = 2;
        while target.exists() {
            target = dir.join(format!("{suffix}-{name}"));
            suffix += 1;
        }
        std::fs::copy(source, &target)?;
        copied.push((target, caption.clone()));
    }
    Ok(copied)
}

/// Forgets a draft's folder. One already gone is forgotten all the same.
pub(crate) fn remove(root: &Path, id: &str) {
    if !plain_id(id) {
        return;
    }
    match std::fs::remove_dir_all(root.join(id)) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => tracing::warn!(%error, "could not delete a photo draft's files"),
    }
}

/// Whether `id` is one plain folder name, never a path out of `root`.
pub(crate) fn plain_id(id: &str) -> bool {
    !id.is_empty()
        && id != "."
        && id != ".."
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

/// `name` with the characters some filesystem refuses taken out.
pub(crate) fn safe_name(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|letter| match letter {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            letter if letter.is_control() => '_',
            letter => letter,
        })
        .collect();
    let safe = safe.trim().trim_end_matches('.');
    if safe.is_empty() {
        "file".to_owned()
    } else {
        safe.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of its own for one test, removed when dropped.
    struct Folder(PathBuf);

    impl Folder {
        fn new(tag: &str) -> std::io::Result<Self> {
            let dir = std::env::temp_dir()
                .join(format!("natizap-photo-drafts-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir)?;
            Ok(Self(dir))
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn copies_files_in_with_captions_and_back_out_under_their_names() -> std::io::Result<()> {
        let folder = Folder::new("round-trip")?;
        let root = folder.0.join("drafts");
        // Two files sharing a name, in different folders.
        let mut sources = Vec::new();
        for (place, caption) in ["first", ""].iter().enumerate() {
            let dir = folder.0.join(format!("from-{place}"));
            std::fs::create_dir_all(&dir)?;
            let path = dir.join("photo 1.jpg");
            std::fs::write(&path, format!("jpeg-{place}"))?;
            sources.push((path, (*caption).to_owned()));
        }
        let files = copy_in(&root, "draft-1", &sources)?;
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].caption, "first");
        assert_ne!(files[0].stored, files[1].stored);
        let draft = PhotoDraft {
            id: "draft-1".to_owned(),
            chat: "a@s.whatsapp.net".to_owned(),
            created_at: 1,
            updated_at: 1,
            as_document: false,
            view_once: false,
            separately: false,
            files,
        };
        assert!(draft.whole(&root));
        let staged: Vec<(PathBuf, Option<String>)> = draft
            .staged(&root)
            .into_iter()
            .map(|(path, caption, _)| (path, Some(caption)))
            .collect();
        let out = copy_out(&staged)?;
        assert_eq!(std::fs::read(&out[0].0)?, b"jpeg-0");
        assert_eq!(std::fs::read(&out[1].0)?, b"jpeg-1");
        assert_eq!(
            out[0].0.file_name().unwrap().to_string_lossy(),
            "photo 1.jpg"
        );
        remove(&root, "draft-1");
        assert!(!draft.whole(&root));
        // Removing again, or a path out of the folder, does nothing.
        remove(&root, "draft-1");
        remove(&root, "../draft-1");
        Ok(())
    }

    #[test]
    fn updating_in_place_reuses_kept_files_and_drops_the_rest() -> std::io::Result<()> {
        let folder = Folder::new("replace")?;
        let root = folder.0.join("drafts");
        let one = folder.0.join("one.jpg");
        let two = folder.0.join("two.jpg");
        std::fs::write(&one, b"one")?;
        std::fs::write(&two, b"two")?;
        let kept = copy_in(
            &root,
            "draft-3",
            &[(one, "a".to_owned()), (two, String::new())],
        )?;
        // The same files, now staged from the draft's own folder, with
        // a caption changed and the second file removed.
        let staged = root.join("draft-3").join(&kept[0].stored);
        let updated = copy_in_replacing(&root, "draft-3", &[(staged, "b".to_owned())])?;
        assert_eq!(updated.len(), 1);
        assert_eq!(updated[0].name, "one.jpg");
        assert_eq!(updated[0].stored, kept[0].stored);
        assert_eq!(updated[0].caption, "b");
        assert!(!root.join("draft-3").join(&kept[1].stored).exists());
        Ok(())
    }

    #[test]
    fn a_missing_source_keeps_nothing() -> std::io::Result<()> {
        let folder = Folder::new("missing")?;
        let root = folder.0.join("drafts");
        let sources = vec![(folder.0.join("gone.jpg"), String::new())];
        assert!(copy_in(&root, "draft-2", &sources).is_err());
        assert!(!root.join("draft-2").exists());
        assert!(copy_in(&root, "../draft-2", &sources).is_err());
        Ok(())
    }
}
