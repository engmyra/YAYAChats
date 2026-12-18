//! A download-folder move as a kept job: the plan (every file and
//! its exact destination) is written to `download-move.conf`
//! beside the chat settings before anything moves, so closing the
//! app mid-move loses nothing — the next start reads the job and
//! resumes it by itself. A file already at its destination counts
//! as done, a file still at its old place moves, and a name taken
//! in between is never replaced: the file takes the next free
//! name, the new destination is kept in the job before it moves,
//! and the conflict is counted. Recorded media paths are pointed
//! at moved files in batches as they land and once more at the
//! end; the download-folder setting switches only after every
//! file moved and those paths are updated, and the job file goes
//! only after that setting is kept, so at any interruption the
//! files, the recorded paths and the setting agree, or the job
//! remains to finish the move.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use super::move_plan::{Senders, Titles};

/// What a download-folder move did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MoveReport {
    /// Files moved into the new root, ones an earlier attempt
    /// already moved included.
    pub(crate) moved: usize,
    /// Files left where they were on purpose (what opens once
    /// and is not kept).
    pub(crate) left: usize,
    /// Files that could not be moved.
    pub(crate) failed: usize,
    /// Names already taken in the new root: never replaced, the
    /// file took the next free name beside it.
    pub(crate) conflicts: usize,
    /// Recorded media paths in the store pointed at the new files.
    pub(crate) repointed: usize,
}

/// Where a download-folder move stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MoveState {
    /// The plan is being made; totals are not known yet.
    Preparing,
    /// Files are moving.
    Moving,
    /// Every file moved and recorded paths are updated; the
    /// setting is switching to the new root.
    Finishing,
    /// Done: files, recorded paths and the setting agree.
    Done,
    /// Not done: what could move did, the rest stays for the
    /// resume on the next start (or the Resume button).
    NotDone,
}

/// How a download-folder move is going, for the settings to show:
/// files and bytes done of the total, the file moving now, and
/// the done or not-done result at the end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MoveProgress {
    pub(crate) state: MoveState,
    pub(crate) done_files: usize,
    pub(crate) total_files: usize,
    pub(crate) done_bytes: u64,
    pub(crate) total_bytes: u64,
    /// The file moving now, by name.
    pub(crate) current: Option<String>,
    pub(crate) report: MoveReport,
    /// Why it is not done, when one reason says it.
    pub(crate) error: Option<String>,
    /// A kept job remains, so the move resumes by itself.
    pub(crate) resumable: bool,
    /// Where the files are going.
    pub(crate) new_root: PathBuf,
}

impl MoveProgress {
    /// A move just started or found kept, totals not known yet.
    pub(crate) fn preparing(new_root: PathBuf, resumable: bool) -> Self {
        Self {
            state: MoveState::Preparing,
            done_files: 0,
            total_files: 0,
            done_bytes: 0,
            total_bytes: 0,
            current: None,
            report: MoveReport::default(),
            error: None,
            resumable,
            new_root,
        }
    }

    /// A move that could not start or resume, with its reason.
    pub(crate) fn not_done(new_root: PathBuf, reason: String, resumable: bool) -> Self {
        Self {
            state: MoveState::NotDone,
            error: Some(reason),
            ..Self::preparing(new_root, resumable)
        }
    }

    /// How far along, by bytes while any are known, else by files.
    pub(crate) fn fraction(&self) -> f32 {
        if self.total_bytes > 0 {
            #[expect(
                clippy::cast_precision_loss,
                reason = "a progress bar needs no exact byte count"
            )]
            return (self.done_bytes as f32 / self.total_bytes as f32).clamp(0.0, 1.0);
        }
        if self.total_files > 0 {
            #[expect(
                clippy::cast_precision_loss,
                reason = "a progress bar needs no exact file count"
            )]
            return (self.done_files as f32 / self.total_files as f32).clamp(0.0, 1.0);
        }
        match self.state {
            MoveState::Done | MoveState::Finishing => 1.0,
            _ => 0.0,
        }
    }
}

/// One planned file: where it is, where it goes, its size when
/// planned, and whether its name was taken there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MoveEntry {
    pub(super) was: PathBuf,
    pub(super) now: PathBuf,
    pub(super) bytes: u64,
    pub(super) conflict: bool,
}

/// How far a kept job got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Phase {
    /// Kept before planning, so even closing the app while the
    /// plan is made resumes the move.
    Planning,
    /// The plan is kept; files are moving or moved.
    Moving,
    /// A run ended with files unmoved; the next start retries.
    NotDone,
}

/// A download-folder move, kept on disk until it is done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MoveJob {
    /// Names this job's partial copies, so a resume tells its own
    /// half-copied file from anyone else's.
    pub(super) id: String,
    pub(super) old_root: Option<PathBuf>,
    pub(super) new_root: PathBuf,
    pub(super) accounts: Vec<String>,
    pub(super) keep_view_once_sent: bool,
    /// Chat titles for planning, kept only until the plan is:
    /// after that every destination is already decided.
    pub(super) titles: Titles,
    /// The senders' saved names for planning, kept as long: a
    /// group's files go under their sender's folder.
    pub(super) senders: Senders,
    pub(super) phase: Phase,
    pub(super) entries: Vec<MoveEntry>,
    pub(super) left: usize,
    pub(super) extra_conflicts: usize,
}

impl MoveJob {
    /// A new move from `old_root` to `new_root` for `accounts`,
    /// planning recorded files with `titles` and `senders`.
    pub(super) fn new(
        old_root: Option<PathBuf>,
        new_root: PathBuf,
        accounts: Vec<String>,
        keep_view_once_sent: bool,
        titles: Titles,
        senders: Senders,
    ) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        Self {
            id: format!("{nanos:x}-{:x}", std::process::id()),
            old_root,
            new_root,
            accounts,
            keep_view_once_sent,
            titles,
            senders,
            phase: Phase::Planning,
            entries: Vec::new(),
            left: 0,
            extra_conflicts: 0,
        }
    }

    /// The job kept at `path`; none when there is none.
    pub(super) fn read(path: &Path) -> Result<Option<Self>, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(&text).map(Some),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!("the kept move could not be read: {error}")),
        }
    }

    /// Keeps the job at `path`, whole or not at all: written
    /// beside it, synced, then renamed over it.
    pub(super) fn write(&self, path: &Path) -> Result<(), String> {
        write_durable(path, &self.format())
            .map_err(|error| format!("the move could not be kept for resume: {error}"))
    }

    fn format(&self) -> String {
        let mut text = String::from("yayachats-download-move 1\n");
        text.push_str(&format!("id {}\n", self.id));
        text.push_str(&format!(
            "phase {}\n",
            match self.phase {
                Phase::Planning => "planning",
                Phase::Moving => "moving",
                Phase::NotDone => "not-done",
            }
        ));
        if let Some(old_root) = &self.old_root {
            text.push_str(&format!(
                "old-root {}\n",
                escape(&old_root.to_string_lossy())
            ));
        }
        text.push_str(&format!(
            "new-root {}\n",
            escape(&self.new_root.to_string_lossy())
        ));
        for account in &self.accounts {
            text.push_str(&format!("account {}\n", escape(account)));
        }
        text.push_str(&format!(
            "keep-view-once-sent {}\n",
            if self.keep_view_once_sent {
                "on"
            } else {
                "off"
            }
        ));
        text.push_str(&format!("left {}\n", self.left));
        text.push_str(&format!("extra-conflicts {}\n", self.extra_conflicts));
        if self.phase == Phase::Planning {
            let mut titles: Vec<_> = self.titles.iter().collect();
            titles.sort();
            for (chat, title) in titles {
                text.push_str(&format!("title {}\t{}\n", escape(chat), escape(title)));
            }
            let mut senders: Vec<_> = self.senders.iter().collect();
            senders.sort();
            for (address, folder) in senders {
                text.push_str(&format!("sender {}\t{}\n", escape(address), escape(folder)));
            }
        }
        for entry in &self.entries {
            text.push_str(&format!(
                "entry {}\t{}\t{}\t{}\n",
                entry.bytes,
                if entry.conflict { 1 } else { 0 },
                escape(&entry.was.to_string_lossy()),
                escape(&entry.now.to_string_lossy()),
            ));
        }
        text
    }

    fn parse(text: &str) -> Result<Self, String> {
        let corrupt = || "the kept move is damaged and cannot resume".to_owned();
        let mut lines = text.lines();
        if lines.next() != Some("yayachats-download-move 1") {
            return Err(corrupt());
        }
        let mut job = Self {
            id: "resumed".to_owned(),
            old_root: None,
            new_root: PathBuf::new(),
            accounts: Vec::new(),
            keep_view_once_sent: true,
            titles: Titles::new(),
            senders: Senders::new(),
            phase: Phase::Planning,
            entries: Vec::new(),
            left: 0,
            extra_conflicts: 0,
        };
        for line in lines {
            let Some((key, value)) = line.split_once(' ') else {
                return Err(corrupt());
            };
            match key {
                "id" => {
                    if value.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                        && !value.is_empty()
                    {
                        job.id = value.to_owned();
                    }
                }
                "phase" => {
                    job.phase = match value {
                        "planning" => Phase::Planning,
                        "moving" => Phase::Moving,
                        "not-done" => Phase::NotDone,
                        _ => return Err(corrupt()),
                    };
                }
                "old-root" => {
                    job.old_root = Some(PathBuf::from(unescape(value).ok_or_else(corrupt)?))
                }
                "new-root" => job.new_root = PathBuf::from(unescape(value).ok_or_else(corrupt)?),
                "account" => job.accounts.push(unescape(value).ok_or_else(corrupt)?),
                "keep-view-once-sent" => job.keep_view_once_sent = value != "off",
                "left" => job.left = value.parse().map_err(|_| corrupt())?,
                "extra-conflicts" => {
                    job.extra_conflicts = value.parse().map_err(|_| corrupt())?;
                }
                "title" => {
                    let (chat, title) = value.split_once('\t').ok_or_else(corrupt)?;
                    job.titles.insert(
                        unescape(chat).ok_or_else(corrupt)?,
                        unescape(title).ok_or_else(corrupt)?,
                    );
                }
                "sender" => {
                    let (address, folder) = value.split_once('\t').ok_or_else(corrupt)?;
                    job.senders.insert(
                        unescape(address).ok_or_else(corrupt)?,
                        unescape(folder).ok_or_else(corrupt)?,
                    );
                }
                "entry" => {
                    let mut fields = value.split('\t');
                    let bytes = fields
                        .next()
                        .and_then(|field| field.parse().ok())
                        .ok_or_else(corrupt)?;
                    let conflict = match fields.next() {
                        Some("0") => false,
                        Some("1") => true,
                        _ => return Err(corrupt()),
                    };
                    let was = fields.next().and_then(unescape).ok_or_else(corrupt)?;
                    let now = fields.next().and_then(unescape).ok_or_else(corrupt)?;
                    if fields.next().is_some() {
                        return Err(corrupt());
                    }
                    job.entries.push(MoveEntry {
                        was: PathBuf::from(was),
                        now: PathBuf::from(now),
                        bytes,
                        conflict,
                    });
                }
                _ => return Err(corrupt()),
            }
        }
        if job.new_root.as_os_str().is_empty() || job.accounts.is_empty() {
            return Err(corrupt());
        }
        Ok(job)
    }
}

/// Escapes a value for one kept line: tabs separate fields and
/// newlines separate lines, so both, and the escape itself, are
/// written escaped. A path may hold any of them.
fn escape(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('\t', "\\t")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

/// [`escape`] undone; nothing for a damaged escape.
fn unescape(value: &str) -> Option<String> {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next()? {
            '\\' => out.push('\\'),
            't' => out.push('\t'),
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            _ => return None,
        }
    }
    Some(out)
}

/// Writes `text` to `path` whole or not at all, synced before it
/// lands: beside it first, then renamed over it.
pub(super) fn write_durable(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let partial = path.with_extension("part");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&partial)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&partial, path)?;
    #[cfg(unix)]
    if let Some(parent) = path.parent()
        && let Ok(dir) = std::fs::File::open(parent)
    {
        let _ = dir.sync_all();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn kept_job_reads_back_as_written() {
        let mut titles = Titles::new();
        titles.insert("1@s.whatsapp.net".to_owned(), "Family\t\\home\n".to_owned());
        let mut senders = Senders::new();
        senders.insert(
            "260971234567@s.whatsapp.net".to_owned(),
            "Ana _ work".to_owned(),
        );
        let job = MoveJob {
            titles,
            senders,
            phase: Phase::Planning,
            entries: vec![entry(
                PathBuf::from("/old/a\tb.jpg"),
                PathBuf::from("/new/a\\b.jpg"),
                42,
            )],
            left: 2,
            ..job_with(Vec::new(), Path::new("/new root"))
        };
        assert_eq!(MoveJob::parse(&job.format()), Ok(job));
        assert!(MoveJob::parse("nonsense\n").is_err());
    }
}
