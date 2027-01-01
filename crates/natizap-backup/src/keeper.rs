//! The backups natizap keeps: where they go (a folder, Google Drive or
//! OneDrive), how often, what seals them (the key or a password), and
//! the one running now, with its progress.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{App, AppContext as _, Context, EventEmitter, SharedString};

use crate::archive;
use crate::cloud::{self, CloudBackup, CloudConf, Provider, SignIn};
use crate::key::{BackupKey, Opener, Sealer};
use crate::preferences::{DayTime, Destination, Encryption, Kind, Preferences, Schedule, Weekday};

/// The extension backup files carry. Ones taken before the
/// rename carry `natizap-backup` and still restore.
pub(crate) const EXTENSION: &str = "yayachats-backup";
/// How often the schedule is looked at: every minute, so a
/// backup set for a time of day starts at that time while the
/// app runs. A folder on a drive that was away is tried again
/// then, and an upload left unfinished is resumed.
const CHECK_EVERY: Duration = Duration::from_mins(1);
/// How long after starting the first look waits, so a backup never slows
/// natizap's start; a moment missed while closed runs then.
const FIRST_CHECK: Duration = Duration::from_secs(30);
/// How long a failed scheduled backup waits before trying
/// again, so checking every minute never packs it every minute.
const RETRY_AFTER: i64 = 30 * 60;

/// What a running job is doing, and how far it is: `done` of `total`
/// bytes (a total of 0 means the stage has no measure, like checking a
/// sealed backup whole).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Progress {
    pub(crate) stage: Stage,
    pub(crate) done: u64,
    pub(crate) total: u64,
    /// Media files extracted so far, while restoring.
    pub(crate) files: u64,
}

impl Progress {
    fn new(stage: Stage) -> Self {
        Self {
            stage,
            done: 0,
            total: 0,
            files: 0,
        }
    }

    /// How far, in percent, when the stage is measured.
    pub(crate) fn percent(&self) -> Option<u64> {
        (self.total > 0).then(|| (self.done.saturating_mul(100) / self.total).min(100))
    }
}

/// The stage of a backup, upload, download or restore.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    Packing,
    Verifying,
    Uploading,
    Downloading,
    Restoring,
    Connecting,
    Listing,
}

impl Stage {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Packing => "Packing the backup…",
            Self::Verifying => "Checking the backup…",
            Self::Uploading => "Uploading…",
            Self::Downloading => "Downloading…",
            Self::Restoring => "Restoring…",
            Self::Connecting => "Waiting for sign-in in the browser…",
            Self::Listing => "Listing cloud backups…",
        }
    }
}

/// What the backups are doing.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) enum Activity {
    #[default]
    Idle,
    Working(Progress),
    /// A backup or restore went wrong, and why.
    Failed(SharedString),
    /// A restore waits for natizap to start again.
    Restored,
}

impl Activity {
    pub(crate) fn busy(&self) -> bool {
        matches!(self, Self::Working(_))
    }
}

/// What the main window's backup banner shows: a running job's
/// stage and percent, or the finished/failed line waiting for
/// its Dismiss press.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupBanner {
    pub text: SharedString,
    pub percent: Option<u64>,
    pub finished: bool,
}

/// The reminder shown after the user presses a backup button:
/// do not forget the password (or key) sealing it, set one first
/// when none is set, and where the backup goes. `path` is the
/// folder picked or chosen, then the backup file itself once it
/// is written; a cloud backup has no path here, its provider is
/// the destination the page names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BackupReminder {
    pub(crate) kind: Kind,
    pub(crate) path: Option<PathBuf>,
}

/// What a finished job hands back.
enum Done {
    /// The kind, its size, and the file written, when it stayed
    /// on this computer.
    BackedUp(Kind, u64, Option<PathBuf>),
    /// Media files and bytes the backup holds.
    Restored(u64, u64),
    Listed(Vec<CloudBackup>),
    /// A cloud sign-in finished in the browser; the backups it holds.
    Connected(Vec<CloudBackup>),
}

/// A cloud sign-in finished: the binary brings its window to the
/// front, since the user is looking at the browser.
#[derive(Debug)]
pub struct CloudSignedIn;

/// A full backup asked for by name — before an explicit log out —
/// finished: `true` when it was written and checked whole, so
/// the log out may go ahead; `false` when it failed, so nothing
/// is deleted.
#[derive(Debug, Clone, Copy)]
pub struct FullBackupDone(pub bool);

impl EventEmitter<CloudSignedIn> for Backups {}
impl EventEmitter<FullBackupDone> for Backups {}

/// Keeps backups of the data folder by the user's schedule; its page in
/// the settings is [`crate::BackupSettings`].
#[derive(Debug)]
pub struct Backups {
    data_dir: PathBuf,
    conf: PathBuf,
    preferences: Preferences,
    activity: Activity,
    /// Whether each cloud account is signed in, as `cloud.conf` says.
    google_connected: bool,
    onedrive_connected: bool,
    /// Whether this build carries an OAuth client ID for each.
    google_configured: bool,
    onedrive_configured: bool,
    /// Whether a backup password is kept on this computer.
    password_set: bool,
    /// An upload left unfinished, waiting to resume.
    pending_upload: Option<Provider>,
    /// A full backup asked for by name is running: its finish is
    /// announced with [`FullBackupDone`], success or failure.
    announce_full_done: bool,
    /// The reminder the last backup button pressed left showing.
    reminder: Option<BackupReminder>,
    /// Media files and bytes the staged restore holds.
    restored_media: Option<(u64, u64)>,
    /// The cloud backups last listed, newest first.
    cloud_list: Vec<CloudBackup>,
    /// The last schedule note kept in `yayachats.log`, so a
    /// backup held off for days says why once, not every check.
    schedule_note: Option<String>,
    /// The kind of backup running now, when one is.
    running_kind: Option<Kind>,
    /// The finished/failed line the main window shows until
    /// dismissed; a new job clears it.
    finished_banner: Option<SharedString>,
    /// A failed scheduled backup tries again at this time.
    retry_after: i64,
}

impl Backups {
    /// Backs up `data_dir` as `backup.conf` there says, from now on.
    pub fn new(data_dir: &Path, cx: &mut Context<Self>) -> Self {
        // Staging leftovers from before (an upload that succeeded, a
        // restore already done) go now; only a file a resume still
        // needs stays.
        cloud::clean_staging(data_dir);
        let conf = data_dir.join("backup.conf");
        // A first run has no file yet: every choice keeps its default.
        let preferences = Preferences::parse(&fs::read_to_string(&conf).unwrap_or_default());
        cx.spawn(async move |backups, cx| {
            let mut wait = FIRST_CHECK;
            loop {
                cx.background_executor().timer(wait).await;
                wait = CHECK_EVERY;
                let Ok(()) = backups.update(cx, |backups, cx| {
                    let due = Kind::ALL
                        .into_iter()
                        .find(|kind| backups.preferences.due_kind(*kind, now()));
                    if backups.activity.busy() {
                        if due.is_some() {
                            backups.note_schedule(
                                "backup due, waiting for the running backup job to finish"
                                    .to_owned(),
                            );
                        }
                        return;
                    }
                    backups.refresh_cloud();
                    // An upload interrupted by closing the app or losing
                    // the network finishes before a new backup starts.
                    if let Some(provider) = backups.pending_upload {
                        backups.note_schedule(format!(
                            "backup: resuming the interrupted {} upload first",
                            provider.name()
                        ));
                        backups.resume_upload(cx);
                    } else if let Some(kind) = due {
                        // Each kind by its own schedule; the full one
                        // first, the settings one right after it. A
                        // due backup that cannot run says why, in
                        // the log and on the backups page: held off
                        // silently, it reads as a schedule that
                        // simply stopped.
                        if now() < backups.retry_after {
                            backups.note_schedule(format!(
                                "backup due ({}) but the last try failed; trying again after {}",
                                kind.label(backups.preferences.media),
                                chrono::DateTime::from_timestamp(backups.retry_after, 0)
                                    .map(|at| at
                                        .with_timezone(&chrono::Local)
                                        .format("%H:%M")
                                        .to_string())
                                    .unwrap_or_default()
                            ));
                        } else if let Some(reason) = backups.not_ready_reason() {
                            backups.note_schedule(format!(
                                "backup due ({}) but cannot run: {reason}",
                                kind.label(backups.preferences.media)
                            ));
                            backups.activity = Activity::Failed(reason.into());
                            cx.notify();
                        } else {
                            backups
                                .note_schedule(format!(
                                    "backup due ({}): starting",
                                    kind.label(backups.preferences.media)
                                ));
                            backups.back_up_scheduled(kind, cx);
                        }
                    } else {
                        backups.schedule_note = None;
                    }
                }) else {
                    return;
                };
            }
        })
        .detach();
        let mut backups = Self {
            data_dir: data_dir.to_owned(),
            conf,
            preferences,
            activity: Activity::Idle,
            google_connected: false,
            onedrive_connected: false,
            google_configured: false,
            onedrive_configured: false,
            password_set: false,
            pending_upload: None,
            announce_full_done: false,
            reminder: None,
            restored_media: None,
            cloud_list: Vec::new(),
            schedule_note: None,
            running_kind: None,
            finished_banner: None,
            retry_after: 0,
        };
        backups.refresh_cloud();
        backups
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

    pub(crate) fn restored_media(&self) -> Option<(u64, u64)> {
        self.restored_media
    }

    /// The main window's backup banner, while a job runs or
    /// its finish waits undismissed.
    pub fn banner(&self) -> Option<BackupBanner> {
        match &self.activity {
            Activity::Working(progress) => Some(BackupBanner {
                text: match progress.percent() {
                    Some(percent) => {
                        format!("{} {percent}%", progress.stage.name()).into()
                    }
                    None => progress.stage.name().into(),
                },
                percent: progress.percent(),
                finished: false,
            }),
            _ => self.finished_banner.clone().map(|text| BackupBanner {
                text,
                percent: None,
                finished: true,
            }),
        }
    }

    /// The banner's Dismiss press: the finished line goes.
    pub fn dismiss_banner(&mut self, cx: &mut Context<Self>) {
        self.finished_banner = None;
        cx.notify();
    }

    pub(crate) fn activity(&self) -> &Activity {
        &self.activity
    }

    pub(crate) fn connected(&self, provider: Provider) -> bool {
        match provider {
            Provider::GoogleDrive => self.google_connected,
            Provider::OneDrive => self.onedrive_connected,
        }
    }

    pub(crate) fn configured(&self, provider: Provider) -> bool {
        match provider {
            Provider::GoogleDrive => self.google_configured,
            Provider::OneDrive => self.onedrive_configured,
        }
    }

    pub(crate) fn password_set(&self) -> bool {
        self.password_set
    }

    pub(crate) fn reminder(&self) -> Option<&BackupReminder> {
        self.reminder.as_ref()
    }

    pub(crate) fn dismiss_reminder(&mut self, cx: &mut Context<Self>) {
        self.reminder = None;
        cx.notify();
    }

    pub(crate) fn pending_upload(&self) -> Option<Provider> {
        self.pending_upload
    }

    pub(crate) fn cloud_list(&self) -> &[CloudBackup] {
        &self.cloud_list
    }

    /// Reads `cloud.conf` again: tokens are refreshed in the background,
    /// so what is kept there is the truth.
    fn refresh_cloud(&mut self) {
        let conf = CloudConf::load(&self.data_dir);
        self.google_connected = conf.connected(Provider::GoogleDrive);
        self.onedrive_connected = conf.connected(Provider::OneDrive);
        self.google_configured = conf.configured(Provider::GoogleDrive);
        self.onedrive_configured = conf.configured(Provider::OneDrive);
        self.password_set = conf.password().is_some();
        self.pending_upload = cloud::pending_upload(&self.data_dir);
    }

    /// Whether a backup can run now: somewhere to go, and something to
    /// seal it with.
    pub(crate) fn ready(&self) -> bool {
        self.not_ready_reason().is_none()
    }

    /// Why a backup cannot run now, in words for the log and
    /// the backups page; `None` when it can.
    fn not_ready_reason(&self) -> Option<String> {
        match self.preferences.encryption {
            Encryption::Key if self.preferences.lock.is_none() => {
                return Some("no backup key is made yet".to_owned());
            }
            Encryption::Password if !self.password_set => {
                return Some("no backup password is set yet".to_owned());
            }
            _ => {}
        }
        match self.preferences.destination {
            Destination::Local if self.preferences.folder.is_none() => {
                Some("no backup folder is chosen".to_owned())
            }
            Destination::Local => None,
            destination => match Provider::of(destination) {
                Some(provider) if !self.connected(provider) => Some(format!(
                    "not signed in to {} — connect it in Settings, Backups",
                    provider.name()
                )),
                _ => None,
            },
        }
    }

    /// Keeps one schedule line in `yayachats.log`, once per
    /// reason: a backup held off for days must be provable
    /// from the log, not silent.
    fn note_schedule(&mut self, note: String) {
        if self.schedule_note.as_deref() != Some(note.as_str()) {
            natizap_ui::log_note(&note);
            self.schedule_note = Some(note);
        }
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

    pub(crate) fn set_schedule(&mut self, kind: Kind, schedule: Schedule, cx: &mut Context<Self>) {
        self.change(cx, |preferences| match kind {
            Kind::Full => preferences.schedule = schedule,
            Kind::Light => preferences.light_schedule = schedule,
        });
    }

    pub(crate) fn set_schedule_time(&mut self, kind: Kind, time: DayTime, cx: &mut Context<Self>) {
        self.change(cx, |preferences| match kind {
            Kind::Full => preferences.schedule_time = time,
            Kind::Light => preferences.light_schedule_time = time,
        });
    }

    pub(crate) fn set_schedule_day(&mut self, kind: Kind, day: Weekday, cx: &mut Context<Self>) {
        self.change(cx, |preferences| match kind {
            Kind::Full => preferences.schedule_day = day,
            Kind::Light => preferences.light_schedule_day = day,
        });
    }

    pub(crate) fn set_media(&mut self, media: bool, cx: &mut Context<Self>) {
        self.change(cx, |preferences| preferences.media = media);
    }

    pub(crate) fn set_keep(&mut self, keep: usize, cx: &mut Context<Self>) {
        self.change(cx, |preferences| preferences.keep = keep.clamp(1, 4));
    }

    pub(crate) fn set_destination(&mut self, destination: Destination, cx: &mut Context<Self>) {
        self.change(cx, |preferences| preferences.destination = destination);
        if let Some(provider) = Provider::of(destination)
            && self.connected(provider)
            && !self.activity.busy()
        {
            self.refresh_list(provider, cx);
        }
    }

    pub(crate) fn set_encryption(&mut self, encryption: Encryption, cx: &mut Context<Self>) {
        self.change(cx, |preferences| preferences.encryption = encryption);
    }

    /// Keeps the backup password on this computer (in `cloud.conf`,
    /// which no backup includes) so scheduled backups can seal with it,
    /// or forgets it. Restoring anywhere still asks for it.
    pub(crate) fn set_password(&mut self, password: Option<String>, cx: &mut Context<Self>) {
        let mut conf = CloudConf::load(&self.data_dir);
        conf.set_password(&self.data_dir, password.as_deref());
        self.refresh_cloud();
        cx.notify();
    }

    fn change(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Preferences)) {
        change(&mut self.preferences);
        self.save(cx);
        cx.notify();
    }

    fn save(&self, _cx: &App) {
        // Kept at once, beside and renamed: the last-backup
        // times live here, and a background write can be lost
        // to closing the app or land after a newer one and
        // put an old schedule, folder or time back.
        let partial = self.conf.with_extension("conf.partial");
        let kept = fs::write(&partial, self.preferences.format())
            .and_then(|()| fs::rename(&partial, &self.conf));
        if let Err(error) = kept {
            tracing::error!(%error, "could not save the backup settings");
            natizap_ui::log_note(&format!("backup settings could not be saved: {error}"));
        }
    }

    /// What seals the next backup, when it can run.
    fn sealer(&self) -> Option<Sealer> {
        match self.preferences.encryption {
            Encryption::Key => self.preferences.lock.clone().map(Sealer::Key),
            Encryption::Password => CloudConf::load(&self.data_dir)
                .password()
                .map(|password| Sealer::Password(password.to_owned())),
        }
    }

    /// Writes a `kind` backup now: packed, checked, then kept in the
    /// folder chosen or uploaded to the cloud account chosen.
    /// A backup the schedule asked for: no reminder, nobody
    /// pressed anything.
    fn back_up_scheduled(&mut self, kind: Kind, cx: &mut Context<Self>) {
        self.back_up_inner(kind, false, cx);
    }

    pub(crate) fn back_up(&mut self, kind: Kind, cx: &mut Context<Self>) {
        self.back_up_inner(kind, true, cx);
    }

    fn back_up_inner(&mut self, kind: Kind, remind: bool, cx: &mut Context<Self>) {
        if self.activity.busy() {
            return;
        }
        self.running_kind = Some(kind);
        self.refresh_cloud();
        // Pressing the button leaves the reminder showing, even
        // when nothing can seal the backup yet: set a password
        // (or make a key) first, and here is where it will go.
        if remind {
            self.reminder = Some(BackupReminder {
                kind,
                path: match self.preferences.destination {
                    Destination::Local => self.preferences.folder.clone(),
                    _ => None,
                },
            });
            cx.notify();
        }
        // Finish an interrupted upload rather than packing over it.
        if self.pending_upload.is_some() {
            self.resume_upload(cx);
            return;
        }
        let Some(sealer) = self.sealer() else {
            self.running_kind = None;
            return;
        };
        let (data_dir, destination, folder, kept, media) = (
            self.data_dir.clone(),
            self.preferences.destination,
            self.preferences.folder.clone(),
            self.preferences.kept(),
            self.preferences.media,
        );
        self.run(cx, Stage::Packing, move |report| {
            // A cloud sign-in that expired fails here, in a
            // second, not after packing a full backup that
            // then cannot leave.
            if let Some(provider) = Provider::of(destination) {
                cloud::check_access(&data_dir, provider)?;
            }
            // fix589: DB or DB+media in the name, then the
            // date and time taken.
            let name = format!(
                "{}{}.{EXTENSION}",
                kind.file_prefix(media),
                chrono::Local::now().format("%Y-%m-%d-%H-%M-%S")
            );
            let out = match Provider::of(destination) {
                Some(_) => {
                    let staging = data_dir.join(cloud::STAGING);
                    fs::create_dir_all(&staging)
                        .map_err(|e| crate::BackupError::io(&staging, e))?;
                    staging.join(&name)
                }
                None => {
                    let folder = folder
                        .ok_or_else(|| crate::BackupError::Cloud("no folder chosen".into()))?;
                    // The chosen folder may have been moved or
                    // deleted since: make it again rather than
                    // failing every due backup into a folder
                    // that is not there. A drive that is away
                    // still fails, and the failure is logged.
                    fs::create_dir_all(&folder).map_err(|e| crate::BackupError::io(&folder, e))?;
                    folder.join(&name)
                }
            };
            // fix575: a backup killed mid-pack (app closed,
            // power, build stop) leaves its `.partial` behind;
            // pack() only removes it on a handled error. Clear
            // stale partials before packing so they never pile
            // up beside the finished backups.
            if let Some(folder) = out.parent() {
                prune_partials(folder);
            }
            let size = archive::pack(&data_dir, &out, &sealer, kind, media, &|done, total| {
                report(Progress {
                    stage: Stage::Packing,
                    done,
                    total,
                    files: 0,
                });
            })?;
            report(Progress::new(Stage::Verifying));
            archive::verify(&out, &sealer)?;
            let path = match Provider::of(destination) {
                Some(provider) => {
                    cloud::upload(&data_dir, provider, &out, kept, &|done, total| {
                        report(Progress {
                            stage: Stage::Uploading,
                            done,
                            total,
                            files: 0,
                        });
                    })?;
                    None
                }
                None => {
                    if let Some(folder) = out.parent() {
                        prune(folder, kind, kept);
                    }
                    Some(out)
                }
            };
            Ok(Done::BackedUp(kind, size, path))
        });
    }

    /// Writes a full backup into `folder` now, whatever the
    /// schedule and destination say — the backup an explicit log
    /// out asks about, into the folder the user just picked.
    /// Progress shows in [`Activity`] as any backup's does, and
    /// the finish is announced with [`FullBackupDone`]. Returns
    /// whether it started: busy, or nothing to seal it with (no
    /// backup key or password set), and it does not start, so
    /// the caller must not delete anything.
    pub fn back_up_full_to(&mut self, folder: PathBuf, cx: &mut Context<Self>) -> bool {
        // The reminder shows on the backups page either way: do
        // not forget the password, set one when none is set, and
        // the folder picked is the backup path.
        self.reminder = Some(BackupReminder {
            kind: Kind::Full,
            path: Some(folder.clone()),
        });
        cx.notify();
        if self.activity.busy() {
            return false;
        }
        let Some(sealer) = self.sealer() else {
            tracing::warn!("no backup key or password set; full backup not started");
            return false;
        };
        let data_dir = self.data_dir.clone();
        self.announce_full_done = true;
        self.running_kind = Some(Kind::Full);
        self.run(cx, Stage::Packing, move |report| {
            // Logout backup always packs media (fix574).
            let name = format!(
                "{}{}.{EXTENSION}",
                Kind::Full.file_prefix(true),
                chrono::Local::now().format("%Y-%m-%d-%H-%M-%S")
            );
            let out = folder.join(&name);
            prune_partials(&folder);
            let size = archive::pack(&data_dir, &out, &sealer, Kind::Full, true, &|done, total| {
                report(Progress {
                    stage: Stage::Packing,
                    done,
                    total,
                    files: 0,
                });
            })?;
            report(Progress::new(Stage::Verifying));
            archive::verify(&out, &sealer)?;
            // No pruning: the folder is the user's pick for this
            // backup, not the scheduled backup folder.
            Ok(Done::BackedUp(Kind::Full, size, Some(out)))
        });
        true
    }

    /// Continues an upload an interruption left behind.
    pub(crate) fn resume_upload(&mut self, cx: &mut Context<Self>) {
        if self.activity.busy() {
            return;
        }
        let data_dir = self.data_dir.clone();
        let kept = self.preferences.kept();
        let kind = cloud::pending_kind(&data_dir).unwrap_or(Kind::Full);
        self.running_kind = Some(kind);
        self.run(cx, Stage::Uploading, move |report| {
            cloud::resume_upload(&data_dir, kept, &|done, total| {
                report(Progress {
                    stage: Stage::Uploading,
                    done,
                    total,
                    files: 0,
                });
            })?;
            Ok(Done::BackedUp(kind, 0, None))
        });
    }

    /// Opens the backup at `file` with `opener` (its key or password);
    /// it takes the place of the data when natizap starts again.
    pub(crate) fn restore(
        &mut self,
        file: PathBuf,
        opener: Opener,
        media: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        if self.activity.busy() {
            return;
        }
        let data_dir = self.data_dir.clone();
        self.run(cx, Stage::Restoring, move |report| {
            let stats = archive::unpack(
                &file,
                &opener,
                &data_dir,
                media.as_deref(),
                &|done, total, files| {
                    report(Progress {
                        stage: Stage::Restoring,
                        done,
                        total,
                        files,
                    });
                },
            )?;
            archive::note_restore_media(&data_dir, media.as_deref())?;
            Ok(Done::Restored(stats.0, stats.1))
        });
    }

    /// Downloads `backup` from `provider` (resuming a partial download)
    /// and opens it with `opener`, staged for the next start. The link
    /// to the phone is never in a backup, so after the restart
    /// YAYAChats asks to link again with a fresh QR code.
    pub(crate) fn restore_cloud(
        &mut self,
        provider: Provider,
        backup: CloudBackup,
        opener: Opener,
        media: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        if self.activity.busy() {
            return;
        }
        let data_dir = self.data_dir.clone();
        self.run(cx, Stage::Downloading, move |report| {
            let file = cloud::download(&data_dir, provider, &backup, &|done, total| {
                report(Progress {
                    stage: Stage::Downloading,
                    done,
                    total,
                    files: 0,
                });
            })?;
            let unpacked = archive::unpack(
                &file,
                &opener,
                &data_dir,
                media.as_deref(),
                &|done, total, files| {
                    report(Progress {
                        stage: Stage::Restoring,
                        done,
                        total,
                        files,
                    });
                },
            );
            if unpacked.is_ok() {
                let _ = fs::remove_file(&file);
                cloud::clean_staging(&data_dir);
            }
            let stats = unpacked?;
            archive::note_restore_media(&data_dir, media.as_deref())?;
            Ok(Done::Restored(stats.0, stats.1))
        });
    }

    /// Signs in to `provider`: the browser opens its page, and the
    /// answer comes back to a loopback listener (OAuth PKCE).
    pub(crate) fn connect(&mut self, provider: Provider, cx: &mut Context<Self>) {
        if self.activity.busy() {
            return;
        }
        let sign_in = match SignIn::begin(&self.data_dir, provider) {
            Ok(sign_in) => sign_in,
            Err(error) => {
                self.activity = Activity::Failed(error.to_string().into());
                cx.notify();
                return;
            }
        };
        cx.open_url(&sign_in.url);
        let data_dir = self.data_dir.clone();
        self.run(cx, Stage::Connecting, move |_| {
            sign_in.finish(&data_dir)?;
            let listed = cloud::list(&data_dir, provider).unwrap_or_default();
            Ok(Done::Connected(listed))
        });
    }

    pub(crate) fn disconnect(&mut self, provider: Provider, cx: &mut Context<Self>) {
        let mut conf = CloudConf::load(&self.data_dir);
        conf.disconnect(&self.data_dir, provider);
        self.cloud_list.clear();
        self.refresh_cloud();
        cx.notify();
    }

    /// Signs every cloud out at once: the last account logged out,
    /// so no Google or OneDrive stays linked for whoever links
    /// next, and restore cannot show the old account's backups
    /// as still connected. The backup password stays; only the
    /// sign-in tokens go.
    pub fn disconnect_all(&mut self, cx: &mut Context<Self>) {
        let mut conf = CloudConf::load(&self.data_dir);
        for provider in [Provider::GoogleDrive, Provider::OneDrive] {
            conf.disconnect(&self.data_dir, provider);
        }
        self.cloud_list.clear();
        self.refresh_cloud();
        cx.notify();
    }

    /// Lists the backups `provider` holds, newest first.
    pub(crate) fn refresh_list(&mut self, provider: Provider, cx: &mut Context<Self>) {
        if self.activity.busy() {
            return;
        }
        let data_dir = self.data_dir.clone();
        self.run(cx, Stage::Listing, move |_| {
            Ok(Done::Listed(cloud::list(&data_dir, provider)?))
        });
    }

    /// Runs `job` in the background, showing its progress (polled from
    /// what it reports) until it hands back what it did.
    fn run(
        &mut self,
        cx: &mut Context<Self>,
        stage: Stage,
        job: impl FnOnce(&dyn Fn(Progress)) -> Result<Done, crate::BackupError> + Send + 'static,
    ) {
        self.activity = Activity::Working(Progress::new(stage));
        self.finished_banner = None;
        cx.notify();
        let progress = Arc::new(Mutex::new(Progress::new(stage)));
        let result: Arc<Mutex<Option<Result<Done, crate::BackupError>>>> =
            Arc::new(Mutex::new(None));
        let (job_progress, job_result) = (progress.clone(), result.clone());
        cx.background_spawn(async move {
            let report = move |update: Progress| {
                if let Ok(mut kept) = job_progress.lock() {
                    *kept = update;
                }
            };
            let done = job(&report);
            if let Ok(mut slot) = job_result.lock() {
                *slot = Some(done);
            }
        })
        .detach();
        cx.spawn(async move |backups, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                let finished = result.lock().ok().and_then(|mut slot| slot.take());
                let seen = progress
                    .lock()
                    .map(|kept| *kept)
                    .unwrap_or_else(|_| Progress::new(stage));
                let keep_going = finished.is_none();
                let updated = backups.update(cx, |backups, cx| {
                    match finished {
                        None => {
                            if backups.activity.busy() {
                                backups.activity = Activity::Working(seen);
                            }
                        }
                        Some(Ok(done)) => {
                            backups.refresh_cloud();
                            let backed_up = match &done {
                                Done::BackedUp(kind, _, _) => Some(*kind),
                                _ => None,
                            };
                            if backed_up.is_some() {
                                backups.running_kind = None;
                                backups.retry_after = 0;
                            }
                            let signed_in = matches!(done, Done::Connected(_));
                            let announce = std::mem::take(&mut backups.announce_full_done)
                                && matches!(done, Done::BackedUp(Kind::Full, _, _));
                            backups.activity = match done {
                                Done::BackedUp(kind, size, path) => {
                                    // The reminder now names the
                                    // backup file itself, not only
                                    // its folder.
                                    if let Some(reminder) = &mut backups.reminder
                                        && reminder.kind == kind
                                        && path.is_some()
                                    {
                                        reminder.path = path;
                                    }
                                    tracing::info!(size, ?kind, "backed up");
                                    natizap_ui::log_note(&format!(
                                        "backup done ({}): {size} bytes",
                                        kind.label(backups.preferences.media)
                                    ));
                                    backups.finished_banner = Some(
                                        format!(
                                            "{} finished",
                                            kind.label(backups.preferences.media)
                                        )
                                        .into(),
                                    );
                                    backups.change(cx, |preferences| match kind {
                                        Kind::Full => preferences.last = Some(now()),
                                        Kind::Light => {
                                            preferences.last_light = Some(now());
                                        }
                                    });
                                    Activity::Idle
                                }
                                Done::Restored(files, bytes) => {
                                    backups.restored_media = Some((files, bytes));
                                    Activity::Restored
                                }
                                Done::Listed(listed) | Done::Connected(listed) => {
                                    backups.cloud_list = listed;
                                    Activity::Idle
                                }
                            };
                            // Both kinds were due: the other follows
                            // straight away, its own file and schedule.
                            if signed_in {
                                cx.emit(CloudSignedIn);
                            }
                            if announce {
                                cx.emit(FullBackupDone(true));
                            }
                            if let Some(kind) = backed_up
                                && !announce
                                && backups.ready()
                                && backups.preferences.due_kind(kind.other(), now())
                            {
                                backups.back_up_scheduled(kind.other(), cx);
                            }
                        }
                        Some(Err(error)) => {
                            tracing::warn!(%error, "the backup job failed");
                            natizap_ui::log_note(&format!("backup failed: {error}"));
                            if backups.running_kind.take().is_some() {
                                backups.retry_after = now() + RETRY_AFTER;
                            }
                            if std::mem::take(&mut backups.announce_full_done) {
                                cx.emit(FullBackupDone(false));
                            }
                            backups.refresh_cloud();
                            backups.finished_banner =
                                Some(format!("Backup failed: {error}").into());
                            backups.activity = Activity::Failed(error.to_string().into());
                        }
                    }
                    cx.notify();
                });
                if updated.is_err() || !keep_going {
                    return;
                }
            }
        })
        .detach();
    }
}

/// Deletes all but the newest backups of `kind` in `folder`; the other
/// kind is left alone. Their names start with the kind and the time
/// they were taken, so they sort by it.
/// Deletes half-written backup files (`yayachats-….partial`,
/// `natizap-….partial`) left by an interrupted backup. Finished
/// backups and every other file are untouched. fix575.
fn prune_partials(folder: &Path) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        let stale = path.file_name().is_some_and(|name| {
            let name = name.to_string_lossy();
            (name.starts_with("yayachats-") || name.starts_with("natizap-"))
                && name.ends_with(".partial")
        });
        if stale {
            if let Err(error) = fs::remove_file(&path) {
                tracing::warn!(%error, path = %path.display(), "could not delete a partial backup");
            }
        }
    }
}

fn prune(folder: &Path, kind: Kind, kept: usize) {
    prune_partials(folder);
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    let mut backups: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name().is_some_and(|name| {
                let name = name.to_string_lossy();
                Kind::is_backup_name(&name) && Kind::of_name(&name) == kind
            })
        })
        .collect();
    // By the time taken, across the rename, oldest first.
    backups.sort_by(|a, b| {
        let taken = |path: &PathBuf| {
            Kind::taken(&path.file_name().unwrap_or_default().to_string_lossy()).to_owned()
        };
        taken(a).cmp(&taken(b))
    });
    let old = backups.len().saturating_sub(kept.clamp(1, 4));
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
