//! Football fixtures and live events from public scoreboard
//! JSON: no key, no signup. ESPN serves the European leagues;
//! it has no Egyptian league (checked its league list), so the
//! Egyptian Premier League comes from FotMob's public JSON
//! (league 519). Both are unofficial and can change or block
//! without notice, so they sit behind this one module:
//! swapping provider later touches only here.

#[derive(Debug, Clone)]
pub(crate) struct Match {
    /// Provider event id, for following one match's goals.
    pub(crate) id: String,
    pub(crate) league: String,
    pub(crate) home: String,
    pub(crate) away: String,
    /// ESPN's own team ids: the same id in every competition, so a club
    /// followed in one league is the same club in another.
    pub(crate) home_id: String,
    pub(crate) away_id: String,
    pub(crate) score: String,
    pub(crate) status: String,
    /// Kickoff in the user's local time, e.g. "Sat 20 Dec · 17:30".
    /// ESPN sends it as UTC in the event `date`; empty if absent.
    pub(crate) kickoff: String,
    pub(crate) kickoff_ts: i64,
    pub(crate) live: bool,
    pub(crate) events: Vec<String>,
}

pub(crate) const LEAGUES: [(&str, &str); 7] = [
    ("eng.1", "Premier League"),
    ("esp.1", "La Liga"),
    ("ita.1", "Serie A"),
    ("ger.1", "Bundesliga"),
    ("fra.1", "Ligue 1"),
    ("uefa.champions", "Champions League"),
    ("fotmob:519", "Egyptian Premier League"),
];

/// Which provider a league code reads from, for the note
/// under the league tabs.
pub(crate) fn source(league: &str) -> &'static str {
    if league.starts_with("fotmob:") {
        "FotMob, unofficial"
    } else {
        "ESPN, unofficial"
    }
}

pub(crate) fn fetch(league: &str) -> Result<Vec<Match>, String> {
    if let Some(id) = league.strip_prefix("fotmob:") {
        let url = format!("https://www.fotmob.com/api/data/leagues?id={id}");
        return parse_fotmob(&get_text(&url)?);
    }
    let url = format!("https://site.api.espn.com/apis/site/v2/sports/soccer/{league}/scoreboard");
    parse(&get_text(&url)?)
}

fn get_text(url: &str) -> Result<String, String> {
    ureq::get(url)
        .header(
            "User-Agent",
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) YAYAChats",
        )
        .header("Accept", "application/json")
        .config()
        .timeout_global(Some(std::time::Duration::from_secs(20)))
        .build()
        .call()
        .map_err(|e| e.to_string())?
        .body_mut()
        .with_config()
        .limit(8 * 1024 * 1024)
        .read_to_string()
        .map_err(|e| e.to_string())
}

/// FotMob's league page carries the whole season under
/// `fixtures.allMatches`; only live, the last three days and
/// the next fourteen are shown, like a scoreboard.
fn parse_fotmob(text: &str) -> Result<Vec<Match>, String> {
    let value: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let league = value["details"]["name"]
        .as_str()
        .unwrap_or("Egyptian Premier League")
        .to_owned();
    let now = chrono::Utc::now().timestamp();
    let mut matches = Vec::new();
    for event in value["fixtures"]["allMatches"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let status = &event["status"];
        let started = status["started"].as_bool().unwrap_or(false);
        let finished = status["finished"].as_bool().unwrap_or(false);
        let live = started && !finished;
        let (kickoff, kickoff_ts) = match event["timeTS"].as_i64() {
            // FotMob sends milliseconds.
            Some(ms) => kickoff_at(ms / 1000),
            None => kickoff(status["utcTime"].as_str().unwrap_or("")),
        };
        if !live && !(now - 3 * 86_400..=now + 14 * 86_400).contains(&kickoff_ts) {
            continue;
        }
        let side = |key: &str| {
            let team = &event[key];
            (
                team["name"].as_str().unwrap_or("?").to_owned(),
                team["score"]
                    .as_i64()
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| "-".into()),
                team["id"]
                    .as_i64()
                    .map(|id| format!("fotmob:{id}"))
                    .unwrap_or_default(),
            )
        };
        let (home, away) = (side("home"), side("away"));
        matches.push(Match {
            id: event["id"]
                .as_i64()
                .map(|id| format!("fotmob:{id}"))
                .unwrap_or_default(),
            league: league.clone(),
            home: home.0,
            away: away.0,
            home_id: home.2,
            away_id: away.2,
            score: format!("{} - {}", home.1, away.1),
            status: if live {
                status["liveTime"]["short"]
                    .as_str()
                    .unwrap_or("Live")
                    .to_owned()
            } else if finished {
                "FT".into()
            } else {
                "Scheduled".into()
            },
            kickoff,
            kickoff_ts,
            live,
            events: Vec::new(),
        });
    }
    matches.sort_by_key(|m| (!m.live, m.kickoff_ts));
    matches.truncate(30);
    Ok(matches)
}

pub(crate) fn parse(text: &str) -> Result<Vec<Match>, String> {
    let value: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let league = value["leagues"][0]["name"]
        .as_str()
        .unwrap_or("Football")
        .to_owned();
    let mut matches = Vec::new();
    for event in value["events"].as_array().into_iter().flatten() {
        let comp = &event["competitions"][0];
        let side = |i: usize| {
            let c = &comp["competitors"][i];
            (
                c["team"]["shortDisplayName"]
                    .as_str()
                    .unwrap_or("?")
                    .to_owned(),
                c["score"].as_str().unwrap_or("-").to_owned(),
                c["homeAway"].as_str() == Some("home"),
                c["team"]["id"].as_str().unwrap_or("").to_owned(),
            )
        };
        let (a, b) = (side(0), side(1));
        let (home, away) = if a.2 { (a, b) } else { (b, a) };
        let status = event["status"]["type"]["shortDetail"]
            .as_str()
            .unwrap_or("")
            .to_owned();
        let live = event["status"]["type"]["state"].as_str() == Some("in");
        let (kickoff, kickoff_ts) = kickoff(event["date"].as_str().unwrap_or(""));
        let events = comp["details"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|d| {
                let clock = d["clock"]["displayValue"].as_str().unwrap_or("");
                let who = d["athletesInvolved"][0]["shortName"].as_str().unwrap_or("");
                let kind = d["type"]["text"].as_str().unwrap_or("");
                (!kind.is_empty()).then(|| format!("{clock} {kind} {who}").trim().to_owned())
            })
            .collect();
        matches.push(Match {
            id: event["id"].as_str().unwrap_or("").to_owned(),
            league: league.clone(),
            home: home.0,
            away: away.0,
            home_id: home.3,
            away_id: away.3,
            score: format!("{} - {}", home.1, away.1),
            status,
            kickoff,
            kickoff_ts,
            live,
            events,
        });
    }
    matches.sort_by_key(|m| (!m.live, m.kickoff_ts));
    Ok(matches)
}

/// ESPN kickoff is UTC ISO 8601, with or without seconds
/// ("2026-12-20T15:30Z"). Shown in local time so a scheduled
/// match says when, not only "Scheduled".
fn kickoff(date: &str) -> (String, i64) {
    let parsed = chrono::DateTime::parse_from_rfc3339(date)
        .map(|d| d.with_timezone(&chrono::Utc))
        .or_else(|_| {
            chrono::NaiveDateTime::parse_from_str(date, "%Y-%m-%dT%H:%MZ").map(|d| d.and_utc())
        });
    match parsed {
        Ok(utc) => kickoff_at(utc.timestamp()),
        Err(_) => (String::new(), i64::MAX),
    }
}

fn kickoff_at(ts: i64) -> (String, i64) {
    match chrono::DateTime::from_timestamp(ts, 0) {
        Some(utc) => (
            utc.with_timezone(&chrono::Local)
                .format("%a %d %b · %H:%M")
                .to_string(),
            ts,
        ),
        None => (String::new(), i64::MAX),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses_a_live_match() {
        let json = r#"{"leagues":[{"name":"Premier League"}],"events":[{"date":"2026-12-17T15:00:00Z","status":{"type":{"state":"in","shortDetail":"67'"}},"competitions":[{"competitors":[{"homeAway":"home","score":"2","team":{"id":"359","shortDisplayName":"Arsenal"}},{"homeAway":"away","score":"1","team":{"id":"363","shortDisplayName":"Chelsea"}}],"details":[{"clock":{"displayValue":"12'"},"type":{"text":"Goal"},"athletesInvolved":[{"shortName":"Saka"}]}]}]}]}"#;
        let matches = super::parse(json).unwrap();
        assert_eq!(matches[0].home, "Arsenal");
        assert_eq!(matches[0].score, "2 - 1");
        assert!(matches[0].live);
        assert_eq!(matches[0].home_id, "359");
        assert_eq!(matches[0].away_id, "363");
        assert_eq!(matches[0].events[0], "12' Goal Saka");
        assert!(!matches[0].kickoff.is_empty());
    }

    #[test]
    fn scheduled_match_keeps_its_kickoff() {
        let json = r#"{"leagues":[{"name":"Premier League"}],"events":[{"date":"2026-12-20T15:30Z","status":{"type":{"state":"pre","shortDetail":"Scheduled"}},"competitions":[{"competitors":[{"homeAway":"home","score":"0","team":{"shortDisplayName":"Brentford"}},{"homeAway":"away","score":"0","team":{"shortDisplayName":"Newcastle"}}]}]}]}"#;
        let matches = super::parse(json).unwrap();
        assert!(!matches[0].kickoff.is_empty());
        assert!(matches[0].kickoff.contains("20 Dec"));
    }

    #[test]
    fn parses_an_egyptian_match_from_fotmob() {
        let soon_ms = (chrono::Utc::now().timestamp() + 86_400) * 1000;
        let json = format!(
            r#"{{"details":{{"name":"Premier League"}},"fixtures":{{"allMatches":[{{"timeTS":{soon_ms},"home":{{"name":"Al Ahly"}},"away":{{"name":"Zamalek"}},"status":{{"started":false,"finished":false}}}}]}}}}"#
        );
        let matches = super::parse_fotmob(&json).unwrap();
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].home, "Al Ahly");
        assert_eq!(matches[0].away, "Zamalek");
        assert_eq!(matches[0].status, "Scheduled");
        assert!(!matches[0].kickoff.is_empty());
    }
}
