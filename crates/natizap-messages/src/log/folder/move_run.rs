//! Running a kept download-folder move (see `move_job` for the
//! job itself): planning it if that is still to do, moving every
//! planned file without replacing anything, pointing recorded
//! paths at the moved files in batches, and reporting progress
//! as it goes. Anything short of every file moved ends not done
//! with the job kept, so the next start resumes it.

use std::collections::HashSet;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use natizap_protocol::ChatId;

use super::move_job::{MoveJob, MoveProgress, MoveState, Phase};
use super::move_plan::plan_move;
use super::number_folder_name;
use crate::store::MessageStore;

/// Sends progress at most every so often, and always when forced:
/// thousands of small files must not flood the window, and the
/// file moving now still changes on screen as it goes.
struct Reporter<'a> {
    send: &'a mut dyn FnMut(MoveProgress),
    last: Option<Instant>,
}

impl Reporter<'_> {
    fn report(&mut self, progress: &MoveProgress, force: bool) {
        if force
            || self
                .last
                .is_none_or(|last| last.elapsed() >= Duration::from_millis(100))
        {
            self.last = Some(Instant::now());
            (self.send)(progress.clone());
        }
    }
}

/// Runs `job` to its end or as far as it gets, reporting progress
/// as it goes: keeps the job before planning and the plan before
/// moving (unless `persisted`, a resumed job already kept), moves
/// every planned file, points recorded paths at the moved files
/// in batches and at the end, and ends `Finishing` only when
/// every file moved — the caller then switches the setting and
/// removes the job. Anything short of that ends `NotDone` with
/// the job kept, so the next start resumes it. Blocking file
/// work: run off the UI thread.
pub(super) fn execute(
    mut job: MoveJob,
    job_path: &Path,
    store_path: &Path,
    media_dir: &Path,
    persisted: bool,
    send: &mut dyn FnMut(MoveProgress),
) -> MoveProgress {
    let mut progress = MoveProgress::preparing(job.new_root.clone(), true);
    progress.report.left = job.left;
    let mut reporter = Reporter { send, last: None };
    reporter.report(&progress, true);

    if !persisted && let Err(reason) = job.write(job_path) {
        // Nothing has moved and no job is kept: say so, and the
        // user can try again instead of resuming nothing.
        progress.state = MoveState::NotDone;
        progress.error = Some(reason);
        progress.resumable = false;
        reporter.report(&progress, true);
        return progress;
    }

    if job.phase == Phase::Planning {
        let locations =
            match MessageStore::open(store_path).and_then(|store| store.media_locations()) {
                Ok(locations) => locations,
                Err(error) => {
                    return not_done(
                        &mut job,
                        job_path,
                        &mut progress,
                        &mut reporter,
                        format!("recorded files could not be read: {error}"),
                    );
                }
            };
        let titles = &job.titles;
        let chat_title = |chat: &ChatId| {
            titles
                .get(chat.as_str())
                .cloned()
                .or_else(|| chat.phone_number().map(|number| format!("+{number}")))
                .unwrap_or_else(|| chat.as_str().to_owned())
        };
        // A group's files go under their sender: the name saved for
        // them when this job kept one, else their number or address,
        // which their own record carries. This account's own files go
        // under its own number, as new ones do.
        let senders = &job.senders;
        let own = job.accounts.first().cloned();
        let sender_folder =
            |chat: &ChatId, from_me: bool, sender: Option<&ChatId>, phone: Option<&ChatId>| {
                if !chat.is_group() {
                    return None;
                }
                if from_me {
                    return own.clone();
                }
                let sender = sender?;
                Some(
                    senders
                        .get(sender.as_str())
                        .or_else(|| phone.and_then(|phone| senders.get(phone.as_str())))
                        .cloned()
                        .unwrap_or_else(|| number_folder_name(sender, phone)),
                )
            };
        let plan = plan_move(
            job.old_root.as_deref(),
            &job.new_root,
            &job.accounts,
            media_dir,
            &locations,
            job.keep_view_once_sent,
            &chat_title,
            &sender_folder,
        );
        job.entries = plan.entries;
        job.left = plan.left;
        job.extra_conflicts = plan.extra_conflicts;
        job.phase = Phase::Moving;
        progress.report.left = job.left;
        if let Err(reason) = job.write(job_path) {
            return not_done(&mut job, job_path, &mut progress, &mut reporter, reason);
        }
    }

    // Sizes as they stand now: a file changed since planning
    // counts by its new size, one already moved by its kept size.
    for entry in &mut job.entries {
        if let Ok(meta) = std::fs::metadata(&entry.was)
            && meta.is_file()
        {
            entry.bytes = meta.len();
        }
    }
    progress.total_files = job.entries.len();
    progress.total_bytes = job.entries.iter().map(|entry| entry.bytes).sum();
    progress.report.conflicts =
        job.extra_conflicts + job.entries.iter().filter(|entry| entry.conflict).count();
    progress.state = MoveState::Moving;
    reporter.report(&progress, true);

    let mut store = if job.entries.is_empty() {
        None
    } else {
        match MessageStore::open(store_path) {
            Ok(store) => Some(store),
            Err(error) => {
                return not_done(
                    &mut job,
                    job_path,
                    &mut progress,
                    &mut reporter,
                    format!("recorded paths could not be updated: {error}"),
                );
            }
        }
    };

    let mut unpointed: Vec<(PathBuf, PathBuf)> = Vec::new();
    for index in 0..job.entries.len() {
        progress.current = job.entries[index]
            .was
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        reporter.report(&progress, false);
        let done_before = progress.done_bytes;
        let entry_bytes = job.entries[index].bytes;
        let was_conflict = job.entries[index].conflict;
        let settled = {
            let reporter = &mut reporter;
            let progress = &mut progress;
            settle_entry(&mut job, index, job_path, &mut |copied| {
                progress.done_bytes = done_before + copied.min(entry_bytes);
                reporter.report(progress, false);
            })
        };
        progress.done_bytes = done_before;
        if job.entries[index].conflict && !was_conflict {
            progress.report.conflicts += 1;
        }
        match settled {
            Ok(()) => {
                progress.done_files += 1;
                progress.done_bytes += job.entries[index].bytes;
                let entry = &job.entries[index];
                unpointed.push((entry.was.clone(), entry.now.clone()));
                if unpointed.len() >= 256 {
                    point_paths(&mut store, &mut unpointed, &mut progress);
                }
            }
            Err(reason) => {
                progress.report.failed += 1;
                tracing::warn!(%reason, "a file could not be moved");
                natizap_ui::log_note(&format!("download folder move: {reason}"));
            }
        }
        reporter.report(&progress, false);
    }
    progress.current = None;
    progress.report.moved = progress.done_files;
    progress.report.conflicts =
        job.extra_conflicts + job.entries.iter().filter(|entry| entry.conflict).count();

    cleanup_empty(&job, media_dir);
    if !point_paths(&mut store, &mut unpointed, &mut progress) {
        return not_done(
            &mut job,
            job_path,
            &mut progress,
            &mut reporter,
            "recorded paths could not be updated".to_owned(),
        );
    }

    if progress.report.failed > 0 {
        job.phase = Phase::NotDone;
        let _ = job.write(job_path);
        progress.state = MoveState::NotDone;
        reporter.report(&progress, true);
        log_result(&job, &progress);
        return progress;
    }
    progress.state = MoveState::Finishing;
    reporter.report(&progress, true);
    log_result(&job, &progress);
    progress
}

/// Ends a run not done with `reason`, the job kept for resume.
fn not_done(
    job: &mut MoveJob,
    job_path: &Path,
    progress: &mut MoveProgress,
    reporter: &mut Reporter<'_>,
    reason: String,
) -> MoveProgress {
    if job.phase == Phase::Moving {
        job.phase = Phase::NotDone;
        let _ = job.write(job_path);
    }
    progress.state = MoveState::NotDone;
    progress.current = None;
    progress.error = Some(reason);
    reporter.report(progress, true);
    log_result(job, progress);
    progress.clone()
}

fn log_result(job: &MoveJob, progress: &MoveProgress) {
    let report = progress.report;
    natizap_ui::log_note(&format!(
        "download folder move to {}: {} of {} files moved ({} of {} bytes), {} conflicts renamed, {} left, {} failed, {} recorded paths updated, {}",
        job.new_root.display(),
        progress.done_files,
        progress.total_files,
        progress.done_bytes,
        progress.total_bytes,
        report.conflicts,
        report.left,
        report.failed,
        report.repointed,
        match progress.state {
            MoveState::Finishing => "done, switching the setting",
            _ => "not done, kept to resume",
        },
    ));
}

/// Points recorded paths at the moved files in `unpointed`, in
/// one transaction; whether it landed. A batch that fails stays
/// for the next attempt, so a locked store delays the pointing,
/// never loses it.
fn point_paths(
    store: &mut Option<MessageStore>,
    unpointed: &mut Vec<(PathBuf, PathBuf)>,
    progress: &mut MoveProgress,
) -> bool {
    if unpointed.is_empty() {
        return true;
    }
    let Some(store) = store.as_mut() else {
        return false;
    };
    match store.repoint_media(unpointed) {
        Ok(rows) => {
            progress.report.repointed += rows;
            unpointed.clear();
            true
        }
        Err(error) => {
            tracing::warn!(%error, "could not point media paths at the moved folder");
            false
        }
    }
}

/// Removes folders the move emptied, deepest first, up to but not
/// including the old root and the media folder. Only an empty
/// folder goes, so what stayed keeps its folder.
fn cleanup_empty(job: &MoveJob, media_dir: &Path) {
    let mut folders: HashSet<PathBuf> = HashSet::new();
    for entry in &job.entries {
        let mut folder = entry.was.parent();
        while let Some(dir) = folder {
            if Some(dir) == job.old_root.as_deref() || dir == media_dir {
                break;
            }
            let inside = job
                .old_root
                .as_deref()
                .is_some_and(|root| dir.starts_with(root))
                || dir.starts_with(media_dir);
            if !inside {
                break;
            }
            folders.insert(dir.to_owned());
            folder = dir.parent();
        }
    }
    let mut folders: Vec<_> = folders.into_iter().collect();
    folders.sort_by_key(|folder| std::cmp::Reverse(folder.components().count()));
    for folder in folders {
        let _ = std::fs::remove_dir(&folder);
    }
}

/// Settles one planned file: already at its destination counts as
/// done, still at its old place it moves, a name taken in between
/// sends it to the next free name (kept in the job before it
/// moves, counted as a conflict), and nothing is ever replaced.
fn settle_entry(
    job: &mut MoveJob,
    index: usize,
    job_path: &Path,
    on_copy: &mut dyn FnMut(u64),
) -> Result<(), String> {
    // A name can be taken again between checking and moving;
    // a few rounds of choosing the next free name settle it.
    for _ in 0..8 {
        let entry = job.entries[index].clone();
        let was_there = entry.was.symlink_metadata().is_ok();
        let now_there = entry.now.symlink_metadata().is_ok();
        match (was_there, now_there) {
            (false, true) => {
                // Moved by an earlier attempt. A size that does
                // not match is not the file that was planned, so
                // it is not pointed at or counted as moved.
                let size = std::fs::metadata(&entry.now).map_or(0, |meta| meta.len());
                if entry.now.is_file() && size == entry.bytes {
                    return Ok(());
                }
                return Err(format!(
                    "{} is missing and {} is not the same file",
                    entry.was.display(),
                    entry.now.display()
                ));
            }
            (false, false) => {
                return Err(format!("{} is missing", entry.was.display()));
            }
            (true, true) => {
                // Either an earlier attempt copied it and closed
                // before removing the old place, or the name was
                // taken after planning. Identical bytes settle
                // the first; anything else is a conflict.
                if entry.now.is_file() && same_content(&entry.was, &entry.now) {
                    // Already moved; only the old place remains.
                    // If it cannot go yet (the file is open), the
                    // entry stays not done for the resume instead
                    // of moving a second copy beside it.
                    return std::fs::remove_file(&entry.was).map_err(|error| {
                        format!(
                            "{} moved but the old copy could not be removed: {error}",
                            entry.was.display()
                        )
                    });
                }
                rename_entry(job, index, job_path)?;
            }
            (true, false) => {
                if rename_blocked_folder(job, index, job_path)? {
                    continue;
                }
                if let Some(parent) = entry.now.parent()
                    && std::fs::create_dir_all(parent).is_err()
                {
                    return Err(format!("{} could not be made", parent.display()));
                }
                match move_file(&entry.was, &entry.now, &job.id, on_copy) {
                    Ok(()) => return Ok(()),
                    Err(MoveError::Taken) => rename_entry(job, index, job_path)?,
                    Err(MoveError::Failed(reason)) => return Err(reason),
                }
            }
        }
    }
    Err(format!(
        "{} kept meeting taken names",
        job.entries[index].was.display()
    ))
}

/// Gives entry `index` the next free destination beside the taken
/// one, counted as a conflict and kept in the job before the file
/// moves, so a resume aims at the same name.
fn rename_entry(job: &mut MoveJob, index: usize, job_path: &Path) -> Result<(), String> {
    let entry = &job.entries[index];
    let Some(folder) = entry.now.parent().map(Path::to_owned) else {
        return Err(format!("{} has no folder", entry.now.display()));
    };
    let name = entry
        .now
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    let reserved: HashSet<PathBuf> = job.entries.iter().map(|entry| entry.now.clone()).collect();
    let now = super::free_name_where(&folder, &name, &|path| {
        path.exists() || reserved.contains(path)
    });
    job.entries[index].now = now;
    job.entries[index].conflict = true;
    job.write(job_path)
}

/// When a folder on the way to entry `index`'s destination is
/// taken by a file (a chat folder's name, say), gives that folder
/// the next free name and aims the entry through it, counted as a
/// conflict and kept in the job before the file moves; whether it
/// did. Without this the entry could never move and the move
/// could never finish.
fn rename_blocked_folder(job: &mut MoveJob, index: usize, job_path: &Path) -> Result<bool, String> {
    let entry = job.entries[index].clone();
    let reserved: HashSet<PathBuf> = job.entries.iter().map(|entry| entry.now.clone()).collect();
    let mut folder = entry.now.parent().map(Path::to_owned);
    let mut blocked = None;
    while let Some(dir) = folder {
        if dir == job.new_root {
            break;
        }
        if reserved.contains(&dir) || (dir.exists() && !dir.is_dir()) {
            blocked = Some(dir.clone());
        }
        folder = dir.parent().map(Path::to_owned);
    }
    let Some(blocked) = blocked else {
        return Ok(false);
    };
    let Some(parent) = blocked.parent().map(Path::to_owned) else {
        return Ok(false);
    };
    let name = blocked
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    let renamed = super::free_name_where(&parent, &name, &|path| {
        path.exists() || reserved.contains(path)
    });
    let rest = entry
        .now
        .strip_prefix(&blocked)
        .map_err(|_| format!("{} is not under {}", entry.now.display(), blocked.display()))?;
    job.entries[index].now = renamed.join(rest);
    job.entries[index].conflict = true;
    job.write(job_path)?;
    Ok(true)
}

/// Whether two files hold the same bytes.
fn same_content(a: &Path, b: &Path) -> bool {
    if std::fs::metadata(a).map_or(0, |meta| meta.len())
        != std::fs::metadata(b).map_or(1, |meta| meta.len())
    {
        return false;
    }
    let (Ok(mut a), Ok(mut b)) = (std::fs::File::open(a), std::fs::File::open(b)) else {
        return false;
    };
    let mut buf_a = [0_u8; 64 * 1024];
    let mut buf_b = [0_u8; 64 * 1024];
    loop {
        match (a.read(&mut buf_a), b.read(&mut buf_b)) {
            (Ok(0), Ok(0)) => return true,
            (Ok(read_a), Ok(read_b)) if read_a == read_b && buf_a[..read_a] == buf_b[..read_b] => {}
            _ => return false,
        }
    }
}

enum MoveError {
    /// The destination name was taken as the file moved.
    Taken,
    /// The file could not be moved, with the reason.
    Failed(String),
}

/// Moves one file without ever replacing another: linked into
/// place where the system allows (which refuses a taken name),
/// else renamed, else copied to this job's partial name beside
/// the destination, checked by size, renamed into place and only
/// then removed from where it was, so a failed or interrupted
/// copy never loses the file and a resume reuses or redoes the
/// partial copy. `on_copy` hears bytes copied as they go.
fn move_file(
    was: &Path,
    now: &Path,
    job_id: &str,
    on_copy: &mut dyn FnMut(u64),
) -> Result<(), MoveError> {
    match std::fs::hard_link(was, now) {
        Ok(()) => {
            return std::fs::remove_file(was).map_err(|error| {
                MoveError::Failed(format!(
                    "{} moved but the old copy could not be removed: {error}",
                    was.display()
                ))
            });
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(MoveError::Taken);
        }
        Err(_) => {}
    }
    if !now.exists() && std::fs::rename(was, now).is_ok() {
        return Ok(());
    }
    if now.exists() {
        return Err(MoveError::Taken);
    }
    copy_file(was, now, job_id, on_copy)
}

/// The copying half of [`move_file`], for another drive or a
/// filesystem that neither links nor renames across.
fn copy_file(
    was: &Path,
    now: &Path,
    job_id: &str,
    on_copy: &mut dyn FnMut(u64),
) -> Result<(), MoveError> {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash as _, Hasher as _};

    let failed = |error: std::io::Error| {
        MoveError::Failed(format!("{} could not be moved: {error}", was.display()))
    };
    let size = std::fs::metadata(was).map_err(failed)?.len();
    let Some(folder) = now.parent() else {
        return Err(MoveError::Failed(format!(
            "{} has no folder",
            now.display()
        )));
    };
    let mut hasher = DefaultHasher::new();
    now.hash(&mut hasher);
    let partial = folder.join(format!(
        ".yayachats-move-{job_id}-{:x}.part",
        hasher.finish()
    ));
    // A partial copy this job left: whole and identical, it only
    // needs landing; anything else is redone from the old place,
    // which still holds the file.
    if partial.exists() {
        if std::fs::metadata(&partial).map_or(0, |meta| meta.len()) == size
            && same_content(was, &partial)
        {
            return land_copy(was, &partial, now);
        }
        std::fs::remove_file(&partial).map_err(failed)?;
    }
    let mut from = std::fs::File::open(was).map_err(failed)?;
    let mut to = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&partial)
        .map_err(failed)?;
    let mut copied = 0_u64;
    let mut buffer = vec![0_u8; 256 * 1024];
    loop {
        let read = from.read(&mut buffer).map_err(failed)?;
        if read == 0 {
            break;
        }
        to.write_all(&buffer[..read]).map_err(failed)?;
        copied += read as u64;
        on_copy(copied);
    }
    to.sync_all().map_err(failed)?;
    drop(to);
    drop(from);
    if copied != size || std::fs::metadata(was).map_or(0, |meta| meta.len()) != size {
        let _ = std::fs::remove_file(&partial);
        return Err(MoveError::Failed(format!(
            "{} changed while it moved",
            was.display()
        )));
    }
    land_copy(was, &partial, now)
}

/// Lands a finished partial copy at `now` and removes the old
/// place; a name taken meanwhile keeps both files and says so.
fn land_copy(was: &Path, partial: &Path, now: &Path) -> Result<(), MoveError> {
    if now.exists() {
        let _ = std::fs::remove_file(partial);
        return Err(MoveError::Taken);
    }
    std::fs::rename(partial, now).map_err(|error| {
        MoveError::Failed(format!("{} could not be moved: {error}", was.display()))
    })?;
    std::fs::remove_file(was).map_err(|error| {
        MoveError::Failed(format!(
            "{} moved but the old copy could not be removed: {error}",
            was.display()
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::log::folder::move_job::MoveEntry;
    use crate::log::folder::move_plan::{Senders, Titles};

    fn temp_root(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("natizap-move-job-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    fn job_with(entries: Vec<MoveEntry>, new_root: &Path) -> MoveJob {
        MoveJob {
            id: "test-1".to_owned(),
            old_root: None,
            new_root: new_root.to_owned(),
            accounts: vec!["Mahmoud".to_owned()],
            keep_view_once_sent: true,
            titles: Titles::new(),
            senders: Senders::new(),
            phase: Phase::Moving,
            entries,
            left: 0,
            extra_conflicts: 0,
        }
    }

    fn entry(was: PathBuf, now: PathBuf, bytes: u64) -> MoveEntry {
        MoveEntry {
            was,
            now,
            bytes,
            conflict: false,
        }
    }

    #[test]
    fn resume_finishes_an_interrupted_move_without_replacing() -> std::io::Result<()> {
        let root = temp_root("resume");
        let old = root.join("old/Mahmoud/Family/2026-12-15/Sent");
        let new = root.join("new/Mahmoud/Family/2026-12-15/Sent");
        std::fs::create_dir_all(&old)?;
        std::fs::create_dir_all(&new)?;
        // a.jpg already moved before the app closed; b.jpg still
        // in the old root and its name taken in the new one;
        // c.jpg copied but the old place not yet removed.
        std::fs::write(new.join("a.jpg"), b"a")?;
        std::fs::write(old.join("b.jpg"), b"old b")?;
        std::fs::write(new.join("b.jpg"), b"new b")?;
        std::fs::write(old.join("c.jpg"), b"same c")?;
        std::fs::write(new.join("c.jpg"), b"same c")?;
        let entries = vec![
            entry(old.join("a.jpg"), new.join("a.jpg"), 1),
            entry(old.join("b.jpg"), new.join("b.jpg"), 5),
            entry(old.join("c.jpg"), new.join("c.jpg"), 6),
        ];
        // The kept plan still aims b.jpg at the taken name: the
        // conflict is found on resume, renamed, kept and counted.
        let job_path = root.join("download-move.conf");
        let store_path = root.join("messages.db");
        let media = root.join("media");
        std::fs::create_dir_all(&media)?;
        let mut seen = Vec::new();
        let progress = execute(
            job_with(entries.clone(), &root.join("new")),
            &job_path,
            &store_path,
            &media,
            false,
            &mut |progress| seen.push(progress),
        );
        assert_eq!(progress.state, MoveState::Finishing);
        assert_eq!((progress.done_files, progress.total_files), (3, 3));
        assert_eq!(progress.done_bytes, progress.total_bytes);
        assert_eq!(progress.report.conflicts, 1);
        assert_eq!(progress.report.failed, 0);
        assert_eq!(std::fs::read(new.join("b.jpg"))?, b"new b");
        assert_eq!(std::fs::read(new.join("b (2).jpg"))?, b"old b");
        assert!(!old.join("b.jpg").exists());
        assert!(!old.join("c.jpg").exists());
        // Progress was reported with a current file and totals.
        assert!(
            seen.iter()
                .any(|p| p.current.is_some() && p.total_files == 3)
        );
        // The kept job now aims b.jpg at its renamed place, so
        // running it again is a no-op that still finishes.
        let kept = MoveJob::read(&job_path)
            .expect("the job reads")
            .expect("the job is kept");
        assert_eq!(kept.entries[1].now, new.join("b (2).jpg"));
        assert!(kept.entries[1].conflict);
        let again = execute(kept, &job_path, &store_path, &media, true, &mut |_| {});
        assert_eq!(again.state, MoveState::Finishing);
        assert_eq!(again.report.moved, 3);
        assert_eq!(std::fs::read(new.join("b (2).jpg"))?, b"old b");
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn a_missing_file_is_not_done_and_the_job_stays() -> std::io::Result<()> {
        let root = temp_root("missing");
        let new = root.join("new");
        std::fs::create_dir_all(&new)?;
        std::fs::create_dir_all(root.join("media"))?;
        let entries = vec![entry(root.join("old/gone.jpg"), new.join("gone.jpg"), 10)];
        let job_path = root.join("download-move.conf");
        let progress = execute(
            job_with(entries, &new),
            &job_path,
            &root.join("messages.db"),
            &root.join("media"),
            false,
            &mut |_| {},
        );
        assert_eq!(progress.state, MoveState::NotDone);
        assert_eq!(progress.report.failed, 1);
        assert!(progress.resumable);
        // The job remains, marked not done, for the next start.
        let kept = MoveJob::read(&job_path)
            .expect("the job reads")
            .expect("the job is kept");
        assert_eq!(kept.phase, Phase::NotDone);
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }
}
