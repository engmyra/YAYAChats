//! The Football and Prayer places. Each is hidden whole when
//! its remote switch is false, like recording: the rail button
//! goes, polling/reminders stop, and opening it does nothing.

use std::path::PathBuf;
use std::time::Duration;

use chrono::{Local, Timelike};
use gpui::prelude::*;
use gpui::{Context, FontWeight, Window, div, px, rgb};
use natizap_ui::theme::{ActiveTheme as _, DISPLAY_FONT};
use natizap_ui::{Button, ButtonVariant, football_enabled, prayer_enabled};

use crate::football::{LEAGUES, Match, fetch, source};
use crate::prayer::{CITIES, Method, NAMES, hhmm, times};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtrasMode {
    Football,
    Prayer,
}

pub struct ExtrasPane {
    mode: ExtrasMode,
    conf: PathBuf,
    league: usize,
    matches: Vec<Match>,
    football_note: String,
    city: usize,
    method: usize,
    hanafi: bool,
    reminder_min: i64,
    reminded: Option<String>,
    banner: Option<String>,
}

impl ExtrasPane {
    pub fn new(mode: ExtrasMode, cx: &mut Context<Self>) -> Self {
        let conf = data_dir().join("extras.conf");
        let saved = std::fs::read_to_string(&conf).unwrap_or_default();
        let get = |key: &str| {
            saved
                .lines()
                .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
                .map(str::to_owned)
        };
        let mut pane = Self {
            mode,
            conf,
            league: 0,
            matches: Vec::new(),
            football_note: "Loading…".into(),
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
            reminded: None,
            banner: None,
        };
        if mode == ExtrasMode::Football {
            pane.refresh(cx);
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_spawn(async {
                        std::thread::sleep(Duration::from_secs(60));
                    })
                    .await;
                    if this.update(cx, |pane, cx| pane.refresh(cx)).is_err() {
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
        let text = format!(
            "city={}\nmethod={}\nhanafi={}\nreminder={}\n",
            self.city,
            self.method,
            i32::from(self.hanafi),
            self.reminder_min
        );
        let _ = std::fs::write(&self.conf, text);
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if !football_enabled() {
            self.matches.clear();
            self.football_note = "Football is disabled by the administrator.".into();
            cx.notify();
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
                        pane.matches = matches;
                    }
                    Err(error) => pane.football_note = format!("Could not load: {error}"),
                }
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
                cx.notify();
            }
        }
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
            list = list.child(leagues).child(
                div()
                    .text_size(px(12.0))
                    .text_color(rgb(theme.muted))
                    .child(self.football_note.clone()),
            );
            for m in &self.matches {
                let mut card = div()
                    .p_3()
                    .rounded_lg()
                    .bg(rgb(theme.raised))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .child(format!("{}  {}  {}", m.home, m.score, m.away)),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(if m.live { theme.accent } else { theme.muted }))
                            .child(if m.live {
                                format!("● LIVE {}", m.status)
                            } else if m.kickoff.is_empty() {
                                m.status.clone()
                            } else if m.status.is_empty() || m.status == "Scheduled" {
                                m.kickoff.clone()
                            } else {
                                format!("{} · {}", m.status, m.kickoff)
                            }),
                    );
                for event in &m.events {
                    card = card.child(div().text_size(px(12.5)).child(event.clone()));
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

fn data_dir() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        return PathBuf::from(appdata).join("YAYAChats");
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".local/share/YAYAChats");
    }
    PathBuf::from(".")
}
