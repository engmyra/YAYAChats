//! The Football and Prayer places. Each is hidden whole when
//! its remote switch is false, like recording: the rail button
//! goes, polling/reminders stop, and opening it does nothing.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use chrono::{Local, Timelike};
use gpui::prelude::*;
use gpui::{Context, Entity, FontWeight, PathPromptOptions, Window, div, px, rgb};
use natizap_notifications::Notifier;
use natizap_ui::theme::{ActiveTheme as _, DISPLAY_FONT};
use natizap_ui::{Button, ButtonVariant, TextInput, football_enabled, prayer_enabled};

use crate::football::{LEAGUES, Match, fetch, source};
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
    /// The user's own azan sound file; `None` is the built-in melody.
    azan_file: Option<PathBuf>,
    /// The azan playing now, so it can be stopped from the pane.
    azan_playing: Option<AzanPlaying>,
    reminded: Option<String>,
    banner: Option<String>,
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
        };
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
            "city={}\nmethod={}\nhanafi={}\nreminder={}\nmine={}\nazan={}\nazan_file={}\n",
            self.city,
            self.method,
            i32::from(self.hanafi),
            self.reminder_min,
            i32::from(self.mine),
            i32::from(self.azan_ring),
            self.azan_file
                .as_ref()
                .map_or(String::new(), |file| file.display().to_string())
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
        if self.mine {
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
                asks.push(cx.background_spawn(async move { fetch(league) }));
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
        cx.spawn(async move |this, cx| {
            let mut asks = Vec::new();
            for (league, _) in LEAGUES {
                asks.push(cx.background_spawn(async move { fetch(league) }));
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
    }

    /// Shows the followed clubs' matches from the last sweep, and says how
    /// the sweep went. Picking a club, or dropping one, only re-runs this.
    fn filter(&mut self) {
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
        if self.mine {
            self.sweep(cx);
            return;
        }
        let league = LEAGUES[self.league].0;
        cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async move { fetch(league) }).await;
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
                    }
                    Err(error) => pane.football_note = format!("Could not load: {error}"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Rings the azan: the user's sound file when one is chosen (a file
    /// that cannot be read falls back to the built-in melody), on a thread
    /// of its own so decoding never stalls the window. Stoppable from the
    /// pane while it plays.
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
        if !prayer_enabled() || self.reminder_min < 0 {
            return;
        }
        let now = Local::now();
        let minutes = f64::from(now.hour() * 60 + now.minute());
        let today = times(
            now.date_naive(),
            CITIES[self.city],
            Method::ALL[self.method],
            self.hanafi,
        );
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
            // The clubs row sits above the leagues: it is the one control
            // that changes what the whole list below means.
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
                Button::new("live-only")
                    .label(if self.live_only {
                        "Live only: on"
                    } else {
                        "Live only"
                    })
                    .variant(if self.live_only {
                        ButtonVariant::Primary
                    } else {
                        ButtonVariant::Ghost
                    })
                    .on_click(cx.listener(|pane, _, _, cx| {
                        pane.live_only = !pane.live_only;
                        pane.save();
                        cx.notify();
                    })),
            );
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
                            "Add club \u{25b4}"
                        } else {
                            "Add club \u{25be}"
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
                for (i, (_, label)) in LEAGUES.iter().enumerate() {
                    leagues = leagues.child(
                        Button::new(("league", i))
                            .label(*label)
                            .variant(if i == self.league {
                                ButtonVariant::Primary
                            } else {
                                ButtonVariant::Ghost
                            })
                            .on_click(cx.listener(move |pane, _, _, cx| {
                                pane.league = i;
                                pane.football_note = "Loading…".into();
                                pane.refresh(cx);
                            })),
                    );
                }
                list = list.child(leagues);
            }
            list = list.child(
                div()
                    .text_size(px(12.0))
                    .text_color(rgb(theme.muted))
                    .child(self.football_note.clone()),
            );
            let shown: Vec<usize> = self
                .matches
                .iter()
                .enumerate()
                .filter(|(_, m)| !self.live_only || m.live)
                .map(|(index, _)| index)
                .collect();
            if self.live_only && shown.is_empty() {
                list = list.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(rgb(theme.muted))
                        .child("Nothing is being played now."),
                );
            }
            for index in shown {
                let m = &self.matches[index];
                let following_match = self.followed.iter().any(|kept| kept.id == m.id);
                let ended = !m.live
                    && (m.status.starts_with("FT")
                        || m.status.contains("Full Time")
                        || m.status.contains("AET")
                        || m.status.contains("Pen"));
                let entry = Followed {
                    id: m.id.clone(),
                    league: LEAGUES
                        .iter()
                        .find(|(_, label)| *label == m.league)
                        .map_or(LEAGUES[self.league].0, |(id, _)| *id)
                        .to_owned(),
                    score: m.score.clone(),
                };
                let mut card = div()
                    .p_3()
                    .rounded_xl()
                    .border_1()
                    .border_color(rgb(if m.live {
                        theme.alert
                    } else if ended {
                        theme.line
                    } else {
                        theme.accent
                    }))
                    .bg(rgb(theme.raised))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(self.team_button(index, "home", &m.home, &m.home_id, cx))
                            .child(div().font_weight(FontWeight::BOLD).child(m.score.clone()))
                            .child(self.team_button(index, "away", &m.away, &m.away_id, cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .px_2()
                                    .py_1()
                                    .rounded_full()
                                    .bg(rgb(if m.live {
                                        theme.alert
                                    } else if ended {
                                        theme.muted
                                    } else {
                                        theme.accent
                                    }))
                                    .text_color(rgb(theme.accent_ink))
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight::BOLD)
                                    .child(if m.live {
                                        format!("\u{25cf} LIVE {}", m.status)
                                    } else if ended {
                                        "FT".to_owned()
                                    } else {
                                        "UPCOMING".to_owned()
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(rgb(theme.muted))
                                    .child(if m.live {
                                        m.league.clone()
                                    } else if m.kickoff.is_empty() {
                                        format!("{} \u{b7} {}", m.league, m.status)
                                    } else {
                                        format!("{} \u{b7} {}", m.league, m.kickoff)
                                    }),
                            ),
                    );
                for event in &m.events {
                    card = card.child(
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(if event.contains("Goal") {
                                theme.mint
                            } else if event.contains("Yellow") {
                                0xd9a400
                            } else if event.contains("Red") {
                                theme.alert
                            } else {
                                theme.text
                            }))
                            .child(event.clone()),
                    );
                }
                if !m.id.is_empty() && !ended {
                    card = card.child(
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
                    );
                }
                list = list.child(card);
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
                                pane.stop_azan();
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
                            None => "Azan sound: built-in".to_owned(),
                        })
                        .variant(ButtonVariant::Ghost)
                        .on_click(cx.listener(|pane, _, _, cx| pane.choose_azan_file(cx))),
                );
            if self.azan_file.is_some() {
                list = list.child(
                    Button::new("azan-builtin")
                        .label("Use built-in azan sound")
                        .variant(ButtonVariant::Ghost)
                        .on_click(cx.listener(|pane, _, _, cx| {
                            pane.azan_file = None;
                            pane.save();
                            cx.notify();
                        })),
                );
            }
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
                            pane.stop_azan();
                        } else {
                            pane.ring_azan();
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
            .child(
                div()
                    .px_5()
                    .pt_4()
                    .font_family(DISPLAY_FONT)
                    .text_size(px(24.0))
                    .font_weight(FontWeight::BOLD)
                    .child(title),
            )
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

/// The azan sounding now: `stop` silences it, `done` says it finished.
struct AzanPlaying {
    stop: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
}

/// The built-in azan sound: a short call-like melody (hijaz colour) drawn
/// from plain tones, so it needs no file and no download. A user who wants
/// a recorded azan picks their own file instead.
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
