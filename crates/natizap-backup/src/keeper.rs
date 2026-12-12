//! The backups natizap keeps: where they go, how often, the key they are
//! sealed with, and the one running now.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::{App, AppContext as _, Context, SharedString};

use crate::archive;
use crate::key::BackupKey;
use crate::preferences::{Preferences, Schedule};

/// How many backups stay in the folder; older ones make room.
const KEPT: usize = 3;
/// The extension backup files carry.
pub(crate) const EXTENSION: &str = "natizap-backup";
/// How often the schedule is looked at. A folder on a drive that was away
/// is tried again then.
const CHECK_EVERY: Duration = Duration::from_mins(30);
/// How long after starting the first look waits, so a backup never slows
/// natizap's start.
const FIRST_CHECK: Duration = Duration::from_secs(90);

/// What the backups are doing.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) enum Activity {
    #[default]
    Idle,
    BackingUp,
    Restoring,
    /// A backup or restore went wrong, and why.
    Failed(SharedString),
    /// A restore waits for natizap to start again.
    Restored,
}

/// Keeps backups of the data folder by the user's schedule; its page in
/// the settings is [`crate::BackupSettings`].
#[derive(Debug)]
pub struct Backups {
    data_dir: PathBuf,
    conf: PathBuf,
    preferences: Preferences,
    activity: Activity,
}

impl Backups {
    /// Backs up `data_dir` as `backup.conf` there says, from now on.
    pub fn new(data_dir: &Path, cx: &mut Context<Self>) -> Self {
        let conf = data_dir.join("backup.conf");
        // A first run has no file yet: every choice keeps its default.
        let preferences = Preferences::parse(&fs::read_to_string(&conf).unwrap_or_default());
        cx.spawn(async move |backups, cx| {
            let mut wait = FIRST_CHECK;
            loop {
                cx.background_executor().timer(wait).await;
                wait = CHECK_EVERY;
                let Ok(()) = backups.update(cx, |backups, cx| {
                    if backups.activity != Activity::BackingUp && backups.preferences.due(now()) {
                        backups.back_up(cx);
                    }
                }) else {
                    return;
                };
            }
        })
        .detach();
        Self {
            data_dir: data_dir.to_owned(),
            conf,
            preferences,
            activity: Activity::Idle,
        }
    }

    pub(crate) fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// A settings import is staged; it takes its place at the next
    /// start, as a restore does.
    pub(crate) fn settings_staged(&mut self, cx: &mut Context<Self>) {
        self.activity = Activity::Restored;
        cx.notify();
    }

    pub(crate) fn preferences(&self) -> &Preferences {
        &self.preferences
    }

    pub(crate) fn activity(&self) -> &Activity {
        &self.activity
    }

    /// Makes a new backup key, returning its secret half for the user to
    /// keep: natizap keeps only the public half. Backups sealed with an
    /// earlier key still need that key.
    pub(crate) fn new_key(&mut self, cx: &mut Context<Self>) -> String {
        let (key, lock) = BackupKey::generate();
        self.change(cx, |preferences| preferences.lock = Some(lock));
        key.text()
    }

    pub(crate) fn set_folder(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        self.change(cx, |preferences| preferences.folder = Some(folder));
    }

    pub(crate) fn set_schedule(&mut self, schedule: Schedule, cx: &mut Context<Self>) {
        self.change(cx, |preferences| preferences.schedule = schedule);
    }

    pub(crate) fn set_media(&mut self, media: bool, cx: &mut Context<Self>) {
        self.change(cx, |preferences| preferences.media = media);
    }

    fn change(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Preferences)) {
        change(&mut self.preferences);
        self.save(cx);
        cx.notify();
    }

    fn save(&self, cx: &App) {
        let (conf, text) = (self.conf.clone(), self.preferences.format());
        cx.background_spawn(async move {
            if let Err(error) = fs::write(&conf, text) {
                tracing::error!(%error, "could not save the backup settings");
            }
        })
        .detach();
    }

    /// Writes a backup now, into the folder chosen, sealed with the key.
    pub(crate) fn back_up(&mut self, cx: &mut Context<Self>) {
        let (Some(folder), Some(lock)) = (
            self.preferences.folder.clone(),
            self.preferences.lock.clone(),
        ) else {
            return;
        };
        let (data_dir, media) = (self.data_dir.clone(), self.preferences.media);
        self.activity = Activity::BackingUp;
        cx.notify();
        let writing = cx.background_spawn(async move {
            let name = chrono::Local::now().format("natizap-%Y-%m-%d-%H%M%S");
            let out = folder.join(format!("{name}.{EXTENSION}"));
            let size = archive::pack(&data_dir, &out, &lock, media)?;
            prune(&folder);
            Ok::<_, crate::BackupError>(size)
        });
        cx.spawn(async move |backups, cx| {
            let written = writing.await;
            let _ = backups.update(cx, |backups, cx| {
                backups.activity = match written {
                    Ok(size) => {
                        tracing::info!(size, "backed up");
                        backups.change(cx, |preferences| preferences.last = Some(now()));
                        Activity::Idle
                    }
                    Err(error) => {
                        tracing::error!(%error, "could not back up");
                        Activity::Failed(error.to_string().into())
                    }
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens the backup at `file` with `key`; it takes the place of the
    /// data when natizap starts again.
    pub(crate) fn restore(&mut self, file: PathBuf, key: BackupKey, cx: &mut Context<Self>) {
        let data_dir = self.data_dir.clone();
        self.activity = Activity::Restoring;
        cx.notify();
        let unpacking = cx.background_spawn(async move { archive::unpack(&file, &key, &data_dir) });
        cx.spawn(async move |backups, cx| {
            let unpacked = unpacking.await;
            let _ = backups.update(cx, |backups, cx| {
                backups.activity = match unpacked {
                    Ok(()) => Activity::Restored,
                    Err(error) => {
                        tracing::warn!(%error, "could not restore");
                        Activity::Failed(error.to_string().into())
                    }
                };
                cx.notify();
            });
        })
        .detach();
    }
}

/// Deletes all but the newest backups in `folder`. Their names start with
/// the time they were taken, so they sort by it.
fn prune(folder: &Path) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    let mut backups: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == EXTENSION)
                && path
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with("natizap-"))
        })
        .collect();
    backups.sort();
    let old = backups.len().saturating_sub(KEPT);
    for path in &backups[..old] {
        if let Err(error) = fs::remove_file(path) {
            tracing::warn!(%error, path = %path.display(), "could not delete an old backup");
        }
    }
}

/// Seconds since the epoch.
pub(crate) fn now() -> i64 {
    chrono::Utc::now().timestamp()
}
