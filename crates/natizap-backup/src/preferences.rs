//! What the user chose about backups, kept in `backup.conf` as
//! `key=value` lines so it reads back across versions.

use std::fmt::Write as _;
use std::path::PathBuf;

use crate::key::Lock;

/// How often backups run by themselves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Schedule {
    /// Only when asked.
    Off,
    /// Once a day.
    #[default]
    Daily,
    /// Once a week.
    Weekly,
}

impl Schedule {
    /// Every choice, as the settings list them.
    pub(crate) const ALL: [Self; 3] = [Self::Off, Self::Daily, Self::Weekly];

    /// How long after one backup the next is due, in seconds.
    pub(crate) fn every(self) -> Option<i64> {
        match self {
            Self::Off => None,
            Self::Daily => Some(24 * 60 * 60),
            Self::Weekly => Some(7 * 24 * 60 * 60),
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Off => "Manually",
            Self::Daily => "Daily",
            Self::Weekly => "Weekly",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Daily => "daily",
            Self::Weekly => "weekly",
        }
    }
}

/// The two backups natizap keeps, each its own file, schedule and
/// restore: everything, or the settings alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Everything in the data folder, every account: messages, media,
    /// recordings, models, settings — only the login keys
    /// (`session.db`), this computer's cloud tokens/password and
    /// restore staging stay out, so restoring asks to link again.
    Full,
    /// The settings alone: the `.conf` files, themes, notes, labels,
    /// scheduled messages and the rest of the local chat state, with
    /// no message or media databases.
    Light,
}

impl Kind {
    pub(crate) const ALL: [Self; 2] = [Self::Full, Self::Light];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Full => "Full backup",
            Self::Light => "Settings backup",
        }
    }

    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Light => "settings",
        }
    }

    /// How its files' names start, before the time they were taken:
    /// `yayachats-full-<time>.yayachats-backup`. Backups taken
    /// before the rename (`natizap-full-…`, `natizap-settings-…`,
    /// and older still `natizap-<time>`, a full one) keep listing,
    /// restoring and pruning beside the new names.
    pub(crate) fn prefix(self) -> &'static str {
        match self {
            Self::Full => "yayachats-full-",
            Self::Light => "yayachats-settings-",
        }
    }

    /// How its files' names started before the rename.
    fn old_prefix(self) -> &'static str {
        match self {
            Self::Full => "natizap-full-",
            Self::Light => "natizap-settings-",
        }
    }

    pub(crate) fn of_name(name: &str) -> Self {
        if name.starts_with(Self::Light.prefix()) || name.starts_with(Self::Light.old_prefix()) {
            Self::Light
        } else {
            Self::Full
        }
    }

    /// Whether `name` is a backup file's name, new or old.
    pub(crate) fn is_backup_name(name: &str) -> bool {
        (name.starts_with("yayachats-") && name.ends_with(".yayachats-backup"))
            || (name.starts_with("natizap-") && name.ends_with(".natizap-backup"))
    }

    /// The time part of a backup's name, for ordering newest
    /// first across the rename: names alone sort every
    /// `yayachats-…` after every `natizap-…`, whatever their age.
    pub(crate) fn taken(name: &str) -> &str {
        for kind in Self::ALL {
            for prefix in [kind.prefix(), kind.old_prefix()] {
                if let Some(rest) = name.strip_prefix(prefix) {
                    return rest;
                }
            }
        }
        name.strip_prefix("natizap-").unwrap_or(name)
    }

    pub(crate) fn other(self) -> Self {
        match self {
            Self::Full => Self::Light,
            Self::Light => Self::Full,
        }
    }
}

/// Where backups go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Destination {
    /// A folder on this computer or a drive it can see.
    #[default]
    Local,
    /// The app's own folder in the user's Google Drive.
    GoogleDrive,
    /// The app's own folder in the user's OneDrive.
    OneDrive,
}

impl Destination {
    /// Every choice, as the settings list them.
    pub(crate) const ALL: [Self; 3] = [Self::Local, Self::GoogleDrive, Self::OneDrive];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Local => "This computer",
            Self::GoogleDrive => "Google Drive",
            Self::OneDrive => "OneDrive",
        }
    }

    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::GoogleDrive => "google-drive",
            Self::OneDrive => "onedrive",
        }
    }

    pub(crate) fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|d| d.key() == key)
    }
}

/// What seals new backups.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Encryption {
    /// The backup key: only its public half is kept here.
    #[default]
    Key,
    /// A password (age scrypt), typed again to restore. Age cannot mix
    /// a passphrase with the key, so it is one or the other.
    Password,
}

impl Encryption {
    pub(crate) const ALL: [Self; 2] = [Self::Key, Self::Password];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Key => "Backup key",
            Self::Password => "Password",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Key => "key",
            Self::Password => "password",
        }
    }
}

/// The backup settings.
#[derive(Debug, Clone, Default)]
pub(crate) struct Preferences {
    /// Where backups are written.
    pub(crate) folder: Option<PathBuf>,
    pub(crate) destination: Destination,
    pub(crate) encryption: Encryption,
    /// How often the full backup runs by itself.
    pub(crate) schedule: Schedule,
    /// How often the settings backup runs by itself.
    pub(crate) light_schedule: Schedule,
    /// Kept from when media could be left out: a full backup now
    /// always includes everything, so this no longer changes anything.
    pub(crate) media: bool,
    /// The public half of the backup key, once there is one.
    pub(crate) lock: Option<Lock>,
    /// When the last full backup finished, in seconds since the epoch.
    pub(crate) last: Option<i64>,
    /// When the last settings backup finished.
    pub(crate) last_light: Option<i64>,
}

impl Preferences {
    /// Reads the file's `text`; unknown and garbled lines keep defaults.
    pub(crate) fn parse(text: &str) -> Self {
        let mut preferences = Self {
            media: true,
            ..Self::default()
        };
        for (key, value) in text
            .lines()
            .filter_map(|line| line.split_once('='))
            .map(|(key, value)| (key.trim(), value.trim()))
        {
            match key {
                "folder" if !value.is_empty() => preferences.folder = Some(PathBuf::from(value)),
                "schedule" => {
                    if let Some(schedule) = Schedule::ALL.into_iter().find(|s| s.key() == value) {
                        preferences.schedule = schedule;
                    }
                }
                "light_schedule" => {
                    if let Some(schedule) = Schedule::ALL.into_iter().find(|s| s.key() == value) {
                        preferences.light_schedule = schedule;
                    }
                }
                "media" => preferences.media = value != "off",
                "destination" => {
                    if let Some(destination) = Destination::from_key(value) {
                        preferences.destination = destination;
                    }
                }
                "encryption" => {
                    if let Some(encryption) = Encryption::ALL.into_iter().find(|e| e.key() == value)
                    {
                        preferences.encryption = encryption;
                    }
                }
                "lock" => preferences.lock = Lock::parse(value),
                "last" => preferences.last = value.parse().ok(),
                "last_light" => preferences.last_light = value.parse().ok(),
                _ => {}
            }
        }
        preferences
    }

    /// The file's text.
    pub(crate) fn format(&self) -> String {
        let mut text = String::new();
        if let Some(folder) = &self.folder {
            let _ = writeln!(text, "folder={}", folder.display());
        }
        let _ = writeln!(text, "destination={}", self.destination.key());
        let _ = writeln!(text, "encryption={}", self.encryption.key());
        let _ = writeln!(text, "schedule={}", self.schedule.key());
        let _ = writeln!(text, "light_schedule={}", self.light_schedule.key());
        let _ = writeln!(text, "media={}", if self.media { "on" } else { "off" });
        if let Some(lock) = &self.lock {
            let _ = writeln!(text, "lock={}", lock.text());
        }
        if let Some(last) = self.last {
            let _ = writeln!(text, "last={last}");
        }
        if let Some(last) = self.last_light {
            let _ = writeln!(text, "last_light={last}");
        }
        text
    }

    /// Whether a backup is due at `now`, by the schedule alone; whether
    /// it can run (a folder or a cloud sign-in, a key or a password) is
    /// the keeper's to say.
    pub(crate) fn due(&self, now: i64) -> bool {
        self.due_kind(Kind::Full, now)
    }

    /// Whether the `kind` backup is due at `now`, by its own schedule.
    pub(crate) fn due_kind(&self, kind: Kind, now: i64) -> bool {
        let (schedule, last) = match kind {
            Kind::Full => (self.schedule, self.last),
            Kind::Light => (self.light_schedule, self.last_light),
        };
        schedule
            .every()
            .is_some_and(|every| last.is_none_or(|last| now - last >= every))
    }

    pub(crate) fn last_of(&self, kind: Kind) -> Option<i64> {
        match kind {
            Kind::Full => self.last,
            Kind::Light => self.last_light,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::key::BackupKey;

    #[test]
    fn reads_back_what_it_wrote() {
        let (_, lock) = BackupKey::generate();
        let preferences = Preferences {
            folder: Some(PathBuf::from("/media/disk/backups")),
            destination: Destination::GoogleDrive,
            encryption: Encryption::Password,
            schedule: Schedule::Weekly,
            light_schedule: Schedule::Off,
            media: false,
            lock: Some(lock.clone()),
            last: Some(1_700_000_000),
            last_light: Some(1_700_100_000),
        };
        let read = Preferences::parse(&preferences.format());
        assert_eq!(read.folder, preferences.folder);
        assert_eq!(read.destination, Destination::GoogleDrive);
        assert_eq!(read.encryption, Encryption::Password);
        assert_eq!(read.schedule, Schedule::Weekly);
        assert!(!read.media);
        assert_eq!(read.lock.map(|lock| lock.text()), Some(lock.text()));
        assert_eq!(read.last, preferences.last);
        assert_eq!(read.light_schedule, Schedule::Off);
        assert_eq!(read.last_light, preferences.last_light);
        assert_eq!(
            Kind::of_name("natizap-settings-2026-01-01-000000.natizap-backup"),
            Kind::Light
        );
        assert_eq!(
            Kind::of_name("natizap-2026-01-01-000000.natizap-backup"),
            Kind::Full
        );
        assert_eq!(
            Kind::of_name("yayachats-settings-2026-01-01-000000.yayachats-backup"),
            Kind::Light
        );
        assert_eq!(
            Kind::of_name("yayachats-full-2026-01-01-000000.yayachats-backup"),
            Kind::Full
        );
        assert!(Kind::is_backup_name(
            "yayachats-full-2026-01-01-000000.yayachats-backup"
        ));
        assert!(Kind::is_backup_name(
            "natizap-full-2026-01-01-000000.natizap-backup"
        ));
        assert!(!Kind::is_backup_name("notes.txt"));
        // Ordering is by the time taken, across the rename.
        assert!(
            Kind::taken("yayachats-full-2026-01-02-000000.yayachats-backup")
                > Kind::taken("natizap-full-2026-01-01-000000.natizap-backup")
        );
    }

    #[test]
    fn is_due_once_the_schedule_comes_round() {
        let mut preferences = Preferences::parse("");
        assert!(preferences.media);
        assert_eq!(preferences.destination, Destination::Local);
        assert!(preferences.due(0), "never backed up");
        preferences.last = Some(1_000);
        assert!(!preferences.due(1_000 + 3_600));
        assert!(preferences.due(1_000 + 24 * 3_600));
        preferences.schedule = Schedule::Off;
        assert!(!preferences.due(i64::MAX));
    }
}
