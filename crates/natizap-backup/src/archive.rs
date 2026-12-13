//! A backup file: the data folder as a gzipped tar, encrypted with age to
//! the backup key. Databases go in as snapshots, so a backup taken while
//! natizap writes to them is still consistent.

use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read as _, Write};
use std::path::{Component, Path, PathBuf};

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;

use crate::BackupError;
use crate::key::{BackupKey, Lock};

/// The entry that marks a tar as natizap's backup and says where it came
/// from.
const MANIFEST: &str = "natizap-backup";
/// The format of the files this version writes.
const FORMAT: u32 = 1;
/// Where a restore is unpacked while it is read, and where it waits once
/// whole for natizap to start again.
pub(crate) const UNPACKING: &str = "restore.partial";
pub(crate) const PENDING: &str = "restore.pending";
/// Where the accounts added after the first keep their data.
const ACCOUNTS: &str = "accounts";

/// What is left out of a backup, by name at the top of the data folder or
/// of an account's folder in it: the link's keys, which belong to this
/// one computer, and what natizap fetches or builds again by itself.
const LEFT_OUT: &[&str] = &[
    "session.db",
    "natizap.lock",
    "natizap.port",
    "updates",
    "models",
    "icons",
    "avatars",
    UNPACKING,
    PENDING,
];

/// Writes a backup of `data_dir` to `out`, readable only with the key
/// `lock` belongs to; photos, videos and documents only when `media`.
/// Returns its size in bytes.
pub(crate) fn pack(
    data_dir: &Path,
    out: &Path,
    lock: &Lock,
    media: bool,
) -> Result<u64, BackupError> {
    let partial = out.with_extension("partial");
    let written = write_archive(data_dir, &partial, lock, media).and_then(|()| {
        fs::rename(&partial, out).map_err(|error| BackupError::io(out, error))?;
        fs::metadata(out)
            .map(|metadata| metadata.len())
            .map_err(|error| BackupError::io(out, error))
    });
    if written.is_err() {
        // Half a backup restores nothing; it only takes room.
        let _ = fs::remove_file(&partial);
    }
    written
}

fn write_archive(
    data_dir: &Path,
    partial: &Path,
    lock: &Lock,
    media: bool,
) -> Result<(), BackupError> {
    let file = File::create(partial).map_err(|error| BackupError::io(partial, error))?;
    let sealed = lock.seal(BufWriter::new(file))?;
    let mut tar = tar::Builder::new(GzEncoder::new(sealed, Compression::fast()));
    let manifest = format!("format={FORMAT}\ndata_dir={}\n", data_dir.display());
    let mut header = tar::Header::new_gnu();
    header.set_size(manifest.len() as u64);
    header.set_mode(0o600);
    header.set_cksum();
    tar.append_data(&mut header, MANIFEST, manifest.as_bytes())
        .map_err(|error| BackupError::io(partial, error))?;
    let snapshots = Snapshots::new()?;
    add_dir(&mut tar, data_dir, Path::new(""), media, &snapshots)?;
    let gzip = tar
        .into_inner()
        .map_err(|error| BackupError::io(partial, error))?;
    let sealed = gzip
        .finish()
        .map_err(|error| BackupError::io(partial, error))?;
    let mut buffered = sealed
        .finish()
        .map_err(|error| BackupError::io(partial, error))?;
    buffered
        .flush()
        .map_err(|error| BackupError::io(partial, error))?;
    buffered
        .get_ref()
        .sync_all()
        .map_err(|error| BackupError::io(partial, error))
}

/// Adds what `dir`, at `relative` in the data folder, holds.
fn add_dir<W: Write>(
    tar: &mut tar::Builder<W>,
    dir: &Path,
    relative: &Path,
    media: bool,
    snapshots: &Snapshots,
) -> Result<(), BackupError> {
    let entries = fs::read_dir(dir).map_err(|error| BackupError::io(dir, error))?;
    for entry in entries {
        let entry = entry.map_err(|error| BackupError::io(dir, error))?;
        let path = entry.path();
        let inside = relative.join(entry.file_name());
        if !kept(&inside, media) {
            continue;
        }
        let kind = entry
            .file_type()
            .map_err(|error| BackupError::io(&path, error))?;
        if kind.is_dir() {
            add_dir(tar, &path, &inside, media, snapshots)?;
        } else if kind.is_file() {
            let add = |tar: &mut tar::Builder<W>, from: &Path| {
                tar.append_path_with_name(from, &inside)
                    .map_err(|error| BackupError::io(from, error))
            };
            if is_database(&path) {
                let snapshot = snapshots.take(&path)?;
                add(tar, &snapshot)?;
                let _ = fs::remove_file(&snapshot);
            } else {
                add(tar, &path)?;
            }
        }
    }
    Ok(())
}

/// Whether the backup keeps what lies at `relative` in the data folder.
fn kept(relative: &Path, media: bool) -> bool {
    let name = relative.to_string_lossy();
    // A database's journal is folded into its snapshot.
    if name.ends_with("-wal") || name.ends_with("-shm") || name.ends_with(".partial") {
        return false;
    }
    let mut parts = relative.components();
    let Some(Component::Normal(top)) = parts.next() else {
        return false;
    };
    if LEFT_OUT.iter().any(|left| top == *left) {
        return false;
    }
    // Each account after the first keeps its data in a folder of its own,
    // laid out as the data folder is.
    if top == ACCOUNTS {
        return match parts.next() {
            None => true,
            Some(Component::Normal(_)) => {
                parts.as_path().as_os_str().is_empty() || kept(parts.as_path(), media)
            }
            Some(_) => false,
        };
    }
    if top == "media" {
        return match parts.next() {
            // Small copies, drawn again from the files.
            Some(Component::Normal(sub)) if sub == "thumbs" => false,
            // The favorite stickers' own files: the phone sends them once.
            Some(Component::Normal(sub)) if sub == "stickers" => true,
            _ => media,
        };
    }
    true
}

fn is_database(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension == "db")
}

/// A scratch folder for databases' snapshots, gone with it.
struct Snapshots(PathBuf);

impl Snapshots {
    fn new() -> Result<Self, BackupError> {
        let dir = std::env::temp_dir().join(format!("natizap-backup-{}", std::process::id()));
        fs::create_dir_all(&dir).map_err(|error| BackupError::io(&dir, error))?;
        Ok(Self(dir))
    }

    /// A consistent copy of the database at `path`, journal folded in,
    /// taken while others may be writing to it.
    fn take(&self, path: &Path) -> Result<PathBuf, BackupError> {
        let snapshot = self.0.join(path.file_name().unwrap_or_default());
        let _ = fs::remove_file(&snapshot);
        let database = rusqlite::Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|error| BackupError::database(path, error))?;
        database
            .execute("VACUUM INTO ?1", [snapshot.to_string_lossy()])
            .map_err(|error| BackupError::database(path, error))?;
        Ok(snapshot)
    }
}

impl Drop for Snapshots {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Opens the backup at `backup` with `key` and unpacks it beside the data
/// in `data_dir`, where it waits for natizap to start again: the stores
/// are open while it runs.
pub(crate) fn unpack(backup: &Path, key: &BackupKey, data_dir: &Path) -> Result<(), BackupError> {
    let unpacking = data_dir.join(UNPACKING);
    let _ = fs::remove_dir_all(&unpacking);
    fs::create_dir_all(&unpacking).map_err(|error| BackupError::io(&unpacking, error))?;
    let unpacked = File::open(backup)
        .map_err(|error| BackupError::io(backup, error))
        .and_then(|file| key.open(BufReader::new(file)))
        .and_then(|opened| {
            tar::Archive::new(GzDecoder::new(opened))
                .unpack(&unpacking)
                .map_err(|_| BackupError::Damaged)
        })
        .and_then(|()| {
            let mut manifest = String::new();
            File::open(unpacking.join(MANIFEST))
                .and_then(|mut file| file.read_to_string(&mut manifest))
                .map_err(|_| BackupError::NotABackup)?;
            Manifest::parse(&manifest).ok_or(BackupError::NotABackup)?;
            Ok(())
        });
    if let Err(error) = unpacked {
        let _ = fs::remove_dir_all(&unpacking);
        return Err(error);
    }
    let pending = data_dir.join(PENDING);
    let _ = fs::remove_dir_all(&pending);
    fs::rename(&unpacking, &pending).map_err(|error| BackupError::io(&pending, error))
}

/// What a backup says about itself.
struct Manifest {
    /// The data folder it was taken from, which the databases' paths to
    /// files start with.
    data_dir: PathBuf,
}

impl Manifest {
    fn parse(text: &str) -> Option<Self> {
        let mut format = None;
        let mut data_dir = None;
        for (key, value) in text.lines().filter_map(|line| line.split_once('=')) {
            match key {
                "format" => format = value.parse::<u32>().ok(),
                "data_dir" => data_dir = Some(PathBuf::from(value)),
                _ => {}
            }
        }
        // A newer format may hold what this version cannot place.
        format.filter(|format| *format <= FORMAT)?;
        Some(Self {
            data_dir: data_dir?,
        })
    }
}

/// Puts a restore unpacked before natizap last ended in place of the data
/// in `data_dir`, before any store opens. The link's keys stay. Returns
/// whether there was one.
pub(crate) fn finish(data_dir: &Path) -> Result<bool, BackupError> {
    let pending = data_dir.join(PENDING);
    if !pending.is_dir() {
        return Ok(false);
    }
    let manifest = fs::read_to_string(pending.join(MANIFEST))
        .ok()
        .as_deref()
        .and_then(Manifest::parse)
        .ok_or(BackupError::NotABackup)?;
    let _ = fs::remove_file(pending.join(MANIFEST));
    let mut databases = Vec::new();
    let entries = fs::read_dir(&pending).map_err(|error| BackupError::io(&pending, error))?;
    for entry in entries {
        let entry = entry.map_err(|error| BackupError::io(&pending, error))?;
        place(
            &entry.path(),
            &data_dir.join(entry.file_name()),
            &mut databases,
        )?;
    }
    if manifest.data_dir != data_dir {
        for database in &databases {
            crate::paths::moved(database, &manifest.data_dir, data_dir)?;
        }
    }
    // A settings import stages its chat state beside the files; it goes
    // into the databases now that they are in place. Failing that must
    // not undo the files already restored.
    if let Err(error) = crate::settings_zip::apply_state(data_dir) {
        tracing::error!(%error, "could not apply the imported settings state");
    }
    fs::remove_dir_all(&pending).map_err(|error| BackupError::io(&pending, error))?;
    Ok(true)
}

/// Moves `from` to `to`; folders merge, so files downloaded since the
/// backup stay. What `to` already holds is first moved aside and only
/// dropped once the restored file is in place, so a failure between
/// leaves the original whole instead of gone. A database's journal
/// moves aside with it and goes the same way.
/// The databases placed are added to `databases`.
fn place(from: &Path, to: &Path, databases: &mut Vec<PathBuf>) -> Result<(), BackupError> {
    if from.is_dir() && (to.is_dir() || !to.exists()) {
        fs::create_dir_all(to).map_err(|error| BackupError::io(to, error))?;
        let entries = fs::read_dir(from).map_err(|error| BackupError::io(from, error))?;
        for entry in entries {
            let entry = entry.map_err(|error| BackupError::io(from, error))?;
            place(&entry.path(), &to.join(entry.file_name()), databases)?;
        }
        return Ok(());
    }
    // Everything the swap sets aside, as (aside, original) pairs.
    let mut aside: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut set_aside = |path: &Path, aside: &mut Vec<(PathBuf, PathBuf)>| {
        if !path.exists() {
            return Ok(());
        }
        let mut name = path.as_os_str().to_owned();
        name.push(".restore-aside");
        let kept = PathBuf::from(name);
        // A leftover from a restore that died mid-swap is ours alone.
        if kept.is_dir() {
            let _ = fs::remove_dir_all(&kept);
        } else {
            let _ = fs::remove_file(&kept);
        }
        fs::rename(path, &kept).map_err(|error| BackupError::io(path, error))?;
        aside.push((kept, path.to_owned()));
        Ok::<(), BackupError>(())
    };
    let placed = (|| {
        set_aside(to, &mut aside)?;
        if is_database(to) {
            // The journal belongs to the database being replaced: it
            // must not be read against the restored one.
            for journal in ["-wal", "-shm"] {
                let mut name = to.as_os_str().to_owned();
                name.push(journal);
                set_aside(&PathBuf::from(name), &mut aside)?;
            }
        }
        fs::rename(from, to).map_err(|error| BackupError::io(to, error))
    })();
    match placed {
        Ok(()) => {
            for (kept, _) in &aside {
                if kept.is_dir() {
                    let _ = fs::remove_dir_all(kept);
                } else {
                    let _ = fs::remove_file(kept);
                }
            }
            if is_database(to) {
                databases.push(to.to_owned());
            }
            Ok(())
        }
        Err(error) => {
            // Put the original back exactly as it was.
            for (kept, original) in aside.iter().rev() {
                let _ = fs::rename(kept, original);
            }
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept_names(names: &[&str], media: bool) -> Vec<String> {
        names
            .iter()
            .filter(|name| kept(Path::new(name), media))
            .map(ToString::to_string)
            .collect()
    }

    #[test]
    fn leaves_out_the_link_journals_and_what_natizap_rebuilds() {
        let names = [
            "messages.db",
            "messages.db-wal",
            "session.db",
            "session.db-wal",
            "themes.conf",
            "models/ggml.bin",
            "media/A.jpg",
            "media/thumbs/A.jpg",
            "media/stickers/B.webp",
            "natizap.port",
            "accounts/2/session.db",
            "accounts/2/chats.db",
            "accounts/2/media/thumbs/C.jpg",
        ];
        assert_eq!(
            kept_names(&names, true),
            [
                "messages.db",
                "themes.conf",
                "media/A.jpg",
                "media/stickers/B.webp",
                "accounts/2/chats.db"
            ]
        );
        assert_eq!(
            kept_names(&names, false),
            [
                "messages.db",
                "themes.conf",
                "media/stickers/B.webp",
                "accounts/2/chats.db"
            ]
        );
    }

    #[test]
    fn reads_only_manifests_it_knows() {
        assert!(Manifest::parse("format=1\ndata_dir=/a\n").is_some());
        assert!(Manifest::parse("format=2\ndata_dir=/a\n").is_none());
        assert!(Manifest::parse("data_dir=/a\n").is_none());
    }

    #[test]
    fn a_failed_place_keeps_the_original() -> Result<(), Box<dyn std::error::Error>> {
        let root = std::env::temp_dir().join(format!("natizap-place-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root)?;
        let database = root.join("messages.db");
        fs::write(&database, b"original")?;
        fs::write(root.join("messages.db-wal"), b"journal")?;
        let mut databases = Vec::new();
        // The restored file is not there: the swap fails after the
        // original was set aside, and it must come back whole.
        assert!(place(&root.join("missing.db"), &database, &mut databases).is_err());
        assert_eq!(fs::read(&database)?, b"original");
        assert_eq!(fs::read(root.join("messages.db-wal"))?, b"journal");
        assert!(databases.is_empty());
        // A place that works drops the aside and the old journal.
        let restored = root.join("restored.db");
        fs::write(&restored, b"restored")?;
        place(&restored, &database, &mut databases)?;
        assert_eq!(fs::read(&database)?, b"restored");
        assert!(!root.join("messages.db-wal").exists());
        assert!(!root.join("messages.db.restore-aside").exists());
        assert_eq!(databases, [database]);
        let _ = fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn restores_into_another_folder_keeping_its_link() -> Result<(), Box<dyn std::error::Error>> {
        let root = std::env::temp_dir().join(format!("natizap-archive-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (old, new) = (root.join("old"), root.join("new"));
        fs::create_dir_all(old.join("media"))?;
        fs::create_dir_all(&new)?;
        let database = rusqlite::Connection::open(old.join("messages.db"))?;
        database.execute_batch("PRAGMA journal_mode = WAL; CREATE TABLE m (file TEXT);")?;
        database.execute(
            "INSERT INTO m VALUES (?1)",
            [old.join("media").join("a.jpg").to_string_lossy()],
        )?;
        fs::write(old.join("media").join("a.jpg"), b"jpeg")?;
        fs::write(old.join("themes.conf"), b"theme=Nord\n")?;
        fs::write(old.join("session.db"), b"old keys")?;
        let second = Path::new(ACCOUNTS).join("2");
        fs::create_dir_all(old.join(&second))?;
        rusqlite::Connection::open(old.join(&second).join("chats.db"))?.execute_batch(&format!(
            "CREATE TABLE c (file TEXT); INSERT INTO c VALUES ('{}');",
            old.join(&second).join("a.jpg").to_string_lossy()
        ))?;
        fs::write(old.join(&second).join("session.db"), b"second keys")?;
        fs::write(new.join("session.db"), b"new keys")?;
        fs::write(new.join("themes.conf"), b"theme=Light\n")?;

        let (key, lock) = BackupKey::generate();
        let backup = root.join("one.natizap-backup");
        // Written while the store is open, its last write still in the journal.
        pack(&old, &backup, &lock, true)?;
        drop(database);
        let (wrong, _) = BackupKey::generate();
        assert!(matches!(
            unpack(&backup, &wrong, &new),
            Err(BackupError::WrongKey)
        ));
        assert!(!finish(&new)?, "nothing waits after a failed restore");

        unpack(&backup, &key, &new)?;
        assert!(finish(&new)?);
        assert_eq!(fs::read(new.join("session.db"))?, b"new keys");
        assert_eq!(fs::read(new.join("themes.conf"))?, b"theme=Nord\n");
        assert_eq!(fs::read(new.join("media").join("a.jpg"))?, b"jpeg");
        let file: String = rusqlite::Connection::open(new.join("messages.db"))?.query_row(
            "SELECT file FROM m",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(file, new.join("media").join("a.jpg").to_string_lossy());
        assert!(!new.join(&second).join("session.db").exists());
        let file: String = rusqlite::Connection::open(new.join(&second).join("chats.db"))?
            .query_row("SELECT file FROM c", [], |row| row.get(0))?;
        assert_eq!(file, new.join(&second).join("a.jpg").to_string_lossy());
        assert!(!new.join(PENDING).exists());
        let _ = fs::remove_dir_all(&root);
        Ok(())
    }
}
