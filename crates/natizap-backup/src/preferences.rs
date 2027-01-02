//! What the user chose about backups, kept in `backup.conf` as
//! `key=value` lines so it reads back across versions.

use std::fmt::Write as _;
use std::path::PathBuf;

use chrono::{Datelike as _, Local, NaiveDate, TimeZone as _};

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

/// A time of day, local time: when a daily or weekly backup
/// runs. Kept in `backup.conf` as `HH:MM`, so it rides in
/// both backups and a restore brings it back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DayTime {
    pub(crate) hour: u8,
    pub(crate) minute: u8,
}

impl Default for DayTime {
    fn default() -> Self {
        Self { hour: 2, minute: 0 }
    }
}

impl DayTime {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let (hour, minute) = text.split_once(':')?;
        let (hour, minute): (u8, u8) = (hour.trim().parse().ok()?, minute.trim().parse().ok()?);
        (hour < 24 && minute < 60).then_some(Self { hour, minute })
    }

    pub(crate) fn text(self) -> String {
        format!("{:02}:{:02}", self.hour, self.minute)
    }

    /// The hour stepped by `by`, wrapping the day.
    pub(crate) fn stepped_hour(self, by: i32) -> Self {
        Self {
            hour: (i32::from(self.hour) + by).rem_euclid(24) as u8,
            ..self
        }
    }

    /// The minute stepped by `by`, wrapping the hour.
    pub(crate) fn stepped_minute(self, by: i32) -> Self {
        Self {
            minute: (i32::from(self.minute) + by).rem_euclid(60) as u8,
            ..self
        }
    }
}

/// The day of the week a weekly backup runs, local time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Weekday {
    #[default]
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

impl Weekday {
    pub(crate) const ALL: [Self; 7] = [
        Self::Monday,
        Self::Tuesday,
        Self::Wednesday,
        Self::Thursday,
        Self::Friday,
        Self::Saturday,
        Self::Sunday,
    ];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Monday => "Monday",
            Self::Tuesday => "Tuesday",
            Self::Wednesday => "Wednesday",
            Self::Thursday => "Thursday",
            Self::Friday => "Friday",
            Self::Saturday => "Saturday",
            Self::Sunday => "Sunday",
        }
    }

    pub(crate) fn short(self) -> &'static str {
        &self.name()[..3]
    }

    fn key(self) -> &'static str {
        match self {
            Self::Monday => "monday",
            Self::Tuesday => "tuesday",
            Self::Wednesday => "wednesday",
            Self::Thursday => "thursday",
            Self::Friday => "friday",
            Self::Saturday => "saturday",
            Self::Sunday => "sunday",
        }
    }

    fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|day| day.key() == key)
    }

    /// Days from Monday, as chrono counts them.
    fn from_monday(self) -> i64 {
        match self {
            Self::Monday => 0,
            Self::Tuesday => 1,
            Self::Wednesday => 2,
            Self::Thursday => 3,
            Self::Friday => 4,
            Self::Saturday => 5,
            Self::Sunday => 6,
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

    /// fix590: DB only is not a full backup, so the kind alone
    /// is just the DB backup; `label` says whether media is in.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Full => "DB backup",
            Self::Light => "Settings backup",
        }
    }

    /// fix590: what a new backup of this kind holds, by the
    /// media choice: DB & Media, or DB only (not full).
    pub(crate) fn label(self, media: bool) -> &'static str {
        match (self, media) {
            (Self::Full, true) => "DB & Media backup",
            (Self::Full, false) => "DB only backup",
            (Self::Light, _) => "Settings backup",
        }
    }

    /// fix590: what a backup file holds, by its name (fix589):
    /// a DB only file never lists as full/DB & Media. Older
    /// `full` names packed media, so they read DB & Media.
    pub(crate) fn name_of(file: &str) -> &'static str {
        if file.starts_with("yayachats-DB-") {
            "DB only backup"
        } else if Self::of_name(file) == Self::Light {
            "Settings backup"
        } else {
            "DB & Media backup"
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

    /// fix589: how a new backup file's name starts, saying what
    /// is inside before the date and time it was taken:
    /// `yayachats-DB-2027-01-01-16-15-43.yayachats-backup` for
    /// database only, `yayachats-DB+media-…` with the media
    /// folder packed too. Settings backups keep their name.
    pub(crate) fn file_prefix(self, media: bool) -> &'static str {
        match (self, media) {
            (Self::Full, true) => "yayachats-DB+media-",
            (Self::Full, false) => "yayachats-DB-",
            (Self::Light, _) => "yayachats-settings-",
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
    pub(crate) fn taken(name: &str) -> String {
        // fix589 names first: `DB-` alone would otherwise sort
        // after `DB+media-` whatever the dates, and pruning
        // could delete the newer backup. fix597: digits only,
        // so `2027-01-01-23-59-59` (new) and `2027-01-01-235959`
        // (old) compare by the moment, not by where the dashes
        // fall — a dash sorts before a digit.
        let rest = ["yayachats-DB+media-", "yayachats-DB-"]
            .iter()
            .find_map(|prefix| name.strip_prefix(prefix))
            .or_else(|| {
                Self::ALL.iter().find_map(|kind| {
                    [kind.prefix(), kind.old_prefix()]
                        .iter()
                        .find_map(|prefix| name.strip_prefix(prefix))
                })
            })
            .unwrap_or_else(|| name.strip_prefix("natizap-").unwrap_or(name));
        rest.chars().filter(char::is_ascii_digit).collect()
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
#[derive(Debug, Clone)]
pub(crate) struct Preferences {
    /// Where backups are written.
    pub(crate) folder: Option<PathBuf>,
    pub(crate) destination: Destination,
    pub(crate) encryption: Encryption,
    /// How often the full backup runs by itself.
    pub(crate) schedule: Schedule,
    /// How often the settings backup runs by itself.
    pub(crate) light_schedule: Schedule,
    /// When the full backup runs, local time.
    pub(crate) schedule_time: DayTime,
    /// When the settings backup runs, local time.
    pub(crate) light_schedule_time: DayTime,
    /// The day a weekly full backup runs.
    pub(crate) schedule_day: Weekday,
    /// The day a weekly settings backup runs.
    pub(crate) light_schedule_day: Weekday,
    /// fix574: whether a full backup packs the download/media
    /// folders. Off = database and settings only; the media folder
    /// itself must be kept saved and chosen again after restore,
    /// where the media index relinks it automatically.
    pub(crate) media: bool,
    /// The public half of the backup key, once there is one.
    pub(crate) lock: Option<Lock>,
    /// When the last full backup finished, in seconds since the epoch.
    pub(crate) last: Option<i64>,
    /// When the last settings backup finished.
    pub(crate) last_light: Option<i64>,
    /// How many backups of each kind stay; older ones make room.
    /// 1 to 4, default 2 (fix573).
    pub(crate) keep: usize,
}

impl Default for Preferences {
    /// fix590: a new user starts on DB & Media; DB only is a
    /// choice they make, never the starting point.
    fn default() -> Self {
        Self {
            folder: None,
            destination: Destination::default(),
            encryption: Encryption::default(),
            schedule: Schedule::default(),
            light_schedule: Schedule::default(),
            schedule_time: DayTime::default(),
            light_schedule_time: DayTime::default(),
            schedule_day: Weekday::default(),
            light_schedule_day: Weekday::default(),
            media: true,
            lock: None,
            last: None,
            last_light: None,
            keep: 0,
        }
    }
}

impl Preferences {
    /// The keep count, clamped to 1..=4; 0 (never set) reads as
    /// the default 2, so pruning can never delete everything.
    pub(crate) fn kept(&self) -> usize {
        if self.keep == 0 { 2 } else { self.keep.min(4) }
    }
}

impl Preferences {
    /// Reads the file's `text`; unknown and garbled lines keep defaults.
    pub(crate) fn parse(text: &str) -> Self {
        let mut preferences = Self::default();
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
                "schedule_time" => {
                    if let Some(time) = DayTime::parse(value) {
                        preferences.schedule_time = time;
                    }
                }
                "light_schedule_time" => {
                    if let Some(time) = DayTime::parse(value) {
                        preferences.light_schedule_time = time;
                    }
                }
                "schedule_day" => {
                    if let Some(day) = Weekday::from_key(value) {
                        preferences.schedule_day = day;
                    }
                }
                "light_schedule_day" => {
                    if let Some(day) = Weekday::from_key(value) {
                        preferences.light_schedule_day = day;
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
                "keep" => {
                    if let Ok(keep) = value.parse::<usize>() {
                        // 0 stays 0: kept() reads it as the
                        // default 2, never as keep-1 (fix598).
                        preferences.keep = keep.min(4);
                    }
                }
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
        let _ = writeln!(text, "schedule_time={}", self.schedule_time.text());
        let _ = writeln!(
            text,
            "light_schedule_time={}",
            self.light_schedule_time.text()
        );
        let _ = writeln!(text, "schedule_day={}", self.schedule_day.key());
        let _ = writeln!(text, "light_schedule_day={}", self.light_schedule_day.key());
        let _ = writeln!(text, "media={}", if self.media { "on" } else { "off" });
        let _ = writeln!(text, "keep={}", self.kept());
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

    fn plan(&self, kind: Kind) -> (Schedule, DayTime, Weekday, Option<i64>) {
        match kind {
            Kind::Full => (
                self.schedule,
                self.schedule_time,
                self.schedule_day,
                self.last,
            ),
            Kind::Light => (
                self.light_schedule,
                self.light_schedule_time,
                self.light_schedule_day,
                self.last_light,
            ),
        }
    }

    /// Whether the `kind` backup is due at `now`: its latest
    /// scheduled moment (today at its time, or its weekday at
    /// its time, local time) has come and no backup finished
    /// at or after it. A moment missed while the app was
    /// closed is due at the next start, once, however many
    /// were missed.
    pub(crate) fn due_kind(&self, kind: Kind, now: i64) -> bool {
        let (schedule, time, day, last) = self.plan(kind);
        if schedule == Schedule::Off {
            return false;
        }
        // A last time far in the future (a clock that was wrong
        // when it was kept) must not hold the backup off for
        // days: it is not a time a backup can have finished.
        if last.is_some_and(|last| last - now > 3_600) {
            return true;
        }
        let Some(latest) = latest_instant(schedule, time, day, now) else {
            return false;
        };
        last.is_none_or(|last| last < latest)
    }

    /// When the `kind` backup next runs, in seconds since the
    /// epoch; `None` when it is off, or due now (a missed
    /// moment runs at the next start instead of waiting).
    pub(crate) fn next_kind(&self, kind: Kind, now: i64) -> Option<i64> {
        let (schedule, time, day, _) = self.plan(kind);
        if schedule == Schedule::Off || self.due_kind(kind, now) {
            return None;
        }
        next_instant(schedule, time, day, now)
    }

    pub(crate) fn last_of(&self, kind: Kind) -> Option<i64> {
        match kind {
            Kind::Full => self.last,
            Kind::Light => self.last_light,
        }
    }
}

/// The scheduled moment on `date` at `time`, local time, in
/// seconds since the epoch. A time the clock skips over
/// (spring forward) runs an hour later that day; a time it
/// repeats runs at the first of the two.
fn instant_on(date: NaiveDate, time: DayTime) -> Option<i64> {
    let naive = date.and_hms_opt(u32::from(time.hour), u32::from(time.minute), 0)?;
    match Local.from_local_datetime(&naive) {
        chrono::LocalResult::Single(at) => Some(at.timestamp()),
        chrono::LocalResult::Ambiguous(first, _) => Some(first.timestamp()),
        chrono::LocalResult::None => {
            let later = naive + chrono::Duration::hours(1);
            Local
                .from_local_datetime(&later)
                .earliest()
                .map(|at| at.timestamp())
        }
    }
}

/// The latest scheduled moment at or before `now`.
fn latest_instant(schedule: Schedule, time: DayTime, day: Weekday, now: i64) -> Option<i64> {
    let today = Local.timestamp_opt(now, 0).single()?.date_naive();
    match schedule {
        Schedule::Off => None,
        Schedule::Daily => {
            let today_at = instant_on(today, time)?;
            if today_at <= now {
                Some(today_at)
            } else {
                instant_on(today - chrono::Duration::days(1), time)
            }
        }
        Schedule::Weekly => {
            let back =
                (today.weekday().num_days_from_monday() as i64 - day.from_monday()).rem_euclid(7);
            let date = today - chrono::Duration::days(back);
            let at = instant_on(date, time)?;
            if at <= now {
                Some(at)
            } else {
                instant_on(date - chrono::Duration::days(7), time)
            }
        }
    }
}

/// The first scheduled moment after `now`.
fn next_instant(schedule: Schedule, time: DayTime, day: Weekday, now: i64) -> Option<i64> {
    let today = Local.timestamp_opt(now, 0).single()?.date_naive();
    match schedule {
        Schedule::Off => None,
        Schedule::Daily => {
            let today_at = instant_on(today, time)?;
            if today_at > now {
                Some(today_at)
            } else {
                instant_on(today + chrono::Duration::days(1), time)
            }
        }
        Schedule::Weekly => {
            let back =
                (today.weekday().num_days_from_monday() as i64 - day.from_monday()).rem_euclid(7);
            let date = today - chrono::Duration::days(back);
            let at = instant_on(date, time)?;
            if at > now {
                Some(at)
            } else {
                instant_on(date + chrono::Duration::days(7), time)
            }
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
            schedule_time: DayTime {
                hour: 2,
                minute: 30,
            },
            light_schedule_time: DayTime {
                hour: 23,
                minute: 45,
            },
            schedule_day: Weekday::Friday,
            light_schedule_day: Weekday::Sunday,
            media: false,
            lock: Some(lock.clone()),
            last: Some(1_700_000_000),
            last_light: Some(1_700_100_000),
            keep: 4,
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
        assert_eq!(read.schedule_time.text(), "02:30");
        assert_eq!(read.light_schedule_time.text(), "23:45");
        assert_eq!(read.schedule_day, Weekday::Friday);
        assert_eq!(read.light_schedule_day, Weekday::Sunday);
        // A garbled time keeps the default, never a broken one.
        assert_eq!(
            Preferences::parse("schedule_time=25:99\n")
                .schedule_time
                .text(),
            "02:00"
        );
        assert_eq!(read.last_light, preferences.last_light);
        assert_eq!(read.keep, 4);
        // Default 2, clamped to at most 4, never 0.
        assert_eq!(Preferences::parse("").kept(), 2);
        assert_eq!(Preferences::parse("keep=9\n").kept(), 4);
        assert_eq!(Preferences::parse("keep=0\n").kept(), 2);
        assert_eq!(Preferences::parse("keep=1\n").kept(), 1);
        assert_eq!(Preferences::parse("keep=garbled\n").kept(), 2);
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
        // fix589: the name says DB or DB+media, then date/time;
        // both still list, restore and prune as full backups,
        // ordered by when they were taken, not by the label.
        assert_eq!(Kind::Full.file_prefix(false), "yayachats-DB-");
        assert_eq!(Kind::Full.file_prefix(true), "yayachats-DB+media-");
        // fix590: labels, and DB only never reads as full.
        assert_eq!(Kind::Full.label(true), "DB & Media backup");
        assert_eq!(Kind::Full.label(false), "DB only backup");
        assert_eq!(
            Kind::name_of("yayachats-DB-2027-01-01-16-15-43.yayachats-backup"),
            "DB only backup"
        );
        assert_eq!(
            Kind::name_of("yayachats-DB+media-2027-01-01-16-15-43.yayachats-backup"),
            "DB & Media backup"
        );
        assert!(Preferences::default().media, "new users: DB & Media");
        assert_eq!(Kind::Light.file_prefix(true), "yayachats-settings-");
        for name in [
            "yayachats-DB-2027-01-01-16-15-43.yayachats-backup",
            "yayachats-DB+media-2027-01-01-16-15-43.yayachats-backup",
        ] {
            assert_eq!(Kind::of_name(name), Kind::Full);
            assert!(Kind::is_backup_name(name));
        }
        assert!(
            Kind::taken("yayachats-DB-2027-01-02-00-00-00.yayachats-backup")
                > Kind::taken("yayachats-DB+media-2027-01-01-23-59-59.yayachats-backup")
        );
        assert!(
            Kind::taken("yayachats-DB+media-2027-01-02-00-00-00.yayachats-backup")
                > Kind::taken("yayachats-full-2027-01-01-235959.yayachats-backup")
        );
    }

    #[test]
    fn is_due_once_the_schedule_comes_round() {
        // Local moments, as the schedule reads them: a Friday.
        let at = |day: u32, hour: u32, minute: u32| {
            Local
                .with_ymd_and_hms(2026, 12, day, hour, minute, 0)
                .single()
                .expect("a local moment")
                .timestamp()
        };
        let mut preferences = Preferences::parse("");
        assert!(preferences.media);
        assert_eq!(preferences.destination, Destination::Local);
        assert!(preferences.due(at(25, 12, 0)), "never backed up");
        // Daily at 02:30: backed up after today's moment, the
        // next is tomorrow's; missed while closed, it is due
        // at the next start instead of waiting a day.
        preferences.schedule_time = DayTime {
            hour: 2,
            minute: 30,
        };
        preferences.last = Some(at(25, 2, 31));
        assert!(!preferences.due(at(25, 12, 0)));
        assert_eq!(
            preferences.next_kind(Kind::Full, at(25, 12, 0)),
            Some(at(26, 2, 30))
        );
        assert!(preferences.due(at(26, 9, 0)), "missed 02:30, due on start");
        assert_eq!(preferences.next_kind(Kind::Full, at(26, 9, 0)), None);
        // Before today's moment, yesterday's was the latest.
        preferences.last = Some(at(24, 2, 31));
        assert!(!preferences.due(at(25, 1, 0)));
        assert_eq!(
            preferences.next_kind(Kind::Full, at(25, 1, 0)),
            Some(at(25, 2, 30))
        );
        // Weekly on Friday at 02:30 (25/12/2026 is a Friday).
        preferences.schedule = Schedule::Weekly;
        preferences.schedule_day = Weekday::Friday;
        preferences.last = Some(at(25, 2, 31));
        assert!(!preferences.due(at(28, 12, 0)));
        assert_eq!(
            preferences.next_kind(Kind::Full, at(28, 12, 0)),
            Some(at(1, 2, 30) + 31 * 24 * 3_600)
        );
        preferences.last = Some(at(18, 2, 31));
        assert!(preferences.due(at(26, 9, 0)), "missed Friday, due on start");
        preferences.schedule = Schedule::Off;
        assert!(!preferences.due(at(26, 9, 0)));
        assert_eq!(preferences.next_kind(Kind::Full, at(26, 9, 0)), None);
        // A last time kept by a wrong clock, days ahead, is due
        // now rather than holding the backup off until it passes.
        preferences.schedule = Schedule::Daily;
        preferences.last = Some(at(28, 12, 0));
        assert!(preferences.due(at(25, 12, 0)));
    }
}
