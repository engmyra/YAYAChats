//! Football fixtures and live events from ESPN's public
//! scoreboard JSON: no key, no signup. It is unofficial and
//! can change or block without notice, so it sits behind this
//! one module: swapping provider later touches only here.

#[derive(Debug, Clone)]
pub(crate) struct Match {
    pub(crate) league: String,
    pub(crate) home: String,
    pub(crate) away: String,
    pub(crate) score: String,
    pub(crate) status: String,
    pub(crate) live: bool,
    pub(crate) events: Vec<String>,
}

pub(crate) const LEAGUES: [(&str, &str); 6] = [
    ("eng.1", "Premier League"),
    ("esp.1", "La Liga"),
    ("ita.1", "Serie A"),
    ("ger.1", "Bundesliga"),
    ("fra.1", "Ligue 1"),
    ("uefa.champions", "Champions League"),
];

pub(crate) fn fetch(league: &str) -> Result<Vec<Match>, String> {
    let url = format!("https://site.api.espn.com/apis/site/v2/sports/soccer/{league}/scoreboard");
    let text = ureq::get(&url)
        .header("User-Agent", "YAYAChats")
        .config()
        .timeout_global(Some(std::time::Duration::from_secs(20)))
        .build()
        .call()
        .map_err(|e| e.to_string())?
        .body_mut()
        .with_config()
        .limit(4 * 1024 * 1024)
        .read_to_string()
        .map_err(|e| e.to_string())?;
    parse(&text)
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
            )
        };
        let (a, b) = (side(0), side(1));
        let (home, away) = if a.2 { (a, b) } else { (b, a) };
        let status = event["status"]["type"]["shortDetail"]
            .as_str()
            .unwrap_or("")
            .to_owned();
        let live = event["status"]["type"]["state"].as_str() == Some("in");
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
            league: league.clone(),
            home: home.0,
            away: away.0,
            score: format!("{} - {}", home.1, away.1),
            status,
            live,
            events,
        });
    }
    matches.sort_by_key(|m| !m.live);
    Ok(matches)
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses_a_live_match() {
        let json = r#"{"leagues":[{"name":"Premier League"}],"events":[{"status":{"type":{"state":"in","shortDetail":"67'"}},"competitions":[{"competitors":[{"homeAway":"home","score":"2","team":{"shortDisplayName":"Arsenal"}},{"homeAway":"away","score":"1","team":{"shortDisplayName":"Chelsea"}}],"details":[{"clock":{"displayValue":"12'"},"type":{"text":"Goal"},"athletesInvolved":[{"shortName":"Saka"}]}]}]}]}"#;
        let matches = super::parse(json).unwrap();
        assert_eq!(matches[0].home, "Arsenal");
        assert_eq!(matches[0].score, "2 - 1");
        assert!(matches[0].live);
        assert_eq!(matches[0].events[0], "12' Goal Saka");
    }
}
