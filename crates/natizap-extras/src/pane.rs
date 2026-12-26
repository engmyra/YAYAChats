//! The Football and Prayer places. Each is hidden whole when
//! its remote switch is false, like recording: the rail button
//! goes, polling/reminders stop, and opening it does nothing.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use chrono::{Datelike, Local, NaiveDate, Timelike};
use gpui::prelude::*;
use gpui::{
    Context, Entity, FontWeight, Image, ImageFormat, ObjectFit, PathPromptOptions, Window, div,
    img, px, rgb,
};
use natizap_notifications::Notifier;
use natizap_ui::theme::{ActiveTheme as _, DISPLAY_FONT};
use natizap_ui::{
    Button, ButtonVariant, TextInput, football_enabled, prayer_enabled, remote_azkar,
};

use crate::football::{LEAGUES, Match, fetch, fetch_logo, source};
use crate::prayer::{CITIES, Method, NAMES, hhmm, times};

/// How many clubs "My clubs" follows.
const CLUBS_MAX: usize = 13;

/// How many teams can be followed on their own, beside the matches.
const TEAMS_MAX: usize = 13;

/// How many matches can be followed for their goals.
const MATCHES_MAX: usize = 13;

/// How often the sweep of every league runs while "My clubs" is on and one
/// of their matches is being played: half as often as the visible league's
/// own refresh, so six requests do not go out every minute.
const SWEEP_EVERY: Duration = Duration::from_secs(120);

/// The same, while nothing of theirs is being played: a scoreboard only
/// moves at kick-off, at half time and at a goal, so six requests every five
/// minutes is enough to catch a kick-off.
const SWEEP_QUIET: Duration = Duration::from_secs(300);

/// How many club names the picker draws at once, so a long list stays light.
const PICKER_ROWS: usize = 40;

/// The azkar built into the app, shown in turn in the pill at
/// the window's top while the owner's `azkar.txt` on GitHub (or
/// its kept copy) has not answered: short, well-known
/// remembrances, so the pill works offline from first start.
const AZKAR: [&str; 12] = [
    "سُبْحَانَ اللهِ وَبِحَمْدِهِ",
    "سُبْحَانَ اللهِ الْعَظِيمِ",
    "الْحَمْدُ لِلَّهِ",
    "اللهُ أَكْبَرُ",
    "لَا إِلَهَ إِلَّا اللهُ",
    "أَسْتَغْفِرُ اللهَ الْعَظِيمَ وَأَتُوبُ إِلَيْهِ",
    "لَا حَوْلَ وَلَا قُوَّةَ إِلَّا بِاللهِ",
    "اللَّهُمَّ صَلِّ وَسَلِّمْ عَلَى نَبِيِّنَا مُحَمَّدٍ",
    "سُبْحَانَ اللهِ، وَالْحَمْدُ لِلَّهِ، وَلَا إِلَهَ إِلَّا اللهُ، وَاللهُ أَكْبَرُ",
    "رَضِيتُ بِاللهِ رَبًّا، وَبِالْإِسْلَامِ دِينًا، وَبِمُحَمَّدٍ ﷺ نَبِيًّا",
    "بِسْمِ اللهِ الَّذِي لَا يَضُرُّ مَعَ اسْمِهِ شَيْءٌ فِي الْأَرْضِ وَلَا فِي السَّمَاءِ",
    "اللَّهُمَّ إِنِّي أَسْأَلُكَ الْعَفْوَ وَالْعَافِيَةَ فِي الدُّنْيَا وَالْآخِرَةِ",
];

/// When the azkar pill shows by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AzkarWhen {
    Startup,
    Every5,
    Every10,
    Every30,
    Every40,
    Hourly,
    AfterPrayer,
}

impl AzkarWhen {
    fn label(self) -> &'static str {
        match self {
            AzkarWhen::Startup => "at startup",
            AzkarWhen::Every5 => "every 5 minutes",
            AzkarWhen::Every10 => "every 10 minutes",
            AzkarWhen::Every30 => "every 30 minutes",
            AzkarWhen::Every40 => "every 40 minutes",
            AzkarWhen::Hourly => "every hour",
            AzkarWhen::AfterPrayer => "after prayer",
        }
    }
    fn next(self) -> Self {
        match self {
            AzkarWhen::Startup => AzkarWhen::Every5,
            AzkarWhen::Every5 => AzkarWhen::Every10,
            AzkarWhen::Every10 => AzkarWhen::Every30,
            AzkarWhen::Every30 => AzkarWhen::Every40,
            AzkarWhen::Every40 => AzkarWhen::Hourly,
            AzkarWhen::Hourly => AzkarWhen::AfterPrayer,
            AzkarWhen::AfterPrayer => AzkarWhen::Startup,
        }
    }
    fn code(self) -> i32 {
        match self {
            AzkarWhen::Startup => 0,
            AzkarWhen::Hourly => 1,
            AzkarWhen::AfterPrayer => 2,
            AzkarWhen::Every5 => 3,
            AzkarWhen::Every10 => 4,
            AzkarWhen::Every30 => 5,
            AzkarWhen::Every40 => 6,
        }
    }
    /// The repeating beat, for the every-N-minutes choices.
    fn interval(self) -> Option<Duration> {
        match self {
            AzkarWhen::Every5 => Some(Duration::from_secs(5 * 60)),
            AzkarWhen::Every10 => Some(Duration::from_secs(10 * 60)),
            AzkarWhen::Every30 => Some(Duration::from_secs(30 * 60)),
            AzkarWhen::Every40 => Some(Duration::from_secs(40 * 60)),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtrasMode {
    Football,
    Prayer,
}

/// A club to follow: ESPN's own team id, which is the same id in every
/// competition, and the name it came with, for the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Club {
    id: String,
    name: String,
}

/// One match followed for its goals: its provider id, the league code it
/// was found in (so only that league is asked again), and the score last
/// seen, so a goal is a score that moved.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Followed {
    id: String,
    league: String,
    score: String,
}

pub struct ExtrasPane {
    mode: ExtrasMode,
    conf: PathBuf,
    league: usize,
    matches: Vec<Match>,
    football_note: String,
    /// Whether the list follows the clubs below instead of one league.
    mine: bool,
    /// Whether the club picker droplist is open; closed after a pick.
    picker_open: bool,
    /// The clubs followed, at most `CLUBS_MAX`, in the order they were
    /// picked.
    clubs: Vec<Club>,
    /// Every club the leagues have shown, for the picker.
    teams: Vec<Club>,
    /// The picker's search field.
    search: Entity<TextInput>,
    /// Every match the last sweep found, before the clubs filter, so
    /// picking and removing a club costs no request.
    swept_matches: Vec<Match>,
    /// How many leagues the last sweep could not read.
    sweep_failures: usize,
    /// When the last sweep of every league went out.
    swept: Option<Instant>,
    /// The matches followed for their goals: only these ever notify.
    followed: Vec<Followed>,
    /// Teams followed on their own: any match they play in rings for a goal.
    teams_followed: Vec<Club>,
    /// The score last seen in a match a followed team plays in, by event id.
    team_scores: Vec<(String, String)>,
    /// Whether the list shows only the matches being played now.
    live_only: bool,
    /// Every league grouped under its own heading (the popular view),
    /// instead of one league's tab.
    all_leagues: bool,
    /// The day on show, as days from today (the date picker).
    day_offset: i64,
    /// Whether the calendar is open under the date bar.
    calendar_open: bool,
    /// The calendar's month, as months from the shown day's month.
    cal_offset: i64,
    /// Matches in kickoff order across leagues, not grouped.
    by_time: bool,
    /// Crest pictures already read, by URL; `None` is a failed read,
    /// remembered so it is not asked again every minute.
    logos: HashMap<String, Option<Arc<Image>>>,
    /// Crests being read now.
    logo_pending: HashSet<String>,
    /// Whether a goal rings: the notification itself stays either way.
    goal_sound: bool,
    /// When followed matches were last read for a goal.
    goal_checked: Option<Instant>,
    /// Where a goal is announced, with the app's own quiet rules.
    notifier: Entity<Notifier>,
    city: usize,
    method: usize,
    hanafi: bool,
    reminder_min: i64,
    /// Whether the azan rings at the reminder: the banner stays either way.
    azan_ring: bool,
    /// The user's own azan sound file; `None` is the attached default
    /// azan recording.
    azan_file: Option<PathBuf>,
    /// The azan playing now, so it can be stopped from the pane.
    azan_playing: Option<AzanPlaying>,
    reminded: Option<String>,
    banner: Option<String>,
    /// The azan ringing now, shown by the window as a card like an
    /// incoming call, over whatever place is open.
    azan_call: Option<AzanCall>,
    /// Whether the azkar pill shows at the window's top.
    azkar_on: bool,
    /// When it shows by itself.
    azkar_when: AzkarWhen,
    /// Which azkar comes next, kept across runs so they rotate.
    azkar_at: usize,
    /// The azkar showing now: its text, when it goes, and a count
    /// so a newer one is not taken down by an older one's timer.
    azkar_shown: Option<(String, Instant, u64)>,
    azkar_seq: u64,
    /// The hour / prayer an azkar last showed for, so each shows once.
    azkar_hour: Option<String>,
    azkar_prayer: Option<String>,
    /// When the next every-N-minutes azkar is due, counted from
    /// startup or from the setting last changing.
    azkar_next: Option<Instant>,
}

/// The azan ringing now, as the window's incoming-call-like card
/// shows it: which prayer, when, and the details under it.
#[derive(Debug, Clone)]
pub struct AzanCall {
    /// The prayer name, e.g. "Maghrib".
    pub name: String,
    /// Its time, "HH:MM".
    pub time: String,
    /// City, calculation method and how far away it is.
    pub details: String,
    /// Whether the user silenced this azan from the card or the pane.
    pub silenced: bool,
    /// Whether the card is minimized to a small pill while the
    /// azan sounds; it closes by itself when the sound ends.
    pub minimized: bool,
    /// When the card goes by itself, silencing what still sounds.
    until: Instant,
}

impl ExtrasPane {
    pub fn new(mode: ExtrasMode, notifier: Entity<Notifier>, cx: &mut Context<Self>) -> Self {
        let conf = data_dir().join("extras.conf");
        let saved = std::fs::read_to_string(&conf).unwrap_or_default();
        let get = |key: &str| {
            saved
                .lines()
                .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
                .map(str::to_owned)
        };
        let search = cx.new(|cx| TextInput::new("Search a club", cx));
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        let mut clubs = Vec::new();
        for slot in 0..CLUBS_MAX {
            let kept = get(&format!("club{slot}")).and_then(|value| {
                let (id, name) = value.split_once('|')?;
                (!id.is_empty() && !name.is_empty()).then(|| Club {
                    id: id.to_owned(),
                    name: name.to_owned(),
                })
            });
            clubs.extend(kept);
        }
        let mut followed = Vec::new();
        for slot in 0..MATCHES_MAX {
            let kept = get(&format!("match{slot}")).and_then(|value| {
                let mut parts = value.splitn(3, '|');
                let (id, league, score) = (parts.next()?, parts.next()?, parts.next()?);
                (!id.is_empty()).then(|| Followed {
                    id: id.to_owned(),
                    league: league.to_owned(),
                    score: score.to_owned(),
                })
            });
            followed.extend(kept);
        }
        let mut teams_followed = Vec::new();
        for slot in 0..TEAMS_MAX {
            let kept = get(&format!("team{slot}")).and_then(|value| {
                let (id, name) = value.split_once('|')?;
                (!id.is_empty() && !name.is_empty()).then(|| Club {
                    id: id.to_owned(),
                    name: name.to_owned(),
                })
            });
            teams_followed.extend(kept);
        }
        let mut pane = Self {
            mode,
            conf,
            league: 0,
            matches: Vec::new(),
            football_note: "Loading…".into(),
            mine: get("mine").as_deref() == Some("1"),
            picker_open: false,
            clubs,
            teams: Vec::new(),
            search,
            swept_matches: Vec::new(),
            sweep_failures: 0,
            swept: None,
            followed,
            teams_followed,
            team_scores: Vec::new(),
            live_only: get("live").as_deref() == Some("1"),
            all_leagues: true,
            day_offset: 0,
            calendar_open: false,
            cal_offset: 0,
            by_time: false,
            logos: HashMap::new(),
            logo_pending: HashSet::new(),
            goal_sound: get("sound").as_deref() != Some("0"),
            goal_checked: None,
            notifier,
            city: get("city")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0)
                .min(CITIES.len() - 1),
            method: get("method")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0)
                .min(3),
            hanafi: get("hanafi").as_deref() == Some("1"),
            reminder_min: get("reminder").and_then(|v| v.parse().ok()).unwrap_or(10),
            azan_ring: get("azan").as_deref() != Some("0"),
            azan_file: get("azan_file")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
            azan_playing: None,
            reminded: None,
            banner: None,
            azan_call: None,
            azkar_on: get("azkar").as_deref() != Some("0"),
            azkar_when: match get("azkar_when").as_deref() {
                Some("1") => AzkarWhen::Hourly,
                Some("2") => AzkarWhen::AfterPrayer,
                Some("3") => AzkarWhen::Every5,
                Some("4") => AzkarWhen::Every10,
                Some("5") => AzkarWhen::Every30,
                Some("6") => AzkarWhen::Every40,
                _ => AzkarWhen::Startup,
            },
            azkar_at: get("azkar_at").and_then(|v| v.parse().ok()).unwrap_or(0),
            azkar_shown: None,
            azkar_seq: 0,
            azkar_hour: None,
            azkar_prayer: None,
            azkar_next: None,
        };
        // The every-N-minutes beat counts from startup.
        pane.azkar_next = pane.azkar_when.interval().map(|beat| Instant::now() + beat);
        if mode == ExtrasMode::Football {
            pane.tick(cx);
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_spawn(async {
                        std::thread::sleep(Duration::from_secs(60));
                    })
                    .await;
                    if this.update(cx, |pane, cx| pane.tick(cx)).is_err() {
                        break;
                    }
                }
            })
            .detach();
        } else {
            if pane.azkar_on && pane.azkar_when == AzkarWhen::Startup {
                cx.spawn(async move |this, cx| {
                    cx.background_spawn(async {
                        std::thread::sleep(Duration::from_secs(2));
                    })
                    .await;
                    let _ = this.update(cx, |pane, cx| pane.show_azkar(cx));
                })
                .detach();
            }
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_spawn(async {
                        std::thread::sleep(Duration::from_secs(30));
                    })
                    .await;
                    if this.update(cx, |pane, cx| pane.check_reminder(cx)).is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
        pane
    }

    fn save(&self) {
        let mut text = format!(
            "city={}\nmethod={}\nhanafi={}\nreminder={}\nmine={}\nazan={}\nazan_file={}\nazkar={}\nazkar_when={}\nazkar_at={}\n",
            self.city,
            self.method,
            i32::from(self.hanafi),
            self.reminder_min,
            i32::from(self.mine),
            i32::from(self.azan_ring),
            self.azan_file
                .as_ref()
                .map_or(String::new(), |file| file.display().to_string()),
            i32::from(self.azkar_on),
            self.azkar_when.code(),
            self.azkar_at
        );
        for slot in 0..CLUBS_MAX {
            let club = self.clubs.get(slot);
            text.push_str(&format!(
                "club{slot}={}\n",
                club.map_or(String::new(), |club| format!("{}|{}", club.id, club.name))
            ));
        }
        for slot in 0..MATCHES_MAX {
            let kept = self.followed.get(slot);
            text.push_str(&format!(
                "match{slot}={}\n",
                kept.map_or(String::new(), |kept| format!(
                    "{}|{}|{}",
                    kept.id, kept.league, kept.score
                ))
            ));
        }
        text.push_str(&format!(
            "live={}\nsound={}\n",
            i32::from(self.live_only),
            i32::from(self.goal_sound)
        ));
        for slot in 0..TEAMS_MAX {
            let team = self.teams_followed.get(slot);
            text.push_str(&format!(
                "team{slot}={}\n",
                team.map_or(String::new(), |team| format!("{}|{}", team.id, team.name))
            ));
        }
        let _ = std::fs::write(&self.conf, text);
    }

    /// The pane's own clock: the visible league every minute, the sweep of
    /// every league on its slower beat, and nothing at all while the sweep
    /// is still fresh.
    fn tick(&mut self, cx: &mut Context<Self>) {
        if self.mine || self.all_leagues {
            let beat = if self.matches.iter().any(|m| m.live) {
                SWEEP_EVERY
            } else {
                SWEEP_QUIET
            };
            if self.swept.is_some_and(|at| at.elapsed() < beat) {
                return;
            }
        }
        self.refresh(cx);
        self.goal_tick(cx);
    }

    /// Reads the leagues the followed matches and teams play in, about
    /// once a minute, and rings for a score that moved.
    fn goal_tick(&mut self, cx: &mut Context<Self>) {
        if (self.followed.is_empty() && self.teams_followed.is_empty()) || !football_enabled() {
            return;
        }
        if self
            .goal_checked
            .is_some_and(|at| at.elapsed() < Duration::from_secs(55))
        {
            return;
        }
        self.goal_checked = Some(Instant::now());
        let mut leagues: Vec<&'static str> = Vec::new();
        if !self.teams_followed.is_empty() {
            // A followed team can be playing in any league.
            leagues.extend(LEAGUES.iter().map(|(id, _)| *id));
        } else {
            for kept in &self.followed {
                if let Some((id, _)) = LEAGUES.iter().find(|(id, _)| *id == kept.league)
                    && !leagues.contains(id)
                {
                    leagues.push(id);
                }
            }
        }
        if leagues.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let mut asks = Vec::new();
            for league in leagues {
                asks.push(cx.background_spawn(async move { fetch(league, None) }));
            }
            let mut found = Vec::new();
            for ask in asks {
                if let Ok(mut matches) = ask.await {
                    found.append(&mut matches);
                }
            }
            let _ = this.update(cx, |pane, cx| {
                pane.spot_goals(&found, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Rings for every followed match or team whose score moved since the
    /// last look. The first look only remembers, so following never rings
    /// for a goal already scored.
    fn spot_goals(&mut self, matches: &[Match], cx: &mut Context<Self>) {
        if self.followed.is_empty() && self.teams_followed.is_empty() {
            return;
        }
        let mut lines = Vec::new();
        let mut changed = false;
        for m in matches {
            if let Some(kept) = self.followed.iter_mut().find(|kept| kept.id == m.id) {
                if !kept.score.is_empty() && kept.score != m.score {
                    lines.push(goal_line(m));
                }
                if kept.score != m.score {
                    kept.score = m.score.clone();
                    changed = true;
                }
            }
        }
        if changed {
            self.save();
        }
        let mut seen = Vec::new();
        for m in matches {
            if !plays_for(m, &self.teams_followed) {
                continue;
            }
            let known = self
                .team_scores
                .iter()
                .find(|slot| slot.0 == m.id)
                .map(|slot| slot.1.clone());
            if let Some(score) = known
                && score != m.score
            {
                lines.push(goal_line(m));
            }
            seen.push((m.id.clone(), m.score.clone()));
        }
        for (id, score) in seen {
            match self.team_scores.iter_mut().find(|slot| slot.0 == id) {
                Some(slot) => slot.1 = score,
                None => self.team_scores.push((id, score)),
            }
        }
        let excess = self.team_scores.len().saturating_sub(200);
        if excess > 0 {
            self.team_scores.drain(..excess);
        }
        let sound = self.goal_sound;
        for line in lines {
            self.notifier
                .update(cx, |notifier, cx| notifier.goal(&line, sound, cx));
        }
    }

    /// Follows one match for its goals, or stops following it.
    fn toggle_match(&mut self, entry: Followed) {
        if let Some(at) = self.followed.iter().position(|kept| kept.id == entry.id) {
            self.followed.remove(at);
        } else if self.followed.len() < MATCHES_MAX {
            self.followed.push(entry);
        }
        self.save();
    }

    /// Follows `club` for its goals, or stops following it.
    fn toggle_team(&mut self, club: Club) {
        if let Some(at) = self
            .teams_followed
            .iter()
            .position(|kept| kept.id == club.id)
        {
            self.teams_followed.remove(at);
        } else if self.teams_followed.len() < TEAMS_MAX {
            self.teams_followed.push(club);
        }
        self.team_scores.clear();
        self.save();
    }

    /// How many of the matches shown are being played now, for the rail.
    pub fn live_count(&self) -> usize {
        self.matches.iter().filter(|m| m.live).count()
    }

    /// One team's name: a button that follows that team for its goals.
    fn team_button(
        &self,
        index: usize,
        side: &str,
        name: &str,
        id: &str,
        cx: &mut Context<Self>,
    ) -> Button {
        let following = self.teams_followed.iter().any(|kept| kept.id == id);
        let entry = Club {
            id: id.to_owned(),
            name: name.to_owned(),
        };
        Button::new(format!("team{index}{side}"))
            .label(name.to_owned())
            .variant(if following {
                ButtonVariant::Primary
            } else {
                ButtonVariant::Ghost
            })
            .tooltip(if following {
                "Stop following this team"
            } else {
                "Follow this team for goals"
            })
            .on_click(cx.listener(move |pane, _, _, cx| {
                pane.toggle_team(entry.clone());
                cx.notify();
            }))
    }

    /// Follows `club`, up to the limit, and keeps it.
    fn pick(&mut self, club: Club) {
        if self.clubs.len() < CLUBS_MAX && !self.clubs.iter().any(|kept| kept.id == club.id) {
            self.clubs.push(club);
            self.save();
        }
    }

    /// Keeps a club the leagues showed, once, for the picker.
    fn remember(&mut self, id: &str, name: &str) {
        if id.is_empty() || name.is_empty() || self.teams.iter().any(|club| club.id == id) {
            return;
        }
        self.teams.push(Club {
            id: id.to_owned(),
            name: name.to_owned(),
        });
    }

    /// Asks every league at once and shows the followed clubs' matches from
    /// all of them: what is being played now first, then the day in order. A
    /// league that fails is counted and left out; the others stay on screen.
    fn sweep(&mut self, cx: &mut Context<Self>) {
        if !football_enabled() {
            self.matches.clear();
            self.football_note = "Football is disabled by the administrator.".into();
            cx.notify();
            return;
        }
        self.swept = Some(Instant::now());
        self.football_note = "Loading…".into();
        let day = self.shown_day();
        cx.spawn(async move |this, cx| {
            let mut asks = Vec::new();
            for (league, _) in LEAGUES {
                asks.push(cx.background_spawn(async move { fetch(league, Some(day)) }));
            }
            let mut found = Vec::new();
            let mut failed = 0_usize;
            for ask in asks {
                match ask.await {
                    Ok(mut matches) => found.append(&mut matches),
                    Err(_) => failed += 1,
                }
            }
            let _ = this.update(cx, |pane, cx| {
                pane.gathered(found, failed, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Takes a sweep's answer: the clubs' matches from every league, and
    /// every club name the leagues showed, for the picker.
    fn gathered(&mut self, found: Vec<Match>, failed: usize, cx: &mut Context<Self>) {
        for m in &found {
            self.remember(&m.home_id, &m.home);
            self.remember(&m.away_id, &m.away);
        }
        self.teams.sort_by(|a, b| a.name.cmp(&b.name));
        let mut seen = HashSet::new();
        self.teams.retain(|club| seen.insert(club.id.clone()));
        self.spot_goals(&found, cx);
        self.swept_matches = found;
        self.sweep_failures = failed;
        self.filter();
        self.load_logos(cx);
    }

    /// The day the date picker shows.
    fn shown_day(&self) -> NaiveDate {
        Local::now().date_naive() + chrono::Duration::days(self.day_offset)
    }

    /// Reads the crests the shown matches need, once each, off the
    /// window thread. A crest that fails stays a plain circle.
    fn load_logos(&mut self, cx: &mut Context<Self>) {
        let mut wanted: Vec<String> = Vec::new();
        for m in &self.matches {
            for url in [&m.home_logo, &m.away_logo, &m.league_logo] {
                if !url.is_empty()
                    && !self.logos.contains_key(url)
                    && !self.logo_pending.contains(url)
                    && !wanted.contains(url)
                {
                    wanted.push(url.clone());
                }
            }
        }
        if wanted.is_empty() {
            return;
        }
        for url in &wanted {
            self.logo_pending.insert(url.clone());
        }
        cx.spawn(async move |this, cx| {
            let read = cx
                .background_spawn(async move {
                    wanted
                        .into_iter()
                        .map(|url| {
                            let picture = fetch_logo(&url)
                                .map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Png, bytes)));
                            (url, picture)
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update(cx, |pane, cx| {
                for (url, picture) in read {
                    pane.logo_pending.remove(&url);
                    pane.logos.insert(url, picture);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// One crest at `size`, or a plain themed circle while it loads
    /// or when the provider sent none.
    fn crest(&self, url: &str, size: f32, theme: natizap_ui::theme::Theme) -> gpui::Div {
        let circle = div()
            .size(px(size))
            .flex_none()
            .rounded_full()
            .bg(rgb(theme.raised))
            .border_1()
            .border_color(rgb(theme.line));
        match self.logos.get(url).and_then(|picture| picture.as_ref()) {
            Some(picture) => circle.child(
                img(picture.clone())
                    .size_full()
                    .rounded_full()
                    .object_fit(ObjectFit::Contain),
            ),
            None => circle,
        }
    }

    /// Shows the followed clubs' matches from the last sweep, and says how
    /// the sweep went. Picking a club, or dropping one, only re-runs this.
    fn filter(&mut self) {
        if !self.mine {
            self.matches = self.swept_matches.clone();
            self.football_note = if self.matches.is_empty() {
                "No matches on this day.".to_owned()
            } else if self.sweep_failures == 0 {
                format!("{} leagues · ESPN + FotMob, unofficial", LEAGUES.len())
            } else {
                format!(
                    "{} leagues · {} did not answer",
                    LEAGUES.len(),
                    self.sweep_failures
                )
            };
            return;
        }
        self.matches = followed(&self.swept_matches, &self.clubs);
        self.football_note = if self.clubs.is_empty() {
            format!("Pick up to {} clubs below.", CLUBS_MAX)
        } else if self.matches.is_empty() {
            "No matches for your clubs.".to_owned()
        } else if self.sweep_failures == 0 {
            format!("My clubs · {} leagues", LEAGUES.len())
        } else {
            format!(
                "My clubs · {} leagues · {} did not answer",
                LEAGUES.len(),
                self.sweep_failures
            )
        };
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if !football_enabled() {
            self.matches.clear();
            self.football_note = "Football is disabled by the administrator.".into();
            cx.notify();
            return;
        }
        if self.mine || self.all_leagues {
            self.sweep(cx);
            return;
        }
        let league = LEAGUES[self.league].0;
        let day = self.shown_day();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { fetch(league, Some(day)) })
                .await;
            let _ = this.update(cx, |pane, cx| {
                match result {
                    Ok(matches) => {
                        pane.football_note = if matches.is_empty() {
                            "No matches today.".into()
                        } else {
                            format!(
                                "{} · {}",
                                LEAGUES[pane.league].1,
                                source(LEAGUES[pane.league].0)
                            )
                        };
                        pane.spot_goals(&matches, cx);
                        pane.matches = matches;
                        pane.load_logos(cx);
                    }
                    Err(error) => pane.football_note = format!("Could not load: {error}"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Rings the azan: the user's sound file when one is chosen, else
    /// the attached default azan recording (a file that cannot be read
    /// falls back to that recording, and only then to the generated
    /// melody), on a thread of its own so decoding never stalls the
    /// window. Stoppable from the pane while it plays.
    fn ring_azan(&mut self) {
        self.stop_azan();
        let stop = Arc::new(AtomicBool::new(false));
        let done = Arc::new(AtomicBool::new(false));
        let file = self.azan_file.clone();
        let (thread_stop, thread_done) = (Arc::clone(&stop), Arc::clone(&done));
        let playing = std::thread::Builder::new()
            .name("natizap-azan".into())
            .spawn(move || {
                let samples = file
                    .as_ref()
                    .and_then(|file| {
                        natizap_playback::sound_samples(file, AZAN_RATE)
                            .ok()
                            .filter(|samples| !samples.is_empty())
                    })
                    .or_else(default_azan_samples)
                    .map(|samples| {
                        samples
                            .into_iter()
                            .take(AZAN_RATE as usize * 600)
                            .collect::<Vec<f32>>()
                    })
                    .unwrap_or_else(azan_melody);
                match natizap_playback::Clip::play(&samples, AZAN_RATE) {
                    Ok(clip) => {
                        let until = Instant::now() + clip.length();
                        while Instant::now() < until && !thread_stop.load(Ordering::Relaxed) {
                            std::thread::sleep(Duration::from_millis(100));
                        }
                    }
                    Err(error) => {
                        natizap_ui::log_note(&format!("azan could not play: {error}"));
                    }
                }
                thread_done.store(true, Ordering::Relaxed);
            });
        match playing {
            Ok(_) => self.azan_playing = Some(AzanPlaying { stop, done }),
            Err(error) => {
                natizap_ui::log_note(&format!("azan could not start: {error}"));
            }
        }
    }

    fn stop_azan(&mut self) {
        if let Some(playing) = self.azan_playing.take() {
            playing.stop.store(true, Ordering::Relaxed);
        }
    }

    /// Whether the azan is still sounding (for the Stop button).
    fn azan_sounding(&self) -> bool {
        self.azan_playing
            .as_ref()
            .is_some_and(|playing| !playing.done.load(Ordering::Relaxed))
    }

    /// The azan card the window shows over any place, while one rings.
    pub fn azan_call(&self) -> Option<AzanCall> {
        self.azan_call.clone()
    }

    /// Silences the azan from its card: the card stays, saying so,
    /// until it is dismissed or its time runs out.
    pub fn silence_azan(&mut self) {
        self.stop_azan();
        if let Some(call) = &mut self.azan_call {
            call.silenced = true;
        }
    }

    /// Minimizes the azan card to a small pill: the sound keeps
    /// playing, and the pill closes by itself when the sound
    /// ends. A card already silent stays minimized until it is
    /// expanded, dismissed or its time runs out, as before.
    pub fn minimize_azan(&mut self, cx: &mut Context<Self>) {
        if let Some(call) = &mut self.azan_call {
            call.minimized = true;
        }
        if !self.azan_sounding() {
            return;
        }
        // Watch for the sound's end once a second, only while
        // minimized: expanding or dismissing ends the watch, and
        // silencing counts as the sound ending.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_spawn(async {
                    std::thread::sleep(Duration::from_secs(1));
                })
                .await;
                let keep = this
                    .update(cx, |pane, cx| {
                        if !pane.azan_call.as_ref().is_some_and(|call| call.minimized) {
                            return false;
                        }
                        if pane.azan_sounding() {
                            return true;
                        }
                        pane.dismiss_azan();
                        cx.notify();
                        false
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        })
        .detach();
    }

    /// Expands a minimized azan card back to the full card.
    pub fn restore_azan(&mut self) {
        if let Some(call) = &mut self.azan_call {
            call.minimized = false;
        }
    }

    /// Dismisses the azan card, silencing what still sounds.
    pub fn dismiss_azan(&mut self) {
        self.stop_azan();
        self.azan_call = None;
    }

    /// Takes the azan card down without silencing it, for opening
    /// the Prayer place, whose banner and Stop azan carry it there.
    pub fn dismiss_azan_keep_sound(&mut self) {
        self.azan_call = None;
    }

    /// The details line under the prayer on its card.
    /// The azkar showing now, for the window's pill at its top:
    /// the text and a count naming this showing, so the fade plays
    /// once per azkar. Nothing once its five seconds are up.
    pub fn azkar(&self) -> Option<(String, u64)> {
        let (text, until, seq) = self.azkar_shown.as_ref()?;
        (Instant::now() < *until).then(|| (text.clone(), *seq))
    }

    /// Shows the next azkar for five seconds, then takes it down.
    /// Nothing while azkar are off or the remote prayer switch is
    /// false, like the rest of the Prayer place.
    pub fn show_azkar(&mut self, cx: &mut Context<Self>) {
        if !self.azkar_on || !prayer_enabled() {
            return;
        }
        let remote = remote_azkar();
        let text = if remote.is_empty() {
            AZKAR[self.azkar_at % AZKAR.len()].to_owned()
        } else {
            remote[self.azkar_at % remote.len()].clone()
        };
        self.azkar_at = self.azkar_at.wrapping_add(1);
        self.azkar_seq = self.azkar_seq.wrapping_add(1);
        let seq = self.azkar_seq;
        // A long azkar wraps to more lines (fix264) and stays
        // long enough to read them: five seconds, plus two a
        // line past the second, fifteen at the most.
        let lines = text
            .lines()
            .map(|line| line.chars().count().div_ceil(38).max(1))
            .sum::<usize>()
            .max(1);
        let showing = Duration::from_secs((5 + lines.saturating_sub(2) * 2).min(15) as u64);
        self.azkar_shown = Some((text, Instant::now() + showing, seq));
        self.save();
        cx.spawn(async move |this, cx| {
            cx.background_spawn(async move {
                std::thread::sleep(showing);
            })
            .await;
            let _ = this.update(cx, |pane, cx| {
                if pane
                    .azkar_shown
                    .as_ref()
                    .is_some_and(|(_, _, shown)| *shown == seq)
                {
                    pane.azkar_shown = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Takes the azkar pill down at once, for a click on it.
    pub fn dismiss_azkar(&mut self) {
        self.azkar_shown = None;
    }

    fn azan_details(&self, away: &str) -> String {
        format!(
            "{} \u{b7} {} \u{b7} Asr: {} \u{b7} {away}",
            CITIES[self.city].name,
            Method::ALL[self.method].label(),
            if self.hanafi { "Hanafi" } else { "Shafi'i" }
        )
    }

    /// Shows the azan card for the prayer `name` at `at` minutes,
    /// `away` saying how far it is; the card goes by itself after
    /// `for_secs`, silencing what still sounds.
    fn show_azan_call(&mut self, name: &str, at: f64, away: &str, for_secs: u64) {
        self.azan_call = Some(AzanCall {
            name: name.to_owned(),
            time: hhmm(at),
            details: self.azan_details(away),
            silenced: !self.azan_ring,
            minimized: false,
            until: Instant::now() + Duration::from_secs(for_secs),
        });
    }

    /// The Test azan button rings the card too, for the next prayer,
    /// so the card can be seen without waiting for a reminder.
    fn show_test_azan_call(&mut self) {
        let now = Local::now();
        let minutes = f64::from(now.hour() * 60 + now.minute());
        let today = times(
            now.date_naive(),
            CITIES[self.city],
            Method::ALL[self.method],
            self.hanafi,
        );
        let next = today
            .iter()
            .enumerate()
            .find(|(i, at)| *i != 1 && **at > minutes);
        match next {
            Some((i, at)) => self.show_azan_call(NAMES[i], *at, "test azan", 600),
            None => self.show_azan_call("Azan", minutes, "test azan", 600),
        }
        if let Some(call) = &mut self.azan_call {
            call.silenced = false;
        }
    }

    fn choose_azan_file(&mut self, cx: &mut Context<Self>) {
        let picking = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose azan sound".into()),
        });
        cx.spawn(async move |this, cx| {
            let file = match picking.await {
                Ok(Ok(Some(mut paths))) if !paths.is_empty() => paths.swap_remove(0),
                _ => return,
            };
            let _ = this.update(cx, |pane, cx| {
                pane.azan_file = Some(file);
                pane.save();
                cx.notify();
            });
        })
        .detach();
    }

    fn check_reminder(&mut self, cx: &mut Context<Self>) {
        // The remote switch off hides prayer whole: a card already
        // showing goes, and its azan is silenced with it.
        if !prayer_enabled() {
            if self.azan_call.is_some() || self.azan_sounding() || self.azkar_shown.is_some() {
                self.dismiss_azan();
                self.azkar_shown = None;
                self.azkar_next = None;
                cx.notify();
            }
            return;
        }
        // The card goes by itself once its time runs out.
        if self
            .azan_call
            .as_ref()
            .is_some_and(|call| Instant::now() >= call.until)
        {
            self.dismiss_azan();
            cx.notify();
        }
        let now = Local::now();
        let minutes = f64::from(now.hour() * 60 + now.minute());
        let today = times(
            now.date_naive(),
            CITIES[self.city],
            Method::ALL[self.method],
            self.hanafi,
        );
        // The azkar pill on its own beat, whatever the reminder is set to.
        if self.azkar_on {
            match self.azkar_when {
                AzkarWhen::Hourly => {
                    let key = format!("{}-{}", now.date_naive(), now.hour());
                    match &self.azkar_hour {
                        None => self.azkar_hour = Some(key),
                        Some(last) if *last != key => {
                            self.azkar_hour = Some(key);
                            self.show_azkar(cx);
                        }
                        _ => {}
                    }
                }
                AzkarWhen::AfterPrayer => {
                    for (i, at) in today.iter().enumerate() {
                        if i == 1 {
                            continue;
                        }
                        let key = format!("{}-{}", now.date_naive(), NAMES[i]);
                        if minutes >= *at
                            && minutes < at + 1.0
                            && self.azkar_prayer.as_deref() != Some(&key)
                        {
                            self.azkar_prayer = Some(key);
                            self.show_azkar(cx);
                        }
                    }
                }
                AzkarWhen::Startup => {}
                beat @ (AzkarWhen::Every5
                | AzkarWhen::Every10
                | AzkarWhen::Every30
                | AzkarWhen::Every40) => {
                    let interval = beat.interval().expect("a beat has an interval");
                    match self.azkar_next {
                        // Armed again after the remote switch hid
                        // prayer: count from now, never fire at once.
                        None => self.azkar_next = Some(Instant::now() + interval),
                        Some(due) if Instant::now() >= due => {
                            self.azkar_next = Some(Instant::now() + interval);
                            self.show_azkar(cx);
                        }
                        _ => {}
                    }
                }
            }
        }
        if self.reminder_min < 0 {
            return;
        }
        for (i, at) in today.iter().enumerate() {
            if i == 1 {
                continue; // Sunrise is shown, not reminded.
            }
            let key = format!("{}-{}", now.date_naive(), NAMES[i]);
            if (at - minutes - self.reminder_min as f64).abs() < 0.6
                && self.reminded.as_deref() != Some(&key)
            {
                self.reminded = Some(key);
                self.banner = Some(format!(
                    "{} at {} (in {} min)",
                    NAMES[i],
                    hhmm(*at),
                    self.reminder_min
                ));
                natizap_ui::log_note(&format!("prayer reminder: {}", NAMES[i]));
                // The card shows over any place, like an incoming
                // call, ringing or silent alike; it stays until the
                // prayer and five minutes past it.
                let away = match self.reminder_min {
                    0 => "now".to_owned(),
                    n => format!("in {n} min"),
                };
                let for_secs = u64::try_from(self.reminder_min).unwrap_or(0) * 60 + 300;
                self.show_azan_call(NAMES[i], *at, &away, for_secs);
                if self.azan_ring {
                    self.ring_azan();
                }
                cx.notify();
            }
        }
    }
}

impl ExtrasPane {
    /// The club picker: a search field over every club the leagues showed,
    /// each name a button that follows it.
    /// One match as a scoreboard row: home name and crest, the time
    /// or score in the middle (the minute in red while it is played),
    /// then the away crest and name. Events and the follow button sit
    /// under the row, quiet.
    fn match_row(
        &self,
        index: usize,
        m: &Match,
        theme: natizap_ui::theme::Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let ended = !m.live
            && (m.status.starts_with("FT")
                || m.status.contains("Full Time")
                || m.status.contains("AET")
                || m.status.contains("Pen"));
        let following_match = self.followed.iter().any(|kept| kept.id == m.id);
        let entry = Followed {
            id: m.id.clone(),
            league: LEAGUES
                .iter()
                .find(|(_, label)| *label == m.league)
                .map_or(LEAGUES[self.league].0, |(id, _)| *id)
                .to_owned(),
            score: m.score.clone(),
        };
        let centre_top = if m.live {
            m.status.clone()
        } else if ended {
            "FT".to_owned()
        } else {
            String::new()
        };
        let centre = if m.live || ended {
            m.score.clone()
        } else if m.kickoff_ts != i64::MAX {
            chrono::DateTime::from_timestamp(m.kickoff_ts, 0)
                .map(|at| at.with_timezone(&Local).format("%H:%M").to_string())
                .unwrap_or_else(|| m.status.clone())
        } else {
            m.status.clone()
        };
        let mut row = div().px_3().py_2().flex().flex_col().gap_1().child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .justify_end()
                        .child(self.team_button(index, "home", &m.home, &m.home_id, cx)),
                )
                .child(self.crest(&m.home_logo, 34.0, theme))
                .child(
                    div()
                        .w(px(76.0))
                        .flex_none()
                        .flex()
                        .flex_col()
                        .items_center()
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(if m.live { theme.alert } else { theme.muted }))
                                .child(centre_top),
                        )
                        .child(
                            div()
                                .text_size(px(16.0))
                                .font_weight(FontWeight::BOLD)
                                .child(centre),
                        ),
                )
                .child(self.crest(&m.away_logo, 34.0, theme))
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .child(self.team_button(index, "away", &m.away, &m.away_id, cx)),
                ),
        );
        for event in &m.events {
            row = row.child(
                div()
                    .text_size(px(12.0))
                    .text_color(rgb(if event.contains("Goal") {
                        theme.mint
                    } else if event.contains("Yellow") {
                        0xd9a400
                    } else if event.contains("Red") {
                        theme.alert
                    } else {
                        theme.muted
                    }))
                    .child(event.clone()),
            );
        }
        if !m.id.is_empty() && !ended {
            row = row.child(
                div().flex().justify_end().child(
                    Button::new(format!("follow-match{index}"))
                        .label(if following_match {
                            "Following goals ×"
                        } else {
                            "Follow goals"
                        })
                        .variant(if following_match {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Ghost
                        })
                        .on_click(cx.listener(move |pane, _, _, cx| {
                            pane.toggle_match(entry.clone());
                            cx.notify();
                        })),
                ),
            );
        }
        row
    }

    /// The calendar under the date bar: a month grid in theme colors,
    /// the shown day filled with the accent, today ringed.
    fn calendar(&self, theme: natizap_ui::theme::Theme, cx: &mut Context<Self>) -> gpui::Div {
        let today = Local::now().date_naive();
        let shown = self.shown_day();
        let first = NaiveDate::from_ymd_opt(shown.year(), shown.month(), 1)
            .unwrap_or(today)
            .checked_add_months(chrono::Months::new(self.cal_offset.unsigned_abs() as u32));
        let first = match (first, self.cal_offset < 0) {
            (Some(day), false) => day,
            _ => NaiveDate::from_ymd_opt(shown.year(), shown.month(), 1)
                .unwrap_or(today)
                .checked_sub_months(chrono::Months::new(self.cal_offset.unsigned_abs() as u32))
                .unwrap_or(today),
        };
        let next_month = first
            .checked_add_months(chrono::Months::new(1))
            .unwrap_or(first);
        let days = (next_month - first).num_days();
        let lead = i64::from(first.weekday().num_days_from_sunday());
        let mut grid = div().flex().flex_col().gap_1().child(div().flex().children(
            ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"].map(|day| {
                div()
                    .flex_1()
                    .flex()
                    .justify_center()
                    .text_size(px(11.0))
                    .text_color(rgb(theme.muted))
                    .child(day)
            }),
        ));
        let mut cell = -lead;
        while cell < days {
            let mut week = div().flex();
            for _ in 0..7 {
                let date = first + chrono::Duration::days(cell);
                if cell < 0 || cell >= days {
                    week = week.child(div().flex_1());
                } else {
                    let offset = (date - today).num_days();
                    let picked = date == shown;
                    week = week.child(
                        div()
                            .flex_1()
                            .flex()
                            .justify_center()
                            .child(
                                Button::new(format!("cal-day{offset}"))
                                    .label(format!("{}", date.day()))
                                    .variant(if picked {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Ghost
                                    })
                                    .tooltip(if date == today {
                                        "Today"
                                    } else {
                                        "Show this day"
                                    })
                                    .on_click(cx.listener(move |pane, _, _, cx| {
                                        pane.day_offset = offset;
                                        pane.cal_offset = 0;
                                        pane.calendar_open = false;
                                        pane.swept = None;
                                        pane.refresh(cx);
                                    })),
                            )
                            .when(date == today && !picked, |d| {
                                d.border_1().border_color(rgb(theme.accent)).rounded_full()
                            }),
                    );
                }
                cell += 1;
            }
            grid = grid.child(week);
        }
        div()
            .p_3()
            .rounded_xl()
            .bg(rgb(theme.panel))
            .border_1()
            .border_color(rgb(theme.line))
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        Button::new("cal-prev")
                            .label("‹")
                            .variant(ButtonVariant::Ghost)
                            .tooltip("Previous month")
                            .on_click(cx.listener(|pane, _, _, cx| {
                                pane.cal_offset -= 1;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .child(first.format("%B %Y").to_string()),
                    )
                    .child(
                        Button::new("cal-next")
                            .label("›")
                            .variant(ButtonVariant::Ghost)
                            .tooltip("Next month")
                            .on_click(cx.listener(|pane, _, _, cx| {
                                pane.cal_offset += 1;
                                cx.notify();
                            })),
                    ),
            )
            .child(grid)
            .child(
                div().flex().justify_center().child(
                    Button::new("cal-today")
                        .label("Today")
                        .variant(ButtonVariant::Ghost)
                        .on_click(cx.listener(|pane, _, _, cx| {
                            pane.day_offset = 0;
                            pane.cal_offset = 0;
                            pane.calendar_open = false;
                            pane.swept = None;
                            pane.refresh(cx);
                        })),
                ),
            )
    }

    fn picker(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let query = self.search.read(cx).text().trim().to_lowercase();
        let mut rows = div().flex().flex_col().gap_1();
        let mut shown = 0_usize;
        for (i, club) in self.teams.iter().enumerate() {
            if shown >= PICKER_ROWS {
                break;
            }
            if self.clubs.iter().any(|kept| kept.id == club.id) {
                continue;
            }
            if !query.is_empty() && !club.name.to_lowercase().contains(&query) {
                continue;
            }
            shown += 1;
            let club = club.clone();
            rows = rows.child(
                Button::new(("team", i))
                    .label(club.name.clone())
                    .variant(ButtonVariant::Ghost)
                    .on_click(cx.listener(move |pane, _, _, cx| {
                        pane.pick(club.clone());
                        pane.picker_open = false;
                        pane.filter();
                        cx.notify();
                    })),
            );
        }
        if shown == 0 {
            rows = rows.child(
                div()
                    .text_size(px(12.0))
                    .text_color(rgb(theme.muted))
                    .child(if self.teams.is_empty() {
                        "No club names yet: the leagues are still being read.".to_owned()
                    } else {
                        "No club by that name among these matches.".to_owned()
                    }),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(self.search.clone())
            .child(rows)
    }
}

impl Render for ExtrasPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let (title, enabled) = match self.mode {
            ExtrasMode::Football => ("Football", football_enabled()),
            ExtrasMode::Prayer => ("Prayer times", prayer_enabled()),
        };
        let mut list = div()
            .id("extras-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_5()
            .pb_4()
            .flex()
            .flex_col()
            .gap_2();
        if !enabled {
            list = list.child(
                div()
                    .text_color(rgb(theme.muted))
                    .child(format!("{title} is disabled by the administrator.")),
            );
        } else if self.mode == ExtrasMode::Football {
            // The date bar: previous day, the day itself (tap for the
            // calendar), next day — then Live and By time under it,
            // like the scoreboard this follows, in theme colors.
            let shown_day = self.shown_day();
            let day_label = if self.day_offset == 0 {
                "Today's Matches".to_owned()
            } else if self.day_offset == 1 {
                "Tomorrow's Matches".to_owned()
            } else if self.day_offset == -1 {
                "Yesterday's Matches".to_owned()
            } else {
                shown_day.format("%a %d %b %Y").to_string()
            };
            list = list
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .px_1()
                        .child(
                            Button::new("day-prev")
                                .label("‹")
                                .variant(ButtonVariant::Ghost)
                                .tooltip("Previous day")
                                .on_click(cx.listener(|pane, _, _, cx| {
                                    pane.day_offset -= 1;
                                    pane.cal_offset = 0;
                                    pane.swept = None;
                                    pane.refresh(cx);
                                })),
                        )
                        .child(
                            Button::new("day-pick")
                                .label(format!(
                                    "{day_label} {}",
                                    if self.calendar_open { "▴" } else { "▾" }
                                ))
                                .variant(if self.calendar_open {
                                    ButtonVariant::Primary
                                } else {
                                    ButtonVariant::Ghost
                                })
                                .tooltip("Pick a day")
                                .on_click(cx.listener(|pane, _, _, cx| {
                                    pane.calendar_open = !pane.calendar_open;
                                    pane.cal_offset = 0;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("day-next")
                                .label("›")
                                .variant(ButtonVariant::Ghost)
                                .tooltip("Next day")
                                .on_click(cx.listener(|pane, _, _, cx| {
                                    pane.day_offset += 1;
                                    pane.cal_offset = 0;
                                    pane.swept = None;
                                    pane.refresh(cx);
                                })),
                        ),
                )
                .when(self.calendar_open, |d| d.child(self.calendar(theme, cx)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .px_3()
                                .py_1()
                                .rounded_full()
                                .bg(rgb(if self.live_only {
                                    theme.alert
                                } else {
                                    theme.raised
                                }))
                                .text_color(rgb(if self.live_only {
                                    theme.accent_ink
                                } else {
                                    theme.muted
                                }))
                                .font_weight(FontWeight::BOLD)
                                .child(
                                    Button::new("live-only")
                                        .label("Live")
                                        .variant(ButtonVariant::Ghost)
                                        .tooltip("Only matches being played now")
                                        .on_click(cx.listener(|pane, _, _, cx| {
                                            pane.live_only = !pane.live_only;
                                            pane.save();
                                            cx.notify();
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .px_3()
                                .py_1()
                                .rounded_full()
                                .bg(rgb(if self.by_time {
                                    theme.accent
                                } else {
                                    theme.raised
                                }))
                                .text_color(rgb(if self.by_time {
                                    theme.accent_ink
                                } else {
                                    theme.muted
                                }))
                                .child(
                                    Button::new("by-time")
                                        .label("◷ By time")
                                        .variant(ButtonVariant::Ghost)
                                        .tooltip("Kickoff order across leagues")
                                        .on_click(cx.listener(|pane, _, _, cx| {
                                            pane.by_time = !pane.by_time;
                                            cx.notify();
                                        })),
                                ),
                        ),
                );
            // The clubs row: the one control that changes what the
            // list below means, with the league filter beside it.
            let mut following = div().flex().flex_wrap().gap_1();
            following = following.child(
                Button::new("my-clubs")
                    .label(if self.mine {
                        "My clubs: on"
                    } else {
                        "My clubs"
                    })
                    .variant(if self.mine {
                        ButtonVariant::Primary
                    } else {
                        ButtonVariant::Ghost
                    })
                    .on_click(cx.listener(|pane, _, _, cx| {
                        pane.mine = !pane.mine;
                        pane.save();
                        pane.swept = None;
                        pane.refresh(cx);
                    })),
            );
            for (i, club) in self.clubs.iter().enumerate() {
                following = following.child(
                    Button::new(("club", i))
                        .label(format!("{} ×", club.name))
                        .variant(ButtonVariant::Ghost)
                        .on_click(cx.listener(move |pane, _, _, cx| {
                            pane.clubs.remove(i);
                            pane.save();
                            pane.filter();
                            cx.notify();
                        })),
                );
            }
            following = following.child(
                Button::new("goal-sound")
                    .label(if self.goal_sound {
                        "Goal sound: on"
                    } else {
                        "Goal sound: off"
                    })
                    .variant(if self.goal_sound {
                        ButtonVariant::Primary
                    } else {
                        ButtonVariant::Ghost
                    })
                    .on_click(cx.listener(|pane, _, _, cx| {
                        pane.goal_sound = !pane.goal_sound;
                        pane.save();
                        cx.notify();
                    })),
            );
            if self.mine && self.clubs.len() < CLUBS_MAX {
                following = following.child(
                    Button::new("add-club")
                        .label(if self.picker_open {
                            "Add club ▴"
                        } else {
                            "Add club ▾"
                        })
                        .variant(if self.picker_open {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Ghost
                        })
                        .on_click(cx.listener(|pane, _, _, cx| {
                            pane.picker_open = !pane.picker_open;
                            cx.notify();
                        })),
                );
            }
            list = list.child(following);
            if self.mine {
                if self.picker_open && self.clubs.len() < CLUBS_MAX {
                    list = list.child(self.picker(cx));
                }
            } else {
                let mut leagues = div().flex().flex_wrap().gap_1();
                leagues = leagues.child(
                    Button::new("league-all")
                        .label("All leagues")
                        .variant(if self.all_leagues {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Ghost
                        })
                        .on_click(cx.listener(|pane, _, _, cx| {
                            pane.all_leagues = true;
                            pane.swept = None;
                            pane.refresh(cx);
                        })),
                );
                for (i, (_, label)) in LEAGUES.iter().enumerate() {
                    leagues = leagues.child(
                        Button::new(("league", i))
                            .label(*label)
                            .variant(if !self.all_leagues && i == self.league {
                                ButtonVariant::Primary
                            } else {
                                ButtonVariant::Ghost
                            })
                            .on_click(cx.listener(move |pane, _, _, cx| {
                                pane.all_leagues = false;
                                pane.league = i;
                                pane.football_note = "Loading…".into();
                                pane.refresh(cx);
                            })),
                    );
                }
                list = list.child(leagues);
            }
            list = list
                .child(
                    div()
                        .pt_2()
                        .font_weight(FontWeight::BOLD)
                        .text_size(px(15.0))
                        .child(if self.live_only {
                            "Live Football Scores"
                        } else if self.mine {
                            "My Clubs"
                        } else {
                            "Popular Football Leagues"
                        }),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(rgb(theme.muted))
                        .child(self.football_note.clone()),
                );
            let mut shown: Vec<usize> = self
                .matches
                .iter()
                .enumerate()
                .filter(|(_, m)| !self.live_only || m.live)
                .map(|(index, _)| index)
                .collect();
            if shown.is_empty() {
                list = list.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(rgb(theme.muted))
                        .child(if self.live_only {
                            "Nothing is being played now."
                        } else {
                            "No matches on this day."
                        }),
                );
            }
            if self.by_time {
                shown.sort_by_key(|&index| {
                    let m = &self.matches[index];
                    (m.kickoff_ts, index)
                });
                let mut section = div()
                    .rounded_xl()
                    .bg(rgb(theme.panel))
                    .border_1()
                    .border_color(rgb(theme.line))
                    .flex()
                    .flex_col();
                for (row, index) in shown.iter().enumerate() {
                    let m = &self.matches[*index];
                    if row > 0 {
                        section = section.child(div().h(px(1.0)).bg(rgb(theme.line)));
                    }
                    section = section
                        .child(
                            div()
                                .px_3()
                                .pt_2()
                                .text_size(px(11.0))
                                .text_color(rgb(theme.muted))
                                .child(format!("{} · {}", m.league, m.country)),
                        )
                        .child(self.match_row(*index, m, theme, cx));
                }
                if !shown.is_empty() {
                    list = list.child(section);
                }
            } else {
                // Grouped by league, in the leagues' own order, each
                // under its crest, name and country.
                let mut order: Vec<String> = LEAGUES
                    .iter()
                    .map(|(_, label)| (*label).to_owned())
                    .collect();
                for &index in &shown {
                    let league = &self.matches[index].league;
                    if !order.contains(league) {
                        order.push(league.clone());
                    }
                }
                for league in order {
                    let rows: Vec<usize> = shown
                        .iter()
                        .copied()
                        .filter(|&index| self.matches[index].league == league)
                        .collect();
                    if rows.is_empty() {
                        continue;
                    }
                    let first = &self.matches[rows[0]];
                    let mut section = div()
                        .rounded_xl()
                        .bg(rgb(theme.panel))
                        .border_1()
                        .border_color(rgb(theme.line))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .px_3()
                                .py_2()
                                .flex()
                                .items_center()
                                .gap_2()
                                .bg(rgb(theme.raised))
                                .rounded_xl()
                                .child(
                                    div()
                                        .text_color(rgb(theme.accent))
                                        .text_size(px(16.0))
                                        .child("☆"),
                                )
                                .child(self.crest(&first.league_logo, 28.0, theme))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .child(
                                            div()
                                                .font_weight(FontWeight::BOLD)
                                                .child(league.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(rgb(theme.muted))
                                                .child(first.country.clone()),
                                        ),
                                ),
                        );
                    for (row, index) in rows.iter().enumerate() {
                        if row > 0 {
                            section = section.child(div().h(px(1.0)).bg(rgb(theme.line)));
                        }
                        section =
                            section.child(self.match_row(*index, &self.matches[*index], theme, cx));
                    }
                    list = list.child(section);
                }
            }
        } else {
            if let Some(banner) = &self.banner {
                list = list.child(
                    div()
                        .p_3()
                        .rounded_lg()
                        .bg(rgb(theme.accent))
                        .text_color(rgb(theme.accent_ink))
                        .font_weight(FontWeight::BOLD)
                        .child(banner.clone()),
                );
            }
            let today = times(
                Local::now().date_naive(),
                CITIES[self.city],
                Method::ALL[self.method],
                self.hanafi,
            );
            let now_min = {
                let now = Local::now();
                f64::from(now.hour() * 60 + now.minute())
            };
            let next = today.iter().position(|at| *at > now_min);
            for (i, at) in today.iter().enumerate() {
                list = list.child(
                    div()
                        .p_3()
                        .rounded_lg()
                        .bg(rgb(theme.raised))
                        .flex()
                        .justify_between()
                        .when(Some(i) == next, |d| {
                            d.border_1().border_color(rgb(theme.accent))
                        })
                        .child(div().font_weight(FontWeight::BOLD).child(NAMES[i]))
                        .child(div().child(hhmm(*at))),
                );
            }
            let mut cities = div().flex().flex_wrap().gap_1();
            for (i, city) in CITIES.iter().enumerate() {
                cities = cities.child(
                    Button::new(("city", i))
                        .label(city.name)
                        .variant(if i == self.city {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Ghost
                        })
                        .on_click(cx.listener(move |pane, _, _, cx| {
                            pane.city = i;
                            pane.save();
                            cx.notify();
                        })),
                );
            }
            let mut methods = div().flex().flex_wrap().gap_1();
            for (i, method) in Method::ALL.iter().enumerate() {
                methods = methods.child(
                    Button::new(("method", i))
                        .label(method.label())
                        .variant(if i == self.method {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Ghost
                        })
                        .on_click(cx.listener(move |pane, _, _, cx| {
                            pane.method = i;
                            pane.save();
                            cx.notify();
                        })),
                );
            }
            list = list
                .child(div().text_size(px(12.0)).text_color(rgb(theme.muted)).child(
                    "Calculated on this computer from the sun — no API. A mosque may differ by a minute or two.",
                ))
                .child(cities)
                .child(methods)
                .child(
                    Button::new("asr-madhab")
                        .label(if self.hanafi { "Asr: Hanafi" } else { "Asr: Shafi'i" })
                        .variant(ButtonVariant::Ghost)
                        .on_click(cx.listener(|pane, _, _, cx| {
                            pane.hanafi = !pane.hanafi;
                            pane.save();
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("reminder")
                        .label(match self.reminder_min {
                            -1 => "Reminder: off".to_owned(),
                            0 => "Reminder: at time".to_owned(),
                            n => format!("Reminder: {n} min before"),
                        })
                        .variant(ButtonVariant::Ghost)
                        .on_click(cx.listener(|pane, _, _, cx| {
                            pane.reminder_min = match pane.reminder_min {
                                -1 => 0,
                                0 => 5,
                                5 => 10,
                                10 => 15,
                                _ => -1,
                            };
                            pane.save();
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("azan-ring")
                        .label(if self.azan_ring {
                            "Azan: ring"
                        } else {
                            "Azan: silent"
                        })
                        .variant(if self.azan_ring {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Ghost
                        })
                        .on_click(cx.listener(|pane, _, _, cx| {
                            pane.azan_ring = !pane.azan_ring;
                            if !pane.azan_ring {
                                pane.silence_azan();
                            }
                            pane.save();
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("azan-sound")
                        .label(match &self.azan_file {
                            Some(file) => format!(
                                "Azan sound: {}",
                                file.file_name()
                                    .map_or_else(
                                        || file.display().to_string(),
                                        |name| name.to_string_lossy().into_owned()
                                    )
                            ),
                            None => "Azan sound: built-in azan".to_owned(),
                        })
                        .variant(ButtonVariant::Ghost)
                        .on_click(cx.listener(|pane, _, _, cx| pane.choose_azan_file(cx))),
                );
            if self.azan_file.is_some() {
                list = list.child(
                    Button::new("azan-builtin")
                        .label("Use built-in azan")
                        .variant(ButtonVariant::Ghost)
                        .on_click(cx.listener(|pane, _, _, cx| {
                            pane.azan_file = None;
                            pane.save();
                            cx.notify();
                        })),
                );
            }
            list = list
                .child(
                    div()
                        .pt_2()
                        .text_size(px(12.0))
                        .text_color(rgb(theme.muted))
                        .child("Azkar at the top of the window, for five seconds:"),
                )
                .child(
                    Button::new("azkar-on")
                        .label(if self.azkar_on {
                            "Azkar: on"
                        } else {
                            "Azkar: off"
                        })
                        .variant(if self.azkar_on {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Ghost
                        })
                        .on_click(cx.listener(|pane, _, _, cx| {
                            pane.azkar_on = !pane.azkar_on;
                            if !pane.azkar_on {
                                pane.azkar_shown = None;
                            } else {
                                pane.azkar_next = pane
                                    .azkar_when
                                    .interval()
                                    .map(|beat| Instant::now() + beat);
                            }
                            pane.save();
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("azkar-when")
                        .label(format!("Azkar shows: {}", self.azkar_when.label()))
                        .variant(ButtonVariant::Ghost)
                        .on_click(cx.listener(|pane, _, _, cx| {
                            pane.azkar_when = pane.azkar_when.next();
                            pane.azkar_hour = None;
                            pane.azkar_next = pane
                                .azkar_when
                                .interval()
                                .map(|beat| Instant::now() + beat);
                            pane.save();
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("azkar-test")
                        .label("Show azkar now")
                        .variant(ButtonVariant::Ghost)
                        .on_click(cx.listener(|pane, _, _, cx| pane.show_azkar(cx))),
                );
            list = list.child(
                Button::new("azan-test")
                    .label(if self.azan_sounding() {
                        "Stop azan"
                    } else {
                        "Test azan"
                    })
                    .variant(ButtonVariant::Ghost)
                    .on_click(cx.listener(|pane, _, _, cx| {
                        if pane.azan_sounding() {
                            pane.silence_azan();
                        } else {
                            pane.ring_azan();
                            pane.show_test_azan_call();
                        }
                        cx.notify();
                    })),
            );
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .text_color(rgb(theme.text))
            .when(self.mode == ExtrasMode::Prayer, |d| {
                d.child(
                    div()
                        .px_5()
                        .pt_4()
                        .font_family(DISPLAY_FONT)
                        .text_size(px(24.0))
                        .font_weight(FontWeight::BOLD)
                        .child(title),
                )
            })
            .when(self.mode == ExtrasMode::Football, |d| d.pt_3())
            .child(list)
    }
}

/// The followed clubs' matches from a sweep's whole answer: each fixture
/// once (a derby between two followed clubs, or a fixture two leagues both
/// list, is one match), what is being played now first, then by kick-off.
fn followed(matches: &[Match], clubs: &[Club]) -> Vec<Match> {
    let mut kept: Vec<Match> = matches
        .iter()
        .filter(|m| {
            clubs
                .iter()
                .any(|club| club.id == m.home_id || club.id == m.away_id)
        })
        .cloned()
        .collect();
    kept.sort_by_key(|m| (!m.live, m.kickoff_ts));
    kept.dedup_by(|a, b| {
        a.home_id == b.home_id && a.away_id == b.away_id && a.kickoff_ts == b.kickoff_ts
    });
    kept
}

/// Whether `m` is a match one of `teams` plays in.
fn plays_for(m: &Match, teams: &[Club]) -> bool {
    teams
        .iter()
        .any(|team| team.id == m.home_id || team.id == m.away_id)
}

/// The goal announcement: score, minute and scorer when known.
fn goal_line(m: &Match) -> String {
    let mut line = format!("{} {} {}", m.home, m.score, m.away);
    if m.live && !m.status.is_empty() {
        line.push_str(&format!(" · {}", m.status));
    }
    if let Some(event) = m.events.last() {
        line.push_str(&format!(" · {event}"));
    }
    line
}

fn data_dir() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        return PathBuf::from(appdata).join("YAYAChats");
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".local/share/YAYAChats");
    }
    PathBuf::from(".")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a_match(home: (&str, &str), away: (&str, &str), live: bool, at: i64) -> Match {
        Match {
            id: format!("{}-{}-{at}", home.0, away.0),
            league: "Test".to_owned(),
            home: home.1.to_owned(),
            away: away.1.to_owned(),
            home_id: home.0.to_owned(),
            away_id: away.0.to_owned(),
            score: "0 - 0".to_owned(),
            status: String::new(),
            live,
            kickoff: String::new(),
            kickoff_ts: at,
            events: Vec::new(),
            home_logo: String::new(),
            away_logo: String::new(),
            league_logo: String::new(),
            country: String::new(),
        }
    }

    fn a_club(id: &str, name: &str) -> Club {
        Club {
            id: id.to_owned(),
            name: name.to_owned(),
        }
    }

    #[test]
    fn keeps_each_followed_fixture_once_and_live_first() {
        let clubs = [a_club("359", "Arsenal"), a_club("363", "Chelsea")];
        let matches = [
            // The same fixture, listed by two leagues.
            a_match(("359", "Arsenal"), ("363", "Chelsea"), false, 300),
            a_match(("359", "Arsenal"), ("363", "Chelsea"), false, 300),
            // A followed club away, being played now.
            a_match(("364", "Liverpool"), ("359", "Arsenal"), true, 100),
            // Neither side followed.
            a_match(("364", "Liverpool"), ("370", "Fulham"), true, 50),
        ];
        let kept = followed(&matches, &clubs);
        assert_eq!(kept.len(), 2);
        assert!(kept[0].live);
        assert_eq!(kept[0].home, "Liverpool");
        assert_eq!(kept[1].away, "Chelsea");
    }

    #[test]
    fn a_followed_team_matches_on_either_side() {
        let m = a_match(("359", "Arsenal"), ("363", "Chelsea"), false, 100);
        assert!(plays_for(&m, &[a_club("359", "Arsenal")]));
        assert!(plays_for(&m, &[a_club("363", "Chelsea")]));
        assert!(!plays_for(&m, &[a_club("364", "Liverpool")]));
        assert!(!plays_for(&m, &[]));
    }

    #[test]
    fn keeps_nothing_when_no_club_is_followed() {
        let matches = [a_match(("359", "Arsenal"), ("363", "Chelsea"), true, 100)];
        assert!(followed(&matches, &[]).is_empty());
    }
}

/// Sample rate the azan is decoded and played at.
const AZAN_RATE: u32 = 48_000;

/// The attached default azan recording (983,426 bytes), carried in the
/// binary so a fresh install rings a real azan with no download and no
/// file to pick. Existing users whose `azan_file` is empty get it as
/// their default too; a chosen custom file and the silent switch are
/// untouched.
const DEFAULT_AZAN: &[u8] = include_bytes!("../assets/azan.mp3");

/// The default azan's samples: the attached recording is written once
/// beside the settings (rewritten when its size differs, so an updated
/// recording replaces the old one) and decoded like any chosen file.
/// `None` only when the write or the decode fails, leaving the
/// generated melody as the last resort.
fn default_azan_samples() -> Option<Vec<f32>> {
    let path = data_dir().join("azan-default.mp3");
    let current = std::fs::metadata(&path).is_ok_and(|meta| {
        meta.len() == u64::try_from(DEFAULT_AZAN.len()).unwrap_or(u64::MAX)
    });
    if !current {
        std::fs::create_dir_all(data_dir()).ok()?;
        std::fs::write(&path, DEFAULT_AZAN).ok()?;
    }
    natizap_playback::sound_samples(&path, AZAN_RATE)
        .ok()
        .filter(|samples| !samples.is_empty())
}

/// The azan sounding now: `stop` silences it, `done` says it finished.
struct AzanPlaying {
    stop: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
}

/// Last-resort azan sound when neither a chosen file nor the attached
/// recording can be read: a short call-like melody (hijaz colour) drawn
/// from plain tones, so it needs no file and no download.
#[expect(
    clippy::cast_precision_loss,
    reason = "a few seconds of samples, far inside f32/f64 exact range"
)]
fn azan_melody() -> Vec<f32> {
    // (frequency Hz, seconds): a rising call phrase, held and falling.
    const NOTES: [(f32, f32); 9] = [
        (293.66, 0.7),
        (311.13, 0.7),
        (370.0, 1.1),
        (311.13, 0.7),
        (293.66, 1.4),
        (370.0, 0.7),
        (440.0, 1.1),
        (370.0, 0.7),
        (293.66, 1.8),
    ];
    let mut samples = Vec::new();
    for (freq, seconds) in NOTES {
        let count = (AZAN_RATE as f32 * seconds) as usize;
        for i in 0..count {
            let t = i as f32 / AZAN_RATE as f32;
            let fade = (t / 0.08).min(1.0) * ((seconds - t) / 0.15).clamp(0.0, 1.0);
            let tone = (std::f32::consts::TAU * freq * t).sin()
                + 0.35 * (std::f32::consts::TAU * freq * 2.0 * t).sin();
            samples.push(tone * 0.32 * fade);
        }
        samples.resize(samples.len() + AZAN_RATE as usize / 8, 0.0);
    }
    samples
}
