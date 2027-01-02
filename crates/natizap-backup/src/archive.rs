//! A backup file: a gzipped tar sealed with age, of one of two kinds.
//! A full backup is the whole data folder — every account, messages,
//! media, recordings, models, settings — and the download folder
//! (`Downloads/YAYAChats`, or the folder chosen instead), where chat
//! media actually lives under account, chat and date, with only the login keys,
//! this computer's cloud tokens and restore staging left out, so
//! restoring asks to link again. A settings (light) backup is the
//! settings entries alone (see `settings_zip::collect`), with no
//! message or media databases. Databases go in as snapshots, so a
//! backup taken while natizap writes to them is still consistent.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;

use crate::BackupError;
use crate::key::{Opener, Sealer};
use crate::preferences::Kind;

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
/// Where the download folders ride in a full backup, one numbered
/// folder per root packed, their account/chat/date shape kept.
const DOWNLOADS: &str = "yayachats-downloads";
/// Where the restore media-folder choice waits for the restart that
/// puts the restore in place: `default`, or the folder picked.
// fix555 SQLCipher key: random 32-byte key in messages.db.key,
// DPAPI-protected for this Windows account; backup packs it raw
// (RAW1:) inside the password-sealed archive, restore rewraps.
pub(crate) fn db_key(path: &Path) -> rusqlite::Result<String> {
    let key_path = path.with_extension("db.key");
    if let Ok(bytes) = std::fs::read(&key_path) {
        if let Some(raw) = bytes.strip_prefix(b"RAW1:") {
            let hex = String::from_utf8_lossy(raw).trim().to_owned();
            let _ = std::fs::write(&key_path, dpapi_protect(hex.as_bytes()));
            return Ok(hex);
        }
        if let Some(raw) = dpapi_unprotect(&bytes) {
            return Ok(String::from_utf8_lossy(&raw).trim().to_owned());
        }
        // Non-Windows/dev: raw hex file.
        let text = String::from_utf8_lossy(&bytes).trim().to_owned();
        if text.len() == 64 && text.chars().all(|c| c.is_ascii_hexdigit()) { return Ok(text); }
        return Err(rusqlite::Error::ToSqlConversionFailure(Box::new(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "messages.db.key cannot be unprotected for this Windows account"))));
    }
    let mut raw = [0u8; 32];
    getrandom::fill(&mut raw).map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(std::io::Error::other(e.to_string()))))?;
    let hex: String = raw.iter().map(|b| format!("{b:02x}")).collect();
    if let Some(parent) = key_path.parent() { let _ = std::fs::create_dir_all(parent); }
    std::fs::write(&key_path, dpapi_protect(hex.as_bytes()))
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    Ok(hex)
}
// fix559b: a plaintext store still carries the SQLite header; an
// encrypted SQLCipher store (random salt) and a new empty file do not.
fn is_plaintext(path: &Path) -> bool {
    use std::io::Read;
    let mut header = [0u8; 16];
    std::fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut header))
        .is_ok_and(|()| &header == b"SQLite format 3\0")
}
pub(crate) fn apply_key(connection: &rusqlite::Connection, path: &Path) -> rusqlite::Result<()> {
    // Plaintext store not converted yet (read-only opens, backup
    // snapshot): readable as-is; MessageStore::open converts it
    // with sqlcipher_export() (fix559b). PRAGMA rekey cannot encrypt
    // a plaintext database, it only rekeys an encrypted one.
    if is_plaintext(path) {
        return Ok(());
    }
    let key = db_key(path)?;
    connection.execute_batch(&format!("PRAGMA key = \"x'{key}'\";"))?;
    // Wrong key or corrupt store: fail here instead of opening empty.
    connection.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get::<_, i64>(0))?;
    Ok(())
}
// fix556: safe windows-dpapi crate; workspace forbids unsafe.
fn dpapi_protect(data: &[u8]) -> Vec<u8> {
    #[cfg(windows)] { windows_dpapi::encrypt_data(data, windows_dpapi::Scope::User, None).unwrap_or_else(|_| data.to_vec()) }
    #[cfg(not(windows))] { data.to_vec() }
}
fn dpapi_unprotect(data: &[u8]) -> Option<Vec<u8>> {
    #[cfg(windows)] { windows_dpapi::decrypt_data(data, windows_dpapi::Scope::User, None).ok() }
    #[cfg(not(windows))] { Some(data.to_vec()) }
}

pub(crate) const RESTORE_MEDIA: &str = "restore-media-folder.txt";
/// Inside the staged restore: media already extracted direct to the
/// chosen folder at unpack time, as `files bytes`. Its presence tells
/// the restart placement the media is already there (no staged copy,
/// no second space for a big backup), so it only rewrites stored
/// paths to the chosen folder and logs the summary.
const DIRECT_MEDIA: &str = "restore-media-direct.txt";

/// What is left out of a full backup, by name at the top of the data
/// folder or of an account's folder in it: the link's keys (restoring
/// links again with a fresh QR code), this computer's cloud tokens and
/// backup password, its running-instance files, and restore staging.
/// Everything else goes in: media and its thumbnails, recordings,
/// models, icons, avatars, dictionaries. The hashed media cache
/// and downloaded updates stay out too (see `kept`, fix587).
const LEFT_OUT: &[&str] = &[
    "session.db",
    // Cloud sign-in tokens, the backup password and an upload session
    // belong to this one computer: never in a backup, so a restored
    // backup cannot hand them to whoever opens it.
    "cloud.conf",
    "cloud-upload.conf",
    "cloud-staging",
    "natizap.lock",
    "natizap.port",
    UNPACKING,
    PENDING,
    DOWNLOADS,
    // A log-out mark and its done files belong to the run that
    // logged out: packed and restored, the next start would
    // delete the restored account as if it had logged out.
    "logged-out",
    "logged-out-messages-cleared",
    "logged-out-chats-cleared",
    RESTORE_MEDIA,
];

/// Writes a `kind` backup of `data_dir` to `out`, sealed by `sealer`.
/// `progress` is told the bytes packed of the bytes to pack as files
/// go in. Returns its size.
pub(crate) fn pack(
    data_dir: &Path,
    out: &Path,
    sealer: &Sealer,
    kind: Kind,
    media: bool,
    progress: &dyn Fn(u64, u64),
) -> Result<u64, BackupError> {
    let partial = out.with_extension("partial");
    let written = write_archive(data_dir, &partial, sealer, kind, media, progress).and_then(|()| {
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
    sealer: &Sealer,
    kind: Kind,
    media: bool,
    progress: &dyn Fn(u64, u64),
) -> Result<(), BackupError> {
    let file = File::create(partial).map_err(|error| BackupError::io(partial, error))?;
    // fix576: 1 MiB buffers (8 KiB default meant a syscall storm
    // through age+gzip), and no gzip work on a media backup:
    // photos/video/audio are already compressed, deflating them
    // again was pure CPU. Database-only/settings backups keep
    // fast compression, where it pays. Restore reads either.
    let sealed = sealer.seal(BufWriter::with_capacity(1 << 20, file))?;
    let compression = if kind == Kind::Full && media {
        Compression::none()
    } else {
        Compression::fast()
    };
    let mut tar = tar::Builder::new(GzEncoder::new(sealed, compression));
    // fix574: media off packs no download roots: database and
    // settings only. The folder stays where it is; restore
    // chooses it again and the index relinks automatically.
    let roots = if kind == Kind::Full && media {
        download_roots(data_dir)
    } else {
        Vec::new()
    };
    let mut manifest = format!(
        "format={FORMAT}\nkind={}\ndata_dir={}\nmedia={}\n",
        kind.key(),
        data_dir.display(),
        if media { "on" } else { "off" }
    );
    let mut media_bytes = 0_u64;
    // fix587: roots dedupe against each other, first root wins.
    // The chosen folder (D:\WA_Data, 1011 MB) and the default
    // Downloads\YAYAChats held the same media twice, and the
    // data folder's media-cache held hashed copies a third
    // time: a 2.7G full backup of 1G of media. Name+size
    // already packed in an earlier root is not packed again.
    let mut root_seen: HashSet<(String, u64)> = HashSet::new();
    for (place, root) in roots.iter().enumerate() {
        let (files, bytes) = media_stats_seen(root, Some(data_dir), &mut root_seen);
        media_bytes += bytes;
        manifest.push_str(&format!("download_root_{place}={}\n", root.display()));
        manifest.push_str(&format!("download_files_{place}={files}\n"));
        manifest.push_str(&format!("download_bytes_{place}={bytes}\n"));
        tracing::info!(
            root = %root.display(),
            media_files = files,
            media_bytes = bytes,
            "full backup packs this media folder"
        );
    }
    if kind == Kind::Full && media && roots.is_empty() {
        tracing::warn!("full backup packs no media folder: none chosen and no default");
    }
    let mut header = tar::Header::new_gnu();
    header.set_size(manifest.len() as u64);
    header.set_mode(0o600);
    header.set_cksum();
    tar.append_data(&mut header, MANIFEST, manifest.as_bytes())
        .map_err(|error| BackupError::io(partial, error))?;
    match kind {
        Kind::Full => {
            let snapshots = Snapshots::new()?;
            // fix576: media bytes from the manifest walk above;
            // no second full walk of the media folder just to
            // size the progress bar (index file aside, near exact).
            // fix579: media copies inside the data folder that
            // already ride in a download root (same name+size)
            // are not packed twice.
            let root_files = root_file_index(&roots);
            let total = kept_bytes(data_dir, Path::new(""), false, media, None, &root_files)
                + media_bytes;
            // fix583: name what is packed, top folder by top
            // folder, so a backup bigger than expected says
            // where the bytes are instead of guessing.
            if let Ok(entries) = fs::read_dir(data_dir) {
                for entry in entries.filter_map(Result::ok) {
                    let name = entry.file_name();
                    let bytes = kept_bytes(
                        &entry.path(),
                        Path::new(&name),
                        false,
                        media,
                        None,
                        &root_files,
                    );
                    let bytes = if entry.path().is_file() && kept(Path::new(&name), false, media) {
                        entry.metadata().map(|m| m.len()).unwrap_or_default()
                    } else {
                        bytes
                    };
                    if bytes >= 1_000_000 {
                        tracing::info!(
                            entry = %name.to_string_lossy(),
                            bytes,
                            media,
                            "backup packs this data entry"
                        );
                    }
                }
            }
            let mut packed = 0_u64;
            progress(0, total);
            add_dir(
                &mut tar,
                data_dir,
                Path::new(""),
                false,
                media,
                Some(&snapshots),
                None,
                &root_files,
                &mut HashSet::new(),
                &mut packed,
                total,
                progress,
            )?;
            // The download folders: chat media lives there, not in
            // the data folder, so a backup without them restores
            // chats whose files are all missing and sync again.
            let mut packed_files: HashSet<(String, u64)> = HashSet::new();
            for (place, root) in roots.iter().enumerate() {
                add_dir(
                    &mut tar,
                    root,
                    &Path::new(DOWNLOADS).join(place.to_string()),
                    true,
                    media,
                    None,
                    Some(data_dir),
                    &root_files,
                    &mut packed_files,
                    &mut packed,
                    total,
                    progress,
                )?;
            }
        }
        Kind::Light => {
            let (_, entries) = crate::settings_zip::collect(data_dir)?;
            let total: u64 = entries.iter().map(|(_, bytes)| bytes.len() as u64).sum();
            let mut packed = 0_u64;
            progress(0, total);
            for (name, bytes) in &entries {
                let mut header = tar::Header::new_gnu();
                header.set_size(bytes.len() as u64);
                header.set_mode(0o600);
                header.set_cksum();
                tar.append_data(&mut header, name, bytes.as_slice())
                    .map_err(|error| BackupError::io(partial, error))?;
                packed += bytes.len() as u64;
                progress(packed.min(total), total);
            }
        }
    }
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

/// Media files and bytes under a download root, the index and
/// backup files aside, `skip` (the data folder inside the root)
/// aside: what a backup holds, said plainly in its manifest
/// and log so an old backup with no media is known before a
/// restore, not after.
pub(crate) fn media_stats(dir: &Path, skip: Option<&Path>) -> (u64, u64) {
    media_stats_seen(dir, skip, &mut HashSet::new())
}

/// fix587: as [`media_stats`], but a file whose name+size an
/// earlier download root already packed counts nothing: the
/// manifest and progress say what will really be packed.
fn media_stats_seen(
    dir: &Path,
    skip: Option<&Path>,
    seen: &mut HashSet<(String, u64)>,
) -> (u64, u64) {
    let Ok(entries) = fs::read_dir(dir) else {
        return (0, 0);
    };
    let mut files = 0;
    let mut bytes = 0;
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if Some(path.as_path()) == skip {
            continue;
        }
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => {
                let (inside_files, inside_bytes) = media_stats_seen(&path, skip, seen);
                files += inside_files;
                bytes += inside_bytes;
            }
            Ok(kind) if kind.is_file() => {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name != "yayachats-media-index.json"
                    && !name.ends_with(".yayachats-backup")
                    && !name.ends_with(".natizap-backup")
                    && !name.ends_with(".partial")
                {
                    let size = entry.metadata().map(|m| m.len()).unwrap_or_default();
                    if seen.insert((name, size)) {
                        files += 1;
                        bytes += size;
                    }
                }
            }
            _ => {}
        }
    }
    (files, bytes)
}

/// fix579: (name, size) of every file in the download roots.
fn root_file_index(roots: &[PathBuf]) -> HashSet<(String, u64)> {
    fn walk(dir: &Path, index: &mut HashSet<(String, u64)>) {
        let Ok(entries) = fs::read_dir(dir) else { return };
        for entry in entries.filter_map(Result::ok) {
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => walk(&entry.path(), index),
                Ok(kind) if kind.is_file() => {
                    index.insert((
                        entry.file_name().to_string_lossy().into_owned(),
                        entry.metadata().map(|m| m.len()).unwrap_or_default(),
                    ));
                }
                _ => {}
            }
        }
    }
    let mut index = HashSet::new();
    for root in roots {
        walk(root, &mut index);
    }
    index
}

/// fix579: a media file inside the data folder whose name+size
/// already rides in a download root: the same copy twice.
/// fix587: any file inside a data-folder folder (media,
/// avatars, recordings, an account's own folders), not only
/// `media/` — copies hid in every folder. Top-level databases
/// and settings, and the user's themes, never dedupe.
fn duplicate_media(relative: &Path, size: u64, root_files: &HashSet<(String, u64)>) -> bool {
    let parts: Vec<String> = relative
        .components()
        .filter_map(|part| match part {
            Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    let in_folder = match parts.first().map(String::as_str) {
        Some(ACCOUNTS) => parts.len() >= 4 && parts[2] != "themes",
        Some("themes") => false,
        Some(_) => parts.len() >= 2,
        None => false,
    };
    in_folder
        && parts
            .last()
            .is_some_and(|name| root_files.contains(&(name.clone(), size)))
}

/// How many bytes of `dir` a backup would pack, for progress.
fn kept_bytes(
    dir: &Path,
    relative: &Path,
    downloads: bool,
    media: bool,
    skip: Option<&Path>,
    root_files: &HashSet<(String, u64)>,
) -> u64 {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    entries
        .filter_map(Result::ok)
        .filter(|entry| {
            kept(&relative.join(entry.file_name()), downloads, media)
                && Some(entry.path().as_path()) != skip
        })
        .map(|entry| {
            let inside = relative.join(entry.file_name());
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => {
                    kept_bytes(&entry.path(), &inside, downloads, media, skip, root_files)
                }
                Ok(kind) if kind.is_file() => {
                    let size = entry.metadata().map(|m| m.len()).unwrap_or_default();
                    if !downloads && duplicate_media(&inside, size, root_files) {
                        0
                    } else {
                        size
                    }
                }
                _ => 0,
            }
        })
        .sum()
}

/// Adds what `dir`, at `relative` in the data folder, holds.
#[allow(clippy::too_many_arguments)]
fn add_dir<W: Write>(
    tar: &mut tar::Builder<W>,
    dir: &Path,
    relative: &Path,
    downloads: bool,
    media: bool,
    snapshots: Option<&Snapshots>,
    skip: Option<&Path>,
    root_files: &HashSet<(String, u64)>,
    packed_files: &mut HashSet<(String, u64)>,
    packed: &mut u64,
    total: u64,
    progress: &dyn Fn(u64, u64),
) -> Result<(), BackupError> {
    let entries = fs::read_dir(dir).map_err(|error| BackupError::io(dir, error))?;
    for entry in entries {
        let entry = entry.map_err(|error| BackupError::io(dir, error))?;
        let path = entry.path();
        let inside = relative.join(entry.file_name());
        if !kept(&inside, downloads, media) || Some(path.as_path()) == skip {
            // A download root can hold the data folder itself
            // (media D:\WA-Data, data D:\WA-Data\YAYAChats):
            // packing it again under downloads would restore
            // databases over the live data folder.
            continue;
        }
        let kind = entry
            .file_type()
            .map_err(|error| BackupError::io(&path, error))?;
        if kind.is_dir() {
            add_dir(
                tar,
                &path,
                &inside,
                downloads,
                media,
                snapshots,
                skip,
                root_files,
                packed_files,
                packed,
                total,
                progress,
            )?;
        } else if kind.is_file() {
            let size = entry.metadata().map(|m| m.len()).unwrap_or_default();
            if !downloads && duplicate_media(&inside, size, root_files) {
                continue;
            }
            // fix587: an earlier download root already packed
            // this name+size (chosen folder vs default
            // Downloads): pack it once. The media index always
            // packs: restore merges every root's index lines.
            if downloads
                && entry.file_name() != "yayachats-media-index.json"
                && !packed_files.insert((entry.file_name().to_string_lossy().into_owned(), size))
            {
                continue;
            }
            let add = |tar: &mut tar::Builder<W>, from: &Path| {
                tar.append_path_with_name(from, &inside)
                    .map_err(|error| BackupError::io(from, error))
            };
            if is_database(&path)
                && let Some(snapshots) = snapshots
            {
                let snapshot = snapshots.take(&path)?;
                add(tar, &snapshot)?;
                let _ = fs::remove_file(&snapshot);
            } else if path.file_name().is_some_and(|n| n == "messages.db.key") {
                // Inside password-sealed archive only: raw key, so
                // restore on another PC/account rewraps with DPAPI.
                let raw = db_key(path.with_file_name("messages.db").as_path())
                    .map_err(|error| BackupError::database(&path, error))?;
                let bytes = format!("RAW1:{raw}").into_bytes();
                let mut header = tar::Header::new_gnu();
                header.set_size(bytes.len() as u64);
                header.set_mode(0o600);
                header.set_cksum();
                tar.append_data(&mut header, &inside, bytes.as_slice())
                    .map_err(|error| BackupError::io(&path, error))?;
            } else {
                add(tar, &path)?;
            }
            *packed += entry.metadata().map(|m| m.len()).unwrap_or_default();
            progress((*packed).min(total), total);
        }
    }
    Ok(())
}

/// Whether a full backup keeps what lies at `relative`: in the
/// data folder everything but [`LEFT_OUT`], database journals
/// (folded into their snapshots, so the restored database is the
/// snapshot alone) and half-written `.partial` files; in a download
/// root (`downloads`, riding under [`DOWNLOADS`]) the media and its
/// index, with only a backup file kept there left out. The
/// [`LEFT_OUT`] entry for [`DOWNLOADS`] is for a stray folder of
/// that name inside the data folder — applied to the download
/// roots themselves it excluded every media file packed.
fn kept(relative: &Path, downloads: bool, media: bool) -> bool {
    let name = relative.to_string_lossy();
    if name.ends_with("-wal") || name.ends_with("-shm") || name.ends_with(".partial") {
        return false;
    }
    if downloads {
        return !name.ends_with(".yayachats-backup") && !name.ends_with(".natizap-backup");
    }
    let mut parts = relative.components();
    let Some(Component::Normal(top)) = parts.next() else {
        return false;
    };
    if LEFT_OUT.iter().any(|left| top == *left) {
        return false;
    }
    // fix587: even with media, the hashed media cache and
    // downloaded update packages stay out: the cache is copies
    // of the download folder's media (packed from there, and
    // relinked on restore), updates download again. Together
    // they were the extra gigabytes in a full backup.
    if matches!(top.to_str(), Some("media-cache" | "updates")) {
        return false;
    }
    // A backup file kept inside the data folder is never packed
    // into the next backup, media or not.
    if name.ends_with(".yayachats-backup") || name.ends_with(".natizap-backup") {
        return false;
    }
    // Each account after the first keeps its data in a folder of its own,
    // laid out as the data folder is.
    if top == ACCOUNTS {
        return match parts.next() {
            None => true,
            Some(Component::Normal(_)) => {
                parts.as_path().as_os_str().is_empty() || kept(parts.as_path(), false, media)
            }
            Some(_) => false,
        };
    }
    {
        // fix588: the data folder is ALWAYS this whitelist,
        // media or not. With media, the chosen media folder
        // below is the only media that packs. Before, media=true
        // packed the whole data folder (media, avatars, models,
        // recordings, every folder) plus the chosen folder plus
        // the default Downloads folder, and name+size dedupe
        // missed renamed/hashed copies: 2.6G for 1011 MB media.
        // fix585: database-only is a whitelist, not a blacklist.
        // Naming media folders one by one (media, avatars,
        // models, updates in fix579; media-cache, recordings,
        // dictionaries, the log in fix583) still left a 1.2G
        // "database only" backup: some other folder in the data
        // folder held the bytes. Now only databases and settings
        // pack: a top-level file whose extension is one of
        // theirs, the user's own themes, and small dot markers.
        // Every other folder — known or not, this account's or
        // another's — stays out whole.
        if top == "themes" {
            return true;
        }
        if parts.next().is_some() {
            return false;
        }
        let file = top.to_string_lossy().to_lowercase();
        if file.starts_with('.') {
            return true;
        }
        return matches!(
            file.rsplit('.').next(),
            Some("db" | "conf" | "txt" | "json" | "key" | "toml")
        ) && file.contains('.');
    }
    true
}

/// The download roots a full backup packs: the folder chosen in
/// each account's `conversation.conf` (`media_copies`) and the
/// default `Downloads/YAYAChats`, those that are there and outside
/// the data folder (inside it, they are packed with it already).
fn download_roots(data_dir: &Path) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    let mut confs = vec![data_dir.join("conversation.conf")];
    if let Ok(accounts) = fs::read_dir(data_dir.join(ACCOUNTS)) {
        confs.extend(
            accounts
                .filter_map(Result::ok)
                .map(|account| account.path().join("conversation.conf")),
        );
    }
    for conf in confs {
        let Ok(text) = fs::read_to_string(&conf) else {
            continue;
        };
        // Only the chosen download folder packs. fix587: a
        // chosen hashed-cache folder no longer packs as a root
        // either — it holds copies of the download media, and
        // packing both was the duplicate gigabytes.
        for folder in text.lines().filter_map(|line| {
            line.split_once('=')
                .filter(|(key, _)| key.trim() == "media_copies")
                .map(|(_, value)| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        }) {
            roots.push(PathBuf::from(folder));
        }
    }
    roots.retain(|root| root.is_dir() && !root.starts_with(data_dir));
    // fix588: chosen media folder only. The default
    // Downloads/YAYAChats packs only when no folder was
    // chosen; packing both was duplicate gigabytes.
    if roots.is_empty() {
        roots.extend(default_download_root());
        roots.retain(|root| root.is_dir() && !root.starts_with(data_dir));
    }
    // fix579: the same folder named twice (chosen + default, or
    // one root inside another) packed its media twice: 1G of
    // media made a 2.3G backup. Canonicalise, drop duplicates
    // and roots already inside an earlier root.
    fn norm(root: &Path) -> String {
        root.to_string_lossy()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase()
    }
    let mut unique: Vec<PathBuf> = Vec::new();
    for root in roots {
        let key = norm(&root);
        if unique
            .iter()
            .any(|kept| key == norm(kept) || key.starts_with(&format!("{}\\", norm(kept))))
        {
            continue;
        }
        unique.retain(|kept| !norm(kept).starts_with(&format!("{key}\\")));
        unique.push(root);
    }
    unique
}

/// The default download root: `YAYAChats` in the system's Downloads
/// folder, or in the home folder's `Downloads` when the system
/// names none. The same root the messages and channels crates use.
pub(crate) fn default_download_root() -> Option<PathBuf> {
    dirs::download_dir()
        .map(|downloads| downloads.join("YAYAChats"))
        .or_else(|| dirs::home_dir().map(|home| home.join("Downloads").join("YAYAChats")))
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
        if path.file_name().is_some_and(|n| n == "messages.db") {
            apply_key(&database, path).map_err(|error| BackupError::database(path, error))?;
        }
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

/// Clears restore staging (`restore.partial` / `restore.pending`) left
/// by an earlier restore, so a new one can take its place. On Windows
/// a plain `remove_dir_all` fails with "Access is denied" when a file
/// inside is read-only or briefly locked (antivirus, Explorer, the
/// previous copy still closing), and ignoring that failure left the
/// rename onto the stale folder to fail the same way. So: clear the
/// read-only flags, retry a few times, and if the folder still will
/// not go, move it aside in the same folder (a rename, never a copy,
/// however big the backup) and delete the moved copy best-effort; a
/// leftover `.stale-*` folder is inert and the next clear retries it.
/// Only when even the move fails is the restore refused, in plain
/// words.
fn clear_staging(path: &Path) -> Result<(), BackupError> {
    fn unreadonly(path: &Path) {
        if let Ok(meta) = fs::symlink_metadata(path) {
            let mut perms = meta.permissions();
            if perms.readonly() {
                #[allow(clippy::permissions_set_readonly_false)]
                perms.set_readonly(false);
                let _ = fs::set_permissions(path, perms);
            }
            if meta.is_dir() {
                if let Ok(entries) = fs::read_dir(path) {
                    for entry in entries.filter_map(Result::ok) {
                        unreadonly(&entry.path());
                    }
                }
            }
        }
    }
    fn remove(path: &Path) -> std::io::Result<()> {
        if path.is_dir() && !path.is_symlink() {
            fs::remove_dir_all(path)
        } else {
            fs::remove_file(path)
        }
    }
    // Leftovers from an earlier clear that could only move staging
    // aside: retry deleting them, never fail on them.
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
        if let Ok(entries) = fs::read_dir(parent) {
            let prefix = format!("{}.stale-", name.to_string_lossy());
            for entry in entries.filter_map(Result::ok) {
                if entry.file_name().to_string_lossy().starts_with(&prefix) {
                    unreadonly(&entry.path());
                    let _ = remove(&entry.path());
                }
            }
        }
    }
    if fs::symlink_metadata(path).is_err() {
        return Ok(());
    }
    let mut last = None;
    for attempt in 0..5 {
        unreadonly(path);
        match remove(path) {
            Ok(()) => return Ok(()),
            Err(error) => {
                last = Some(error);
                if fs::symlink_metadata(path).is_err() {
                    return Ok(());
                }
                if attempt < 4 {
                    std::thread::sleep(std::time::Duration::from_millis(100 * (attempt + 1)));
                }
            }
        }
    }
    // Still locked: move it aside in the same folder so the restore
    // can proceed; deleting the moved copy is best-effort.
    let aside = (0..100).find_map(|n| {
        let mut name = path.as_os_str().to_owned();
        name.push(format!(".stale-{}-{n}", std::process::id()));
        let aside = PathBuf::from(name);
        (!aside.exists()).then_some(aside)
    });
    if let Some(aside) = aside {
        if fs::rename(path, &aside).is_ok() {
            tracing::warn!(
                staging = %path.display(),
                aside = %aside.display(),
                "stale restore staging would not delete; moved aside"
            );
            unreadonly(&aside);
            let _ = remove(&aside);
            return Ok(());
        }
    }
    tracing::error!(
        staging = %path.display(),
        error = ?last,
        "stale restore staging could not be cleared"
    );
    Err(BackupError::StagingBusy(path.to_owned()))
}

/// Opens the backup at `backup` with `opener` (its key or its
/// password). Media (the packed download folders) extracts direct
/// into the chosen media folder `media` (the default download root
/// when none was chosen): a big backup's media is never staged and
/// copied again, so it takes its own space once. A file already
/// there with the same hash is skipped; a different file under the
/// same name is kept beside it under a numbered name, never
/// overwritten; the media index merges line by line. Everything
/// else — databases, settings, session-shaped files — is staged in
/// `restore.partial`, renamed whole to `restore.pending`, and put
/// in place at the next start, so a failed or interrupted restore
/// never half-replaces the live data. Media that landed direct
/// before a failure stays: it is the user's own files in their own
/// folder, and a retry hash-skips it. `progress` is told the sealed
/// bytes read of the file's size and the media files done so far.
pub(crate) fn unpack(
    backup: &Path,
    opener: &Opener,
    data_dir: &Path,
    media: Option<&Path>,
    progress: &dyn Fn(u64, u64, u64),
) -> Result<(u64, u64), BackupError> {
    let unpacking = data_dir.join(UNPACKING);
    clear_staging(&unpacking)?;
    fs::create_dir_all(&unpacking).map_err(|error| BackupError::io(&unpacking, error))?;
    let target = media
        .map(Path::to_owned)
        .or_else(default_download_root)
        .unwrap_or_else(|| data_dir.join(DOWNLOADS));
    let total = fs::metadata(backup).map(|m| m.len()).unwrap_or_default();
    let files_done = std::cell::Cell::new(0u64);
    let counting = |done: u64, total: u64| progress(done, total, files_done.get());
    let mut stats = (0u64, 0u64);
    let unpacked = File::open(backup)
        .map_err(|error| BackupError::io(backup, error))
        .and_then(|file| {
            opener.open(BufReader::with_capacity(1 << 20, Counting {
                inner: file,
                read: 0,
                total,
                progress: &counting,
            }))
        })
        .and_then(|opened| {
            extract(
                tar::Archive::new(GzDecoder::new(opened)),
                &unpacking,
                &target,
                data_dir,
                &mut stats,
                &files_done,
            )
        })
        .and_then(|()| {
            let mut manifest = String::new();
            File::open(unpacking.join(MANIFEST))
                .and_then(|mut file| file.read_to_string(&mut manifest))
                .map_err(|_| BackupError::NotABackup)?;
            let manifest = Manifest::parse(&manifest).ok_or(BackupError::NotABackup)?;
            // Whatever the file claims, the login keys and this
            // computer's cloud tokens are never replaced by a restore:
            // a backup made here never holds them, and one made
            // elsewhere must not smuggle them in.
            strip_left_out(&unpacking);
            if !manifest.media {
                tracing::warn!(
                    "database-only backup: media not included; choose the saved media/download folder after restore, index relinks automatically"
                );
            }
            if manifest.kind == Kind::Light {
                // A settings backup may hold only the allowlisted
                // settings entries, and this computer's lock password
                // stays, as with a settings import.
                check_light(&unpacking)?;
                let lock = unpacking.join("lock.conf");
                if let Ok(bytes) = fs::read(&lock) {
                    let kept = crate::settings_zip::with_this_lock_password(&bytes, data_dir);
                    fs::write(&lock, kept).map_err(|e| BackupError::io(&lock, e))?;
                }
            }
            Ok(())
        });
    if let Err(error) = unpacked {
        let _ = clear_staging(&unpacking);
        return Err(error);
    }
    if stats.0 == 0 {
        tracing::warn!(
            "database-only backup restored: media not in backup; choose the saved media/download folder and the index relinks it automatically"
        );
    } else {
        tracing::info!(
            media_files = stats.0,
            media_bytes = stats.1,
            media_folder = %target.display(),
            "backup media extracted direct to the chosen media folder"
        );
        let marker = unpacking.join(DIRECT_MEDIA);
        let _ = fs::write(&marker, format!("{} {}\n", stats.0, stats.1));
    }
    let pending = data_dir.join(PENDING);
    clear_staging(&pending)?;
    fs::rename(&unpacking, &pending).map_err(|error| BackupError::io(&pending, error))?;
    Ok(stats)
}

/// Streams a backup's tar: download-folder entries direct to
/// `target`, everything else into the `unpacking` staging folder.
/// Paths are taken component by component; anything absolute or
/// climbing out is refused as damaged.
fn extract(
    mut archive: tar::Archive<impl Read>,
    unpacking: &Path,
    target: &Path,
    data_dir: &Path,
    stats: &mut (u64, u64),
    files_done: &std::cell::Cell<u64>,
) -> Result<(), BackupError> {
    let entries = archive.entries().map_err(|_| BackupError::Damaged)?;
    for entry in entries {
        let mut entry = entry.map_err(|_| BackupError::Damaged)?;
        let path = entry.path().map_err(|_| BackupError::Damaged)?.into_owned();
        let mut parts: Vec<std::ffi::OsString> = Vec::new();
        for component in path.components() {
            match component {
                Component::Normal(part) => parts.push(part.to_owned()),
                Component::CurDir => {}
                _ => return Err(BackupError::Damaged),
            }
        }
        if parts.is_empty() {
            continue;
        }
        let kind = entry.header().entry_type();
        let is_media = parts[0] == DOWNLOADS && parts.len() > 2;
        if is_media {
            // yayachats-downloads/<place>/<account>/<chat>/… lands in
            // the chosen folder in the same account/chat shape.
            let rest: PathBuf = parts[2..].iter().collect();
            let dest = target.join(&rest);
            if dest.starts_with(data_dir) {
                // An old backup can hold the data folder inside a
                // download root; never extract that over live data.
                continue;
            }
            if kind.is_dir() {
                fs::create_dir_all(&dest).map_err(|e| BackupError::io(&dest, e))?;
            } else if kind.is_file() {
                place_media_direct(&mut entry, &dest, &rest)?;
                let name = rest.file_name().unwrap_or_default().to_string_lossy();
                if name != "yayachats-media-index.json"
                    && !name.ends_with(".yayachats-backup")
                    && !name.ends_with(".natizap-backup")
                    && !name.ends_with(".partial")
                {
                    stats.0 += 1;
                    stats.1 += entry.header().size().unwrap_or_default();
                }
                files_done.set(files_done.get() + 1);
            }
            continue;
        }
        let dest: PathBuf = unpacking.join(parts.iter().collect::<PathBuf>());
        if kind.is_dir() {
            fs::create_dir_all(&dest).map_err(|e| BackupError::io(&dest, e))?;
        } else if kind.is_file() {
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).map_err(|e| BackupError::io(parent, e))?;
            }
            let file = File::create(&dest).map_err(|e| BackupError::io(&dest, e))?;
            let mut file = BufWriter::with_capacity(1 << 20, file);
            std::io::copy(&mut entry, &mut file).map_err(|_| BackupError::Damaged)?;
            file.flush().map_err(|e| BackupError::io(&dest, e))?;
        }
        // Links and devices in a backup are never followed or made.
    }
    Ok(())
}

/// One media file direct to its place in the chosen folder: skipped
/// when the same content (hash) is already there, kept beside under
/// a numbered name when a different file holds the name, never
/// overwritten. The index merges instead of landing as a copy.
fn place_media_direct(
    entry: &mut tar::Entry<'_, impl Read>,
    dest: &Path,
    rest: &Path,
) -> Result<(), BackupError> {
    if rest
        .file_name()
        .is_some_and(|n| n == "yayachats-media-index.json")
        && rest.parent().is_none_or(|p| p.as_os_str().is_empty())
    {
        let mut text = String::new();
        entry
            .read_to_string(&mut text)
            .map_err(|_| BackupError::Damaged)?;
        let mut lines: Vec<String> = fs::read_to_string(dest)
            .unwrap_or_default()
            .lines()
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect();
        for line in text.lines().filter(|line| !line.is_empty()) {
            if !lines.iter().any(|kept| kept == line) {
                lines.push(line.to_owned());
            }
        }
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|e| BackupError::io(parent, e))?;
        }
        return fs::write(dest, lines.join("\n") + "\n").map_err(|e| BackupError::io(dest, e));
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| BackupError::io(parent, e))?;
    }
    if !dest.exists() {
        let file = File::create(dest).map_err(|e| BackupError::io(dest, e))?;
        let mut file = BufWriter::with_capacity(1 << 20, file);
        std::io::copy(entry, &mut file).map_err(|_| BackupError::Damaged)?;
        file.flush().map_err(|e| BackupError::io(dest, e))?;
        return Ok(());
    }
    // A name already taken: spool beside it in the same folder (the
    // one file, only on a collision), hash both, then skip the
    // duplicate or rename the spool to a numbered name.
    let spool = dest.with_extension(format!("restore-spool-{}", std::process::id()));
    let _ = fs::remove_file(&spool);
    let spooled = (|| {
        let file = File::create(&spool).map_err(|e| BackupError::io(&spool, e))?;
        let mut file = BufWriter::with_capacity(1 << 20, file);
        std::io::copy(entry, &mut file).map_err(|_| BackupError::Damaged)?;
        file.flush().map_err(|e| BackupError::io(&spool, e))?;
        Ok::<(), BackupError>(())
    })();
    if let Err(error) = spooled {
        let _ = fs::remove_file(&spool);
        return Err(error);
    }
    // fix576: hash each file once (dest was hashed twice, the
    // spool again for every numbered name checked).
    let spool_hash = hash_file(&spool);
    if spool_hash.is_some() && spool_hash == hash_file(dest) {
        let _ = fs::remove_file(&spool);
        return Ok(());
    }
    let mut numbered = dest.to_owned();
    for n in 1.. {
        let stem = dest.file_stem().unwrap_or_default().to_string_lossy();
        let ext = dest
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default();
        numbered = dest.with_file_name(format!("{stem} ({n}){ext}"));
        if !numbered.exists() {
            break;
        }
        if spool_hash.is_some() && hash_file(&numbered) == spool_hash {
            let _ = fs::remove_file(&spool);
            return Ok(());
        }
    }
    fs::rename(&spool, &numbered).map_err(|e| BackupError::io(&numbered, e))
}

fn hash_file(path: &Path) -> Option<String> {
    use sha2::{Digest as _, Sha256};
    let mut file = File::open(path).ok()?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher).ok()?;
    Some(format!("{:x}", hasher.finalize()))
}

/// Removes what a restore must never replace from the unpacked
/// backup: every account's `session.db` and the cloud files.
fn strip_left_out(unpacking: &Path) {
    // Old backups (before fix199) can carry a log-out mark: it
    // must never replace the pairing screen's state either.
    for name in [
        "session.db",
        "cloud.conf",
        "cloud-upload.conf",
        "logged-out",
        "logged-out-messages-cleared",
        "logged-out-chats-cleared",
    ] {
        let _ = fs::remove_file(unpacking.join(name));
    }
    let _ = fs::remove_dir_all(unpacking.join("cloud-staging"));
    if let Ok(accounts) = fs::read_dir(unpacking.join(ACCOUNTS)) {
        for account in accounts.filter_map(Result::ok) {
            let _ = fs::remove_file(account.path().join("session.db"));
        }
    }
}

/// Whether every file unpacked from a settings backup is on the
/// settings allowlist (the backup's own manifest aside).
fn check_light(unpacking: &Path) -> Result<(), BackupError> {
    fn walk(dir: &Path, relative: &Path) -> Result<(), BackupError> {
        let entries = fs::read_dir(dir).map_err(|_| BackupError::Damaged)?;
        for entry in entries.filter_map(Result::ok) {
            let inside = relative.join(entry.file_name());
            let kind = entry.file_type().map_err(|_| BackupError::Damaged)?;
            if kind.is_dir() {
                walk(&entry.path(), &inside)?;
            } else if inside != Path::new(MANIFEST)
                && !crate::settings_zip::allowed(&inside.to_string_lossy())
            {
                return Err(BackupError::NotABackup);
            }
        }
        Ok(())
    }
    walk(unpacking, Path::new(""))
}

/// A reader telling `progress` how much of it has been read.
struct Counting<'a, R> {
    inner: R,
    read: u64,
    total: u64,
    progress: &'a dyn Fn(u64, u64),
}

impl<R: std::io::Read> std::io::Read for Counting<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let read = self.inner.read(buf)?;
        self.read += read as u64;
        (self.progress)(self.read.min(self.total), self.total);
        Ok(read)
    }
}

/// Checks a backup just packed, before it is uploaded or kept: sealed
/// with a password it is opened and read whole (manifest first, every
/// entry to its end, so the age stream's authentication is checked);
/// sealed with the key only its header can be checked here, where the
/// secret half is never kept.
pub(crate) fn verify(backup: &Path, sealer: &Sealer) -> Result<(), BackupError> {
    let file = File::open(backup).map_err(|error| BackupError::io(backup, error))?;
    let Some(password) = sealer.password() else {
        return if crate::key::header_matches(BufReader::with_capacity(1 << 20, file), false) {
            Ok(())
        } else {
            Err(BackupError::Damaged)
        };
    };
    let opened = Opener::Password(password.to_owned()).open(BufReader::with_capacity(1 << 20, file))?;
    let mut archive = tar::Archive::new(GzDecoder::new(opened));
    let mut entries = archive.entries().map_err(|_| BackupError::Damaged)?;
    let mut first = true;
    for entry in &mut entries {
        let mut entry = entry.map_err(|_| BackupError::Damaged)?;
        if first {
            first = false;
            let mut manifest = String::new();
            entry
                .read_to_string(&mut manifest)
                .map_err(|_| BackupError::Damaged)?;
            if entry
                .path()
                .map(|path| path.as_os_str() != MANIFEST)
                .unwrap_or(true)
                || Manifest::parse(&manifest).is_none()
            {
                return Err(BackupError::NotABackup);
            }
        } else {
            std::io::copy(&mut entry, &mut std::io::sink()).map_err(|_| BackupError::Damaged)?;
        }
    }
    if first {
        return Err(BackupError::Damaged);
    }
    Ok(())
}

/// What a backup says about itself.
struct Manifest {
    /// The data folder it was taken from, which the databases' paths to
    /// files start with.
    data_dir: PathBuf,
    /// Which of the two backups it is; files from before there were
    /// two kinds are full ones.
    kind: Kind,
    /// The download roots packed, in the order they ride under
    /// [`DOWNLOADS`]; empty in backups from before they were packed.
    download_roots: Vec<PathBuf>,
    /// fix574: false in a database-only backup (media left out
    /// on purpose); older backups read as true.
    media: bool,
}

impl Manifest {
    fn parse(text: &str) -> Option<Self> {
        let mut format = None;
        let mut data_dir = None;
        let mut kind = Kind::Full;
        let mut download_roots: Vec<(usize, PathBuf)> = Vec::new();
        let mut media = true;
        for (key, value) in text.lines().filter_map(|line| line.split_once('=')) {
            match key {
                "format" => format = value.parse::<u32>().ok(),
                "data_dir" => data_dir = Some(PathBuf::from(value)),
                "kind" if value == Kind::Light.key() => kind = Kind::Light,
                "media" => media = value != "off",
                _ => {
                    if let Some(place) = key
                        .strip_prefix("download_root_")
                        .and_then(|place| place.parse::<usize>().ok())
                    {
                        download_roots.push((place, PathBuf::from(value)));
                    }
                }
            }
        }
        // A newer format may hold what this version cannot place.
        format.filter(|format| *format <= FORMAT)?;
        download_roots.sort_by_key(|(place, _)| *place);
        Some(Self {
            data_dir: data_dir?,
            kind,
            download_roots: download_roots.into_iter().map(|(_, root)| root).collect(),
            media,
        })
    }
}

/// Puts a restore unpacked before natizap last ended in place of the data
/// in `data_dir`, before any store opens. The link's keys stay. Returns
/// whether there was one.
/// How far putting a staged restore in place has got, for the
/// window that shows it instead of a silent start.
#[derive(Debug, Clone, Copy, Default)]
pub struct RestoreProgress {
    pub stage: &'static str,
    pub files_done: u64,
    pub files_total: u64,
    pub bytes_done: u64,
    pub bytes_total: u64,
}

impl RestoreProgress {
    #[must_use]
    pub fn percent(&self) -> u64 {
        if self.bytes_total > 0 {
            (self.bytes_done.saturating_mul(100) / self.bytes_total).min(100)
        } else if self.files_total > 0 {
            (self.files_done.saturating_mul(100) / self.files_total).min(100)
        } else {
            100
        }
    }
}

/// Whether a staged restore waits to be put in place.
#[must_use]
pub fn restore_pending(data_dir: &Path) -> bool {
    data_dir.join(PENDING).is_dir()
}

pub(crate) fn finish(data_dir: &Path) -> Result<bool, BackupError> {
    finish_reporting(data_dir, &|_| {})
}

pub(crate) fn finish_reporting(
    data_dir: &Path,
    progress: &(dyn Fn(RestoreProgress) + Sync),
) -> Result<bool, BackupError> {
    // The media folder picked at restore time, if one was: the
    // restored media lands there and it stays the media folder
    // for everything downloaded after.
    let choice = fs::read_to_string(data_dir.join(RESTORE_MEDIA)).ok();
    let chosen = choice.is_some();
    let downloads = match choice.as_deref().map(str::trim) {
        Some("default") | None => default_download_root(),
        Some(folder) => Some(PathBuf::from(folder)),
    };
    // A Mutex, not a Cell: `finish_into` takes the reporting
    // closure as `Sync`, and a Cell cannot be shared between
    // threads. The lock is uncontended in practice; it only
    // remembers the latest counts for the stages after placing.
    let last = std::sync::Mutex::new(RestoreProgress::default());
    let reporting = |update: RestoreProgress| {
        *last
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = update;
        progress(update);
    };
    let last = || {
        *last
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    };
    let done = finish_into(data_dir, downloads.clone(), chosen, &reporting)?;
    if done {
        let _ = fs::remove_file(data_dir.join(RESTORE_MEDIA));
        // Restoring at the pairing screen after a log out: the
        // log-out mark from before the restore must not delete
        // the restored account (stores and conversation.conf,
        // media-folder choice included) when accounts() runs
        // later this start. The restore supersedes that log out.
        clear_logout_marks(data_dir);
        progress(RestoreProgress {
            stage: "Checking restored account",
            ..last()
        });
        seed_restored_owners(data_dir);
        tracing::info!(
            media_folder = downloads.as_deref().map_or_else(
                || "default".to_owned(),
                |folder| folder.display().to_string()
            ),
            "restore finished; media folder for restored and coming media"
        );
    }
    // A `.bak` left by an earlier claim that cleared a restored
    // same-account store: merge it back and delete it, so hundreds
    // of megabytes do not sit beside the live stores forever.
    progress(RestoreProgress {
        stage: "Merging recovered stores",
        ..last()
    });
    recover_bak_stores(data_dir);
    Ok(done)
}

/// Merges same-account `messages.db.bak-*` / `chats.db.bak-*` copies
/// back into the live stores and deletes them. Only when the copy's
/// owner is empty or this account's number (account.conf, else the
/// live owner): a different account's `.bak` is never merged or
/// deleted here. Rows merge with INSERT OR IGNORE per common table,
/// so history synced since the clear stays and nothing duplicates
/// by primary key.
fn recover_bak_stores(data_dir: &Path) {
    let mut dirs = vec![data_dir.to_owned()];
    if let Ok(accounts) = fs::read_dir(data_dir.join(ACCOUNTS)) {
        dirs.extend(
            accounts
                .filter_map(Result::ok)
                .map(|account| account.path())
                .filter(|path| path.is_dir()),
        );
    }
    for dir in dirs {
        let known: Option<String> = fs::read_to_string(dir.join("account.conf"))
            .ok()
            .and_then(|conf| {
                conf.lines()
                    .find_map(|line| line.strip_prefix("phone=").map(str::to_owned))
            })
            .map(|phone| {
                phone
                    .chars()
                    .filter(char::is_ascii_digit)
                    .collect::<String>()
            })
            .filter(|digits: &String| !digits.is_empty());
        for name in ["messages.db", "chats.db"] {
            let live = dir.join(name);
            if !live.exists() {
                continue;
            }
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.filter_map(Result::ok) {
                let bak = entry.path();
                let file = entry.file_name().to_string_lossy().into_owned();
                if !file.starts_with(&format!("{name}.bak-")) {
                    continue;
                }
                match merge_bak(&live, &bak, known.as_deref()) {
                    Ok(true) => {
                        tracing::info!(
                            bak = %bak.display(),
                            "merged same-account .bak store back and deleted it"
                        );
                        let _ = fs::remove_file(&bak);
                    }
                    Ok(false) => {}
                    Err(error) => tracing::warn!(
                        %error,
                        bak = %bak.display(),
                        "could not merge .bak store; left in place"
                    ),
                }
            }
        }
    }
}

fn merge_bak(live: &Path, bak: &Path, known: Option<&str>) -> rusqlite::Result<bool> {
    let digits = |text: &str| -> String { text.chars().filter(char::is_ascii_digit).collect() };
    let owner_of = |path: &Path| -> Option<String> {
        let connection =
            rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .ok()?;
        // The .bak copy shares the live store's key file.
        if live.file_name().is_some_and(|n| n == "messages.db") && !is_plaintext(path) {
            let key = db_key(live).ok()?;
            connection
                .execute_batch(&format!("PRAGMA key = \"x'{key}'\";"))
                .ok()?;
        }
        connection
            .query_row("SELECT jid FROM owner LIMIT 1", [], |row| {
                row.get::<_, String>(0)
            })
            .ok()
            .map(|jid| digits(jid.split('@').next().unwrap_or(&jid)))
            .filter(|digits| !digits.is_empty())
    };
    let bak_owner = owner_of(bak);
    let live_owner = owner_of(live);
    let same = match (&bak_owner, known, &live_owner) {
        (None, _, _) => true,
        (Some(owner), Some(known), _) => owner == known,
        (Some(owner), None, Some(live)) => owner == live,
        _ => false,
    };
    if !same {
        return Ok(false);
    }
    let connection = rusqlite::Connection::open(live)?;
    if live.file_name().is_some_and(|n| n == "messages.db") && !is_plaintext(live) {
        apply_key(&connection, live)?;
        let key = db_key(live)?;
        connection.execute_batch(&format!(
            "ATTACH DATABASE '{}' AS bak KEY \"x'{key}'\";",
            bak.to_string_lossy().replace('\'', "''")
        ))?;
    } else {
        connection.execute("ATTACH DATABASE ?1 AS bak", [bak.to_string_lossy()])?;
    }
    let tables: Vec<String> = {
        let mut statement = connection.prepare(
            "SELECT name FROM bak.sqlite_master WHERE type='table' \
             AND name NOT LIKE 'sqlite_%' AND name NOT IN ('owner','owner_blocked')",
        )?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        rows.filter_map(Result::ok).collect()
    };
    let merged = (|| -> rusqlite::Result<()> {
        for table in &tables {
            let exists: bool = connection.query_row(
                "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
                [table],
                |row| row.get(0),
            )?;
            if !exists {
                continue;
            }
            // Common columns only, so a schema that moved on still merges.
            let columns = |schema: &str| -> rusqlite::Result<Vec<String>> {
                let mut statement =
                    connection.prepare(&format!("PRAGMA {schema}.table_info(\"{table}\")"))?;
                let rows = statement.query_map([], |row| row.get::<_, String>(1))?;
                Ok(rows.filter_map(Result::ok).collect())
            };
            let live_columns = columns("main")?;
            let common: Vec<String> = columns("bak")?
                .into_iter()
                .filter(|column| live_columns.contains(column))
                .collect();
            if common.is_empty() {
                continue;
            }
            let list = common
                .iter()
                .map(|column| format!("\"{column}\""))
                .collect::<Vec<_>>()
                .join(", ");
            connection.execute(
                &format!(
                    "INSERT OR IGNORE INTO \"{table}\" ({list}) SELECT {list} FROM bak.\"{table}\""
                ),
                [],
            )?;
        }
        Ok(())
    })();
    let _ = connection.execute("DETACH DATABASE bak", []);
    merged?;
    Ok(true)
}

/// Removes log-out marks (and their done files) in the data
/// folder and each account folder in it. Only after a restore
/// has put its data in place: that data is the account now, not
/// the logged-out one the marks were deleting.
fn clear_logout_marks(data_dir: &Path) {
    let mut dirs = vec![data_dir.to_owned()];
    if let Ok(accounts) = fs::read_dir(data_dir.join(ACCOUNTS)) {
        dirs.extend(
            accounts
                .filter_map(Result::ok)
                .map(|account| account.path())
                .filter(|path| path.is_dir()),
        );
    }
    for dir in dirs {
        for name in [
            "logged-out",
            "logged-out-messages-cleared",
            "logged-out-chats-cleared",
        ] {
            let _ = fs::remove_file(dir.join(name));
        }
    }
}

/// Names the restored account as owner of its stores when the
/// backup's stores never learned it: pairing claims a non-empty
/// unnamed store by backing it up whole and clearing it, so a
/// restore whose owner table is empty would be wiped by the very
/// linking it asks for — chats first, which has no known-phone
/// guard. The restored `account.conf` phone is the proof.
fn seed_restored_owners(data_dir: &Path) {
    let mut dirs = vec![data_dir.to_owned()];
    if let Ok(accounts) = fs::read_dir(data_dir.join(ACCOUNTS)) {
        dirs.extend(
            accounts
                .filter_map(Result::ok)
                .map(|account| account.path())
                .filter(|path| path.is_dir()),
        );
    }
    for dir in dirs {
        let Ok(conf) = fs::read_to_string(dir.join("account.conf")) else {
            continue;
        };
        let Some(phone) = conf.lines().find_map(|line| line.strip_prefix("phone=")) else {
            continue;
        };
        let digits: String = phone.chars().filter(char::is_ascii_digit).collect();
        if digits.is_empty() {
            continue;
        }
        let jid = format!("{digits}@s.whatsapp.net");
        for name in ["messages.db", "chats.db"] {
            let database = dir.join(name);
            if !database.exists() {
                continue;
            }
            let seeded = (|| -> rusqlite::Result<bool> {
                let connection = rusqlite::Connection::open(&database)?;
                if name == "messages.db" {
                    apply_key(&connection, &database)?;
                }
                let has = |table: &str| -> rusqlite::Result<bool> {
                    connection.query_row(
                        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
                        [table],
                        |row| row.get(0),
                    )
                };
                if !has("owner")? {
                    return Ok(false);
                }
                let owner: Option<String> = connection
                    .query_row("SELECT jid FROM owner LIMIT 1", [], |row| row.get(0))
                    .map(Some)
                    .or_else(|error| match error {
                        rusqlite::Error::QueryReturnedNoRows => Ok(None),
                        error => Err(error),
                    })?;
                // A restore supersedes an old blocked claim, and an
                // owner written with a device part is this account:
                // seed/normalize and clear the block, or linking
                // backs the restored store up whole to a `.bak` and
                // clears it as a stranger's.
                if let Some(owner) = &owner {
                    let only_digits = |text: &str| -> String {
                        text.chars().filter(char::is_ascii_digit).collect()
                    };
                    if only_digits(owner.split('@').next().unwrap_or(owner)) != digits {
                        return Ok(false);
                    }
                    connection.execute("DELETE FROM owner", [])?;
                }
                if has("owner_blocked")? {
                    connection.execute("DELETE FROM owner_blocked", [])?;
                }
                connection.execute("INSERT INTO owner (jid) VALUES (?1)", [&jid])?;
                Ok(true)
            })();
            match seeded {
                Ok(true) => tracing::info!(
                    store = name,
                    "restored store owner seeded from account.conf; linking will keep it"
                ),
                Ok(false) => {}
                Err(error) => tracing::warn!(
                    %error,
                    store = name,
                    "could not seed restored store owner"
                ),
            }
        }
    }
}

/// Keeps the media folder picked for a restore until the restart
/// that puts it in place: `None` is the default media folder.
pub(crate) fn note_restore_media(data_dir: &Path, media: Option<&Path>) -> Result<(), BackupError> {
    let marker = data_dir.join(RESTORE_MEDIA);
    let text = media.map_or_else(
        || "default".to_owned(),
        |folder| folder.display().to_string(),
    );
    fs::write(&marker, text).map_err(|error| BackupError::io(&marker, error))
}

/// Points every account's `media_copies` at `target` — empty for
/// the default media folder — so media downloaded after a restore
/// goes where the restored media landed.
fn set_media_copies(data_dir: &Path, target: Option<&Path>) {
    let mut confs = vec![data_dir.join("conversation.conf")];
    if let Ok(accounts) = fs::read_dir(data_dir.join(ACCOUNTS)) {
        confs.extend(
            accounts
                .filter_map(Result::ok)
                .map(|account| account.path().join("conversation.conf")),
        );
    }
    for conf in confs {
        // A missing conf is written fresh: skipping it would
        // silently lose the media-folder choice.
        let text = fs::read_to_string(&conf).unwrap_or_default();
        let value = target.map_or_else(String::new, |folder| folder.display().to_string());
        let mut lines: Vec<String> = text
            .lines()
            .filter(|line| {
                line.split_once('=').is_none_or(|(key, _)| {
                    !matches!(key.trim(), "media_copies" | "media_folder_chosen")
                })
            })
            .map(str::to_owned)
            .collect();
        lines.push(format!("media_copies={value}"));
        lines.push("media_folder_chosen=on".to_owned());
        let _ = fs::write(&conf, lines.join("\n") + "\n");
    }
}

/// The account folders this staged restore actually holds: the
/// root account when anything but the manifest, direct-media note
/// or `accounts` itself was staged for it, and each staged
/// `accounts/<name>`. Read before placing moves the files out.
fn staged_restore_dirs(data_dir: &Path, pending: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let staged_root = fs::read_dir(pending).is_ok_and(|entries| {
        entries.filter_map(Result::ok).any(|entry| {
            !matches!(
                entry.file_name().to_string_lossy().as_ref(),
                MANIFEST | DIRECT_MEDIA | ACCOUNTS
            )
        })
    });
    if staged_root {
        dirs.push(data_dir.to_owned());
    }
    if let Ok(accounts) = fs::read_dir(pending.join(ACCOUNTS)) {
        dirs.extend(
            accounts
                .filter_map(Result::ok)
                .map(|account| data_dir.join(ACCOUNTS).join(account.file_name())),
        );
    }
    dirs
}

/// Marks each account this restore actually staged with
/// `restore_done=on` in its `conversation.conf`, preserving its
/// other settings. Only an actual restore placed by `finish_into`
/// may claim "Backup restored" at pairing: a media folder kept
/// through log out is not a restore, and an account that merely
/// already existed beside the restored one is not marked. Log
/// out's conversation trim keeps only the media-folder lines, so
/// this mark goes with the logged-out account; linking clears it.
fn mark_restore_done(dirs: &[PathBuf]) {
    for dir in dirs.iter().filter(|dir| dir.is_dir()) {
        let conf = dir.join("conversation.conf");
        let text = fs::read_to_string(&conf).unwrap_or_default();
        let mut lines: Vec<String> = text
            .lines()
            .filter(|line| {
                line.split_once('=')
                    .is_none_or(|(key, _)| key.trim() != "restore_done")
            })
            .map(str::to_owned)
            .collect();
        lines.push("restore_done=on".to_owned());
        let _ = fs::write(&conf, lines.join("\n") + "\n");
    }
}

/// [`finish`], with where restored downloads land named: the
/// default `Downloads/YAYAChats` root, so chats find their files
/// in the account/chat/date shape they were packed in. App data
/// itself stays in the data folder.
fn finish_into(
    data_dir: &Path,
    downloads: Option<PathBuf>,
    media_chosen: bool,
    progress: &(dyn Fn(RestoreProgress) + Sync),
) -> Result<bool, BackupError> {
    // An unpack that never finished is not a restore: clear the
    // partial staging at startup so it does not hold its space (a
    // big backup's worth) forever. The pending restore, if any, is
    // whole and stays until placed below.
    let _ = clear_staging(&data_dir.join(UNPACKING));
    let pending = data_dir.join(PENDING);
    if !pending.is_dir() {
        return Ok(false);
    }
    // Which accounts this restore holds, read now: placing below
    // moves the staged files out, and only these accounts may be
    // marked restored once the whole restore is in place.
    let restored_dirs = staged_restore_dirs(data_dir, &pending);
    // A finish before fix202 deleted the manifest, then failed:
    // the pending restore is whole (it was verified before it
    // was staged) but manifestless. Recover it instead of
    // stranding its media in restore.pending forever; the old
    // download roots are unknown, so stored paths keep naming
    // them and the index/layout lookup relinks the bubbles.
    let manifest = fs::read_to_string(pending.join(MANIFEST))
        .ok()
        .as_deref()
        .and_then(Manifest::parse)
        .unwrap_or_else(|| {
            let packed = pending.join(DOWNLOADS);
            let places = fs::read_dir(&packed)
                .map(|entries| entries.filter_map(Result::ok).count())
                .unwrap_or_default();
            Manifest {
                data_dir: data_dir.to_owned(),
                kind: Kind::Full,
                download_roots: vec![data_dir.to_owned(); places],
                media: true,
            }
        });
    // The manifest stays until the restore is whole: deleting
    // it first made any failure (a rename across drives, say)
    // unretryable, the media stranded in restore.pending.
    // Media extracted direct at unpack time is already in the
    // chosen folder; the marker says how much, for the summary and
    // the stored-path rewrite below.
    let direct: Option<(u64, u64)> = fs::read_to_string(pending.join(DIRECT_MEDIA))
        .ok()
        .and_then(|text| {
            let mut parts = text.split_whitespace();
            Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
        });
    let (files_total, bytes_total) = count_tree(&pending);
    let placed = std::cell::Cell::new((0u64, 0u64));
    let report = |bytes: u64| {
        let (files, done) = placed.get();
        placed.set((files + 1, done + bytes));
        progress(RestoreProgress {
            stage: "Placing restored files",
            files_done: files + 1,
            files_total,
            bytes_done: done + bytes,
            bytes_total,
        });
    };
    progress(RestoreProgress {
        stage: "Placing restored files",
        files_done: 0,
        files_total,
        bytes_done: 0,
        bytes_total,
    });
    let stage = |stage: &'static str| {
        let (files, bytes) = placed.get();
        tracing::info!(stage, "restore placement stage");
        progress(RestoreProgress {
            stage,
            files_done: files,
            files_total,
            bytes_done: bytes,
            bytes_total,
        });
    };
    let mut databases = Vec::new();
    let entries = fs::read_dir(&pending).map_err(|error| BackupError::io(&pending, error))?;
    for entry in entries {
        let entry = entry.map_err(|error| BackupError::io(&pending, error))?;
        if entry.file_name() == DOWNLOADS
            || entry.file_name() == MANIFEST
            || entry.file_name() == DIRECT_MEDIA
        {
            continue;
        }
        place(
            &entry.path(),
            &data_dir.join(entry.file_name()),
            &mut databases,
            &report,
        )?;
    }
    // The packed download folders go back to the download root,
    // merging with what is there, never into the data folder:
    // chats look for their media under Downloads/YAYAChats.
    let packed = pending.join(DOWNLOADS);
    let target = downloads.unwrap_or_else(|| data_dir.join(DOWNLOADS));
    // An index already in the target names files downloaded since
    // the backup; its lines survive the restored index landing.
    // Index lines from the target and from every packed root
    // survive: placing root after root, the last index file
    // would otherwise overwrite the earlier roots' lines and
    // their bubbles would not find files that did land.
    stage("Merging media index");
    let mut index_lines: Vec<String> = Vec::new();
    let mut index_seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let note_index =
        |text: &str, lines: &mut Vec<String>, seen: &mut std::collections::HashSet<String>| {
            for line in text.lines().filter(|line| !line.is_empty()) {
                if seen.insert(line.to_owned()) {
                    lines.push(line.to_owned());
                }
            }
        };
    note_index(
        &fs::read_to_string(target.join("yayachats-media-index.json")).unwrap_or_default(),
        &mut index_lines,
        &mut index_seen,
    );
    // An old backup can hold the data folder inside a download
    // root; never place that subtree over the live data folder.
    let skip_data = (target != data_dir && data_dir.starts_with(&target)).then_some(data_dir);
    let packed_stats = media_stats(&packed, None);
    let mut placed_downloads = false;
    if packed.is_dir() {
        for (place_no, _) in manifest.download_roots.iter().enumerate() {
            let from = packed.join(place_no.to_string());
            if from.is_dir() {
                note_index(
                    &fs::read_to_string(from.join("yayachats-media-index.json"))
                        .unwrap_or_default(),
                    &mut index_lines,
                    &mut index_seen,
                );
                let mut ignored = Vec::new();
                place_excluding(&from, &target, &mut ignored, skip_data, &report)?;
                placed_downloads = true;
            }
        }
    }
    // Databases placed by an earlier, failed finish are already
    // in the data folder; their stored paths still need the
    // rewrite below, so collect what is there, not only what
    // this run placed.
    {
        let mut dirs = vec![data_dir.to_owned()];
        if let Ok(accounts) = fs::read_dir(data_dir.join(ACCOUNTS)) {
            dirs.extend(
                accounts
                    .filter_map(Result::ok)
                    .map(|account| account.path())
                    .filter(|path| path.is_dir()),
            );
        }
        for dir in dirs {
            if let Ok(entries) = fs::read_dir(&dir) {
                for entry in entries.filter_map(Result::ok) {
                    let path = entry.path();
                    if is_database(&path) && !databases.contains(&path) {
                        databases.push(path);
                    }
                }
            }
        }
    }
    stage("Updating stored paths");
    if manifest.data_dir != data_dir {
        for database in &databases {
            // fix584: a failed path rewrite must not strand
            // restore.pending and repeat the whole restore every
            // startup; the media index relinks bubbles anyway.
            if let Err(error) = crate::paths::moved(database, &manifest.data_dir, data_dir) {
                tracing::warn!(%error, database = %database.display(), "could not rewrite stored paths; restore continues");
            }
        }
    }
    if placed_downloads || direct.is_some() {
        for database in &databases {
            for root in &manifest.download_roots {
                if root != &target
                    && let Err(error) = crate::paths::moved(database, root, &target)
                {
                    tracing::warn!(%error, database = %database.display(), "could not rewrite stored media paths; restore continues");
                }
            }
        }
        if !index_lines.is_empty() {
            let index = target.join("yayachats-media-index.json");
            let _ = fs::write(&index, index_lines.join("\n") + "\n");
        }
        let (files, bytes) = direct.unwrap_or(packed_stats);
        tracing::info!(
            media_folder = %target.display(),
            media_files = files,
            media_bytes = bytes,
            "restore summary: media files restored to the chosen media folder"
        );
    }
    if !placed_downloads && direct.is_none() {
        tracing::warn!(
            media_folder = %target.display(),
            "restore placed no media: the backup held no download folders"
        );
    }
    stage("Finishing restore");
    if media_chosen {
        // The picked folder (or the default, clearing the old
        // choice the backup carried) is where coming media goes.
        let chosen = (target != data_dir.join(DOWNLOADS)).then_some(target.as_path());
        let default = default_download_root();
        set_media_copies(
            data_dir,
            chosen.filter(|folder| Some(*folder) != default.as_deref()),
        );
    }
    // A settings import stages its chat state beside the files; it goes
    // into the databases now that they are in place. Failing that must
    // not undo the files already restored.
    if let Err(error) = crate::settings_zip::apply_state(data_dir) {
        tracing::error!(%error, "could not apply the imported settings state");
    }
    mark_restore_done(&restored_dirs);
    // The restore is whole; staging that will not delete (a locked
    // file) is moved aside by clear_staging, not a failed restore.
    clear_staging(&pending)?;
    Ok(true)
}

/// Moves `from` to `to`; folders merge, so files downloaded since the
/// backup stay. What `to` already holds is first moved aside and only
/// dropped once the restored file is in place, so a failure between
/// leaves the original whole instead of gone. A database's journal
/// moves aside with it and goes the same way.
/// The databases placed are added to `databases`.
fn place(
    from: &Path,
    to: &Path,
    databases: &mut Vec<PathBuf>,
    report: &dyn Fn(u64),
) -> Result<(), BackupError> {
    place_excluding(from, to, databases, None, report)
}

/// Files and bytes under `dir`, for restore progress.
fn count_tree(dir: &Path) -> (u64, u64) {
    let mut total = (0, 0);
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            if path.is_dir() {
                let inside = count_tree(&path);
                total.0 += inside.0;
                total.1 += inside.1;
            } else {
                total.0 += 1;
                total.1 += entry.metadata().map(|m| m.len()).unwrap_or_default();
            }
        }
    }
    total
}

/// [`place`], never placing into `skip` or under it.
fn place_excluding(
    from: &Path,
    to: &Path,
    databases: &mut Vec<PathBuf>,
    skip: Option<&Path>,
    report: &dyn Fn(u64),
) -> Result<(), BackupError> {
    if Some(to) == skip {
        return Ok(());
    }
    if from.is_dir() && (to.is_dir() || !to.exists()) {
        fs::create_dir_all(to).map_err(|error| BackupError::io(to, error))?;
        let entries = fs::read_dir(from).map_err(|error| BackupError::io(from, error))?;
        for entry in entries {
            let entry = entry.map_err(|error| BackupError::io(from, error))?;
            place_excluding(
                &entry.path(),
                &to.join(entry.file_name()),
                databases,
                skip,
                report,
            )?;
        }
        return Ok(());
    }
    // Everything the swap sets aside, as (aside, original) pairs.
    let mut aside: Vec<(PathBuf, PathBuf)> = Vec::new();
    let set_aside = |path: &Path, aside: &mut Vec<(PathBuf, PathBuf)>| {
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
        // Pending sits in the data folder, the chosen media
        // folder can be another drive: rename cannot cross
        // drives, so fall back to copy-then-remove.
        fs::rename(from, to).or_else(|_| {
            fs::copy(from, to)
                .map_err(|error| {
                    let _ = fs::remove_file(to);
                    BackupError::io(to, error)
                })
                .and_then(|_| fs::remove_file(from).map_err(|e| BackupError::io(from, e)))
        })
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
            report(fs::metadata(to).map(|m| m.len()).unwrap_or_default());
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
    use crate::key::BackupKey;

    fn kept_names(names: &[&str]) -> Vec<String> {
        names
            .iter()
            .filter(|name| kept(Path::new(name), false, true))
            .map(ToString::to_string)
            .collect()
    }

    #[test]
    fn stale_staging_clears_readonly_files_and_a_file_in_its_place() {
        let root = std::env::temp_dir().join(format!("yayachats-staging-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        // A stale restore.pending holding a read-only file: the
        // Windows "Access is denied" that blocked restoring again.
        let pending = root.join(PENDING);
        fs::create_dir_all(pending.join("nested")).unwrap();
        let locked = pending.join("nested").join("messages.db");
        fs::write(&locked, b"old").unwrap();
        let mut perms = fs::metadata(&locked).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&locked, perms).unwrap();
        clear_staging(&pending).unwrap();
        assert!(!pending.exists());
        // Staging left as a plain file clears too, and clearing
        // what is not there is fine.
        let partial = root.join(UNPACKING);
        fs::create_dir_all(&root).unwrap();
        fs::write(&partial, b"stale").unwrap();
        clear_staging(&partial).unwrap();
        assert!(!partial.exists());
        clear_staging(&partial).unwrap();
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_full_backup_keeps_everything_but_the_link_and_this_computer() {
        let names = [
            "messages.db",
            "messages.db-wal",
            "session.db",
            "themes.conf",
            "models/ggml.bin",
            "icons/app.png",
            "avatars/a.jpg",
            "updates/pkg.bin",
            "media-cache/ab/cdef.jpg",
            "accounts/2/media-cache/ab/cdef.jpg",
            "accounts/2/updates/pkg.bin",
            "media/A.jpg",
            "media/thumbs/A.jpg",
            "media/stickers/B.webp",
            "media/recordings/call.mp4",
            "natizap.port",
            "natizap.lock",
            "accounts/2/session.db",
            "accounts/2/chats.db",
            "accounts/2/media/thumbs/C.jpg",
            "accounts/2/models/m.bin",
            "cloud.conf",
            "cloud-upload.conf",
            "cloud-staging/natizap-full-x.natizap-backup",
            "restore.pending/themes.conf",
            "download.partial",
            "yayachats-full-2027-01-01.yayachats-backup",
        ];
        assert_eq!(
            kept_names(&names),
            // fix588: whitelist even with media; chosen media
            // folder is the only media packed.
            ["messages.db", "themes.conf", "accounts/2/chats.db"]
        );
    }

    #[test]
    fn database_only_keeps_no_media_folders() {
        // fix579: media/avatars/models/updates inside the data
        // folder (and each account's) stay out; databases and
        // settings stay in.
        for name in [
            "media/A.jpg",
            "avatars/a.jpg",
            "models/ggml.bin",
            "updates/pkg.bin",
            "accounts/2/media/thumbs/C.jpg",
            "accounts/2/models/m.bin",
            "media-cache/ab/cdef.jpg",
            "recordings/call.mp4",
            "dictionaries/en.dic",
            "yayachats.log",
            "accounts/2/media-cache/ab/cdef.jpg",
            // fix585: the whitelist leaves every other folder
            // out whole, named or not, and backup files too.
            "drafts/chat/photo.jpg",
            "icons/app.png",
            "some-new-folder/big.bin",
            "accounts/2/drafts/chat/photo.jpg",
            "accounts/2/some-new-folder/big.bin",
            "yayachats-full-2027-01-01.yayachats-backup",
            "call-message.ogg",
        ] {
            assert!(!kept(Path::new(name), false, false), "{name}");
        }
        for name in [
            "messages.db",
            "messages.db.key",
            "themes.conf",
            "themes/mine.toml",
            "spelling.txt",
            "accounts/2/chats.db",
            "accounts/2/messages.db.key",
            "accounts/2/conversation.conf",
        ] {
            assert!(kept(Path::new(name), false, false), "{name}");
        }
    }

    #[test]
    fn folder_copies_of_root_media_dedupe() {
        // fix587: copies in any data-folder folder dedupe
        // against the download roots; databases, settings and
        // themes never do.
        let roots: HashSet<(String, u64)> = [("a.jpg".to_owned(), 10), ("b.ogg".to_owned(), 5)]
            .into_iter()
            .collect();
        for name in [
            "media/a.jpg",
            "avatars/a.jpg",
            "recordings/b.ogg",
            "accounts/2/media/a.jpg",
            "accounts/2/recordings/b.ogg",
        ] {
            let size = if name.ends_with("a.jpg") { 10 } else { 5 };
            assert!(duplicate_media(Path::new(name), size, &roots), "{name}");
        }
        for name in [
            "a.jpg",
            "themes/a.jpg",
            "accounts/2/a.jpg",
            "accounts/2/themes/a.jpg",
            "media/other.jpg",
        ] {
            assert!(!duplicate_media(Path::new(name), 10, &roots), "{name}");
        }
    }

    #[test]
    fn download_roots_keep_media_and_index_but_not_backups() {
        let names = [
            "yayachats-downloads/0/+260/Chat/2026-12-20/Download/a.jpg",
            "yayachats-downloads/0/yayachats-media-index.json",
            "yayachats-downloads/0/yayachats-full-x.yayachats-backup",
            "yayachats-downloads/0/half.partial",
        ];
        let held: Vec<&str> = names
            .iter()
            .filter(|name| kept(Path::new(name), true, true))
            .copied()
            .collect();
        assert_eq!(held, names[..2]);
        // The same names in the data folder stay left out.
        assert!(!kept(Path::new(names[0]), false, true));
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
        assert!(place(&root.join("missing.db"), &database, &mut databases, &|_| {}).is_err());
        assert_eq!(fs::read(&database)?, b"original");
        assert_eq!(fs::read(root.join("messages.db-wal"))?, b"journal");
        assert!(databases.is_empty());
        // A place that works drops the aside and the old journal.
        let restored = root.join("restored.db");
        fs::write(&restored, b"restored")?;
        place(&restored, &database, &mut databases, &|_| {})?;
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
        pack(&old, &backup, &Sealer::Key(lock), Kind::Full, true, &|_, _| {})?;
        drop(database);
        let (wrong, _) = BackupKey::generate();
        assert!(matches!(
            unpack(&backup, &Opener::Key(wrong), &new, None, &|_, _, _| {}),
            Err(BackupError::WrongKey)
        ));
        assert!(!finish(&new)?, "nothing waits after a failed restore");

        unpack(&backup, &Opener::Key(key), &new, None, &|_, _, _| {})?;
        assert!(finish(&new)?);
        assert_eq!(fs::read(new.join("session.db"))?, b"new keys");
        assert_eq!(fs::read(new.join("themes.conf"))?, b"theme=Nord\n");
        // fix588: media inside the data folder no longer packs
        // (chosen media folder only, covered by the downloads
        // test below); the stored path still points at the new
        // folder.
        assert!(!new.join("media").join("a.jpg").exists());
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
    #[test]
    fn a_full_backup_restores_downloads_into_the_download_root()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = std::env::temp_dir().join(format!("natizap-downloads-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (old, new) = (root.join("old"), root.join("new"));
        let (old_root, new_root) = (root.join("old-downloads"), root.join("YAYAChats"));
        let chat = Path::new("+260971234567")
            .join("Chat")
            .join("2026-12-16")
            .join("Download");
        fs::create_dir_all(old.join("media"))?;
        fs::create_dir_all(old_root.join(&chat))?;
        fs::create_dir_all(&new)?;
        fs::write(
            old.join("conversation.conf"),
            format!("media_copies={}\n", old_root.display()),
        )?;
        fs::write(old_root.join(&chat).join("a.jpg"), b"jpeg")?;
        fs::write(
            old_root.join("yayachats-media-index.json"),
            b"{\"message_id\":\"A\"}\n",
        )?;
        fs::write(
            old_root.join("yayachats-full-x.yayachats-backup"),
            b"old backup",
        )?;
        let database = rusqlite::Connection::open(old.join("messages.db"))?;
        database.execute_batch("CREATE TABLE m (file TEXT);")?;
        database.execute(
            "INSERT INTO m VALUES (?1)",
            [old_root.join(&chat).join("a.jpg").to_string_lossy()],
        )?;
        drop(database);

        let (key, lock) = BackupKey::generate();
        let backup = root.join("one.yayachats-backup");
        pack(&old, &backup, &Sealer::Key(lock), Kind::Full, true, &|_, _| {})?;
        // Media extracts direct to the chosen root at unpack time:
        // already there before the restart placement, and nothing
        // staged under restore.pending.
        unpack(
            &backup,
            &Opener::Key(key),
            &new,
            Some(&new_root),
            &|_, _, _| {},
        )?;
        assert_eq!(fs::read(new_root.join(&chat).join("a.jpg"))?, b"jpeg");
        assert!(!new.join(PENDING).join(DOWNLOADS).exists());
        assert!(finish_into(&new, Some(new_root.clone()), true, &|_| {})?);
        // Back in the download root in account/chat/date shape, not
        // in the data folder, and the chat's path points at it.
        assert_eq!(fs::read(new_root.join(&chat).join("a.jpg"))?, b"jpeg");
        assert_eq!(
            fs::read(new_root.join("yayachats-media-index.json"))?,
            b"{\"message_id\":\"A\"}\n"
        );
        // The folder the media landed in is the media folder now.
        let conf = fs::read_to_string(new.join("conversation.conf"))?;
        assert!(
            conf.contains(&format!("media_copies={}", new_root.display())),
            "{conf}"
        );
        assert!(!new.join(DOWNLOADS).exists());
        assert!(!new_root.join("yayachats-full-x.yayachats-backup").exists());
        let file: String = rusqlite::Connection::open(new.join("messages.db"))?.query_row(
            "SELECT file FROM m",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(file, new_root.join(&chat).join("a.jpg").to_string_lossy());
        let _ = fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn a_restore_after_log_out_keeps_the_chosen_media_folder()
    -> Result<(), Box<dyn std::error::Error>> {
        // Mahmoud's sequence: log out (mark left behind), restore
        // at the pairing screen choosing D:\\WA-Data, restart.
        // finish() must put the restore in place AND clear the
        // log-out mark, or accounts() later this start deletes
        // the restored stores and conversation.conf — media
        // choice included — and new media lands in the default
        // Downloads/YAYAChats instead of the chosen folder.
        let root =
            std::env::temp_dir().join(format!("natizap-restore-logout-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (old, new) = (root.join("old"), root.join("new"));
        let (old_root, chosen) = (root.join("old-downloads"), root.join("WA-Data"));
        let chat = Path::new("+260961717804")
            .join("Chat")
            .join("2026-12-18")
            .join("Download");
        fs::create_dir_all(old_root.join(&chat))?;
        fs::create_dir_all(&new)?;
        fs::write(
            old.join("conversation.conf"),
            format!("media_copies={}\n", old_root.display()),
        )
        .or_else(|_| {
            fs::create_dir_all(&old)?;
            fs::write(
                old.join("conversation.conf"),
                format!("media_copies={}\n", old_root.display()),
            )
        })?;
        fs::write(old.join("logged-out"), b"delete_downloads=no\n")?;
        fs::write(old_root.join(&chat).join("a.jpg"), b"jpeg")?;
        fs::write(
            old.join("account.conf"),
            "name=Mahmoud\nphone=+260961717804\n",
        )?;
        rusqlite::Connection::open(old.join("messages.db"))?.execute_batch(
            "CREATE TABLE m (file TEXT); CREATE TABLE owner (jid TEXT PRIMARY KEY);",
        )?;
        rusqlite::Connection::open(old.join("chats.db"))?.execute_batch(
            "CREATE TABLE c (t TEXT); INSERT INTO c VALUES ('chat');              CREATE TABLE owner (jid TEXT PRIMARY KEY);",
        )?;

        let (key, lock) = BackupKey::generate();
        let backup = root.join("one.yayachats-backup");
        pack(&old, &backup, &Sealer::Key(lock), Kind::Full, true, &|_, _| {})?;
        // The pairing screen after the log out: mark still there.
        fs::write(new.join("logged-out"), b"delete_downloads=no\n")?;
        unpack(
            &backup,
            &Opener::Key(key),
            &new,
            Some(&chosen),
            &|_, _, _| {},
        )?;
        note_restore_media(&new, Some(&chosen))?;
        assert!(finish(&new)?);
        assert!(!new.join("logged-out").exists(), "log-out mark cleared");
        assert!(new.join("messages.db").exists(), "restored store stays");
        assert_eq!(fs::read(chosen.join(&chat).join("a.jpg"))?, b"jpeg");
        let conf = fs::read_to_string(new.join("conversation.conf"))?;
        assert!(
            conf.contains(&format!("media_copies={}", chosen.display())),
            "{conf}"
        );
        assert!(conf.contains("media_folder_chosen=on"), "{conf}");
        assert!(conf.contains("restore_done=on"), "{conf}");
        // Unnamed restored stores are seeded with the account's
        // number, or pairing would clear them as a stranger's.
        for name in ["messages.db", "chats.db"] {
            let owner: String = rusqlite::Connection::open(new.join(name))?.query_row(
                "SELECT jid FROM owner LIMIT 1",
                [],
                |row| row.get(0),
            )?;
            assert_eq!(owner, "260961717804@s.whatsapp.net", "{name}");
        }
        let _ = fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn a_settings_backup_carries_no_databases_and_keeps_the_link()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = std::env::temp_dir().join(format!("natizap-light-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (old, new) = (root.join("old"), root.join("new"));
        fs::create_dir_all(&old)?;
        fs::create_dir_all(&new)?;
        fs::write(old.join("crm.conf"), b"notes")?;
        fs::write(old.join("focus.conf"), b"dnd=on\n")?;
        fs::write(old.join("session.db"), b"old keys")?;
        fs::write(old.join("cloud.conf"), b"google_refresh=secret\n")?;
        rusqlite::Connection::open(old.join("messages.db"))?
            .execute_batch("CREATE TABLE m (t TEXT); INSERT INTO m VALUES ('hi');")?;
        fs::write(new.join("session.db"), b"new keys")?;
        fs::write(new.join("crm.conf"), b"other notes")?;

        let (key, lock) = BackupKey::generate();
        let backup = root.join("natizap-settings-x.natizap-backup");
        pack(&old, &backup, &Sealer::Key(lock), Kind::Light, true, &|_, _| {})?;
        unpack(&backup, &Opener::Key(key), &new, None, &|_, _, _| {})?;
        assert!(finish(&new)?);
        assert_eq!(fs::read(new.join("crm.conf"))?, b"notes");
        assert_eq!(fs::read(new.join("focus.conf"))?, b"dnd=on\n");
        assert_eq!(fs::read(new.join("session.db"))?, b"new keys");
        assert!(
            !new.join("messages.db").exists(),
            "no databases in a light backup"
        );
        assert!(!new.join("cloud.conf").exists(), "no cloud tokens either");
        let _ = fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn a_failed_finish_retries_and_media_lands_in_the_chosen_folder()
    -> Result<(), Box<dyn std::error::Error>> {
        // Mahmoud: restore choosing D:\\WA-Data, media nowhere
        // to be found. A finish that fails partway (rename
        // across drives from AppData pending to D:) deleted the
        // manifest first, so no retry could ever place the
        // media stranded in restore.pending.
        let root = std::env::temp_dir().join(format!("natizap-retry-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (new, old_root) = (root.join("new"), root.join("old-downloads"));
        let chat = Path::new("+260961717804")
            .join("Chat")
            .join("2026-12-18")
            .join("Download");
        let pending = new.join(PENDING);
        fs::create_dir_all(pending.join(DOWNLOADS).join("0").join(&chat))?;
        fs::write(
            pending.join(MANIFEST),
            format!(
                "format=1\nkind=full\ndata_dir={}\ndownload_root_0={}\n",
                root.join("old").display(),
                old_root.display()
            ),
        )?;
        let database = rusqlite::Connection::open(pending.join("messages.db"))?;
        database.execute_batch("CREATE TABLE m (file TEXT);")?;
        database.execute(
            "INSERT INTO m VALUES (?1)",
            [old_root.join(&chat).join("a.jpg").to_string_lossy()],
        )?;
        drop(database);
        fs::write(
            pending.join(DOWNLOADS).join("0").join(&chat).join("a.jpg"),
            b"jpeg",
        )?;
        fs::write(
            pending
                .join(DOWNLOADS)
                .join("0")
                .join("yayachats-media-index.json"),
            b"{\"message_id\":\"A\"}\n",
        )?;
        // The chosen folder cannot be made yet: finish fails.
        let blocker = root.join("blocker");
        fs::write(&blocker, b"file")?;
        let chosen = blocker.join("WA-Data");
        assert!(finish_into(&new, Some(chosen.clone()), true, &|_| {}).is_err());
        assert!(
            pending.join(MANIFEST).exists(),
            "manifest survives for retry"
        );
        // Retry with the folder makeable: media lands chosen,
        // index lines from before and the backup both kept.
        fs::remove_file(&blocker)?;
        fs::create_dir_all(&chosen)?;
        fs::write(
            chosen.join("yayachats-media-index.json"),
            b"{\"message_id\":\"B\"}\n",
        )?;
        assert!(finish_into(&new, Some(chosen.clone()), true, &|_| {})?);
        assert_eq!(fs::read(chosen.join(&chat).join("a.jpg"))?, b"jpeg");
        let index = fs::read_to_string(chosen.join("yayachats-media-index.json"))?;
        assert!(
            index.contains("\"A\"") && index.contains("\"B\""),
            "{index}"
        );
        let conf = fs::read_to_string(new.join("conversation.conf"))?;
        assert!(
            conf.contains(&format!("media_copies={}", chosen.display())),
            "{conf}"
        );
        let file: String = rusqlite::Connection::open(new.join("messages.db"))?.query_row(
            "SELECT file FROM m",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(file, chosen.join(&chat).join("a.jpg").to_string_lossy());
        assert!(!pending.exists());
        // Stranded by the old code: pending whole, manifest
        // already deleted. The next finish recovers the media.
        fs::create_dir_all(pending.join(DOWNLOADS).join("0").join(&chat))?;
        fs::write(
            pending.join(DOWNLOADS).join("0").join(&chat).join("b.jpg"),
            b"jpeg2",
        )?;
        assert!(finish_into(&new, Some(chosen.clone()), true, &|_| {})?);
        assert_eq!(fs::read(chosen.join(&chat).join("b.jpg"))?, b"jpeg2");
        assert!(!pending.exists());
        let _ = fs::remove_dir_all(&root);
        Ok(())
    }
}
