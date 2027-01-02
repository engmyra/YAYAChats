//! Built-in Fuel report (fix512): a fuel group's messages read
//! into the same Excel the standalone fuel tool writes --
//! requests matched to manager approvals and station replies
//! (Puma amount-only, Meru/Karan litres, Oasis/Cash confirmed),
//! duplicates counted once, confirmed litres from the station
//! template first, cost confirmed or estimated at the shared
//! K34.45/L on the Price Assumptions sheet. Original messages
//! are primary: nothing is invented, approval litres are never
//! assumed where the template states its own, and multiple
//! authorizations are flagged, never double-counted.

use std::collections::HashSet;
use std::io::Write as _;

use chrono::{DateTime, Local};

/// One message of a fuel group, as the export lines carry it.
/// Fix524: `group` names its fuel group, so one page can
/// follow several groups and filter check-all / from-all.
#[derive(Clone)]
pub(crate) struct FuelMessage {
    pub group: String,
    pub sent_at: i64,
    pub sender: String,
    pub text: String,
}

#[derive(Debug, Clone)]
struct Auth {
    station: &'static str,
    at: i64,
    vehicle: String,
    amount: Option<f64>,
    litres: Option<f64>,
    price: Option<f64>,
    text: String,
    confirm: bool,
}

#[derive(Debug, Clone)]
struct Approval {
    at: i64,
    litres: Option<f64>,
    cash: bool,
    text: String,
    sender: String,
}

#[derive(Debug, Clone, Default)]
struct Row {
    group: String,
    orphan: bool,
    at: i64,
    date: String,
    time: String,
    sender: String,
    vehicle: String,
    driver: String,
    project: String,
    req_station: String,
    region: String,
    last_m: Option<f64>,
    new_m: Option<f64>,
    last_f: Option<f64>,
    req_f: Option<f64>,
    confirmed: Option<f64>,
    confirmed_source: String,
    approval: Option<Approval>,
    auths: Vec<Auth>,
    notes: Vec<String>,
    count: i64,
}

const HEADERS: [&str; 29] = [
    "Date", "Vehicle", "Driver", "Last Mileage", "New Mileage", "Last Fuel (L)",
    "Requested Fuel (L)", "Confirmed Fuel (L)", "Requested Station",
    "Confirmed Station", "Cost ZMW", "Amount Type",
    "Voucher Number (full message)", "Project", "Distance KM",
    "Estimated KM/L", "Estimated L/100KM", "Status / Notes", "Request Time",
    "WhatsApp Sender", "Region / Location", "Approval Time", "Approver",
    "Approval Message (full message)", "Confirmed K/L", "Request Count",
    "Last L (with distance)", "Status", "Duplicate Reason",
];

fn clean(text: &str) -> String {
    text.replace("\\n", "\n")
        .replace(['\u{2068}', '\u{2069}'], "")
}

fn lower(text: &str) -> String {
    text.to_lowercase()
}

/// The number written after `label` (any case), skipping
/// separators and an optional Diesel/Petrol word.
fn number_after(text: &str, labels: &[&str]) -> Option<f64> {
    let hay = lower(text);
    for label in labels {
        let mut from = 0;
        while let Some(at) = hay[from..].find(label) {
            let rest = &text[from + at + label.len()..];
            let rest = rest.trim_start_matches([' ', '\t', ':', '*']);
            let rest = ["diesel", "petrol"]
                .iter()
                .find_map(|word| {
                    rest.get(..word.len())
                        .filter(|head| head.eq_ignore_ascii_case(word))
                        .map(|_| rest[word.len()..].trim_start_matches([' ', '\t', ':']))
                })
                .unwrap_or(rest);
            if let Some(value) = leading_number(rest) {
                return Some(value);
            }
            from += at + label.len();
        }
    }
    None
}

fn leading_number(text: &str) -> Option<f64> {
    let mut end = 0;
    for (index, ch) in text.char_indices() {
        if ch.is_ascii_digit() || ch == ',' || ch == '.' {
            end = index + ch.len_utf8();
        } else {
            break;
        }
    }
    if end == 0 {
        return None;
    }
    text[..end].replace(',', "").parse().ok()
}

/// The rest of the line after `label`, trimmed.
fn line_after(text: &str, labels: &[&str]) -> String {
    let hay = lower(text);
    for label in labels {
        if let Some(at) = hay.find(label) {
            let rest = &text[at + label.len()..];
            let line = rest.lines().next().unwrap_or("");
            let line = line.trim_start_matches([' ', '\t', ':', '*', '⛽']).trim();
            if !line.is_empty() {
                return line.to_owned();
            }
        }
    }
    String::new()
}

/// A plate like `ABC 1234` / `ABC1234` in `text`, normalized.
fn plate_in(text: &str) -> Option<String> {
    let bytes: Vec<char> = text.chars().collect();
    for start in 0..bytes.len() {
        if !bytes[start].is_ascii_alphabetic() {
            continue;
        }
        if start > 0 && bytes[start - 1].is_ascii_alphanumeric() {
            continue;
        }
        for letters in [3_usize, 2] {
            let Some(word) = bytes.get(start..start + letters) else {
                continue;
            };
            if !word.iter().all(|c| c.is_ascii_alphabetic()) {
                continue;
            }
            let mut at = start + letters;
            if bytes.get(at) == Some(&' ') {
                at += 1;
            }
            let digits: String = bytes[at..]
                .iter()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if (3..=4).contains(&digits.len())
                && !bytes
                    .get(at + digits.len())
                    .is_some_and(|c| c.is_ascii_digit())
            {
                let word: String = word.iter().collect::<String>().to_uppercase();
                return Some(format!("{word} {digits}"));
            }
        }
    }
    None
}

/// Every decimal number in `text`, in order (Karan templates
/// end qty, unit price, total).
fn decimals(text: &str) -> Vec<f64> {
    let mut out = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_digit() {
            let start = i;
            while i < chars.len()
                && (chars[i].is_ascii_digit() || chars[i] == ',' || chars[i] == '.')
            {
                i += 1;
            }
            let token: String = chars[start..i].iter().collect();
            if token.contains('.')
                && let Ok(value) = token.trim_end_matches('.').replace(',', "").parse()
            {
                out.push(value);
            }
        } else {
            i += 1;
        }
    }
    out
}

fn stamp(at: i64) -> (String, String) {
    DateTime::from_timestamp(at, 0).map_or_else(
        || (String::new(), String::new()),
        |moment| {
            let local = moment.with_timezone(&Local);
            (
                local.format("%Y-%m-%d").to_string(),
                local.format("%H:%M").to_string(),
            )
        },
    )
}

fn parse_request(message: &FuelMessage, text: &str) -> Option<Row> {
    let hay = lower(text);
    if hay.contains("puma energy") || hay.contains("meru stations") {
        return None;
    }
    if hay.contains("karan") && !decimals(text).is_empty() && plate_in(text).is_some()
        && !hay.contains("plate")
    {
        return None;
    }
    let vehicle = {
        let labelled = line_after(text, &["plate number", "plate"]);
        plate_in(&labelled).or_else(|| {
            text.lines()
                .find(|line| plate_in(line.trim()).is_some() && line.trim().len() <= 9)
                .and_then(|line| plate_in(line.trim()))
        })?
    };
    if !["fuel", "request", "mileage", "milage", "litres", "ltrs"]
        .iter()
        .any(|word| hay.contains(word))
    {
        return None;
    }
    let req_f = number_after(text, &["new fuel", "new request", "new"]);
    let new_m = number_after(
        text,
        &[
            "new mileage",
            "new milage",
            "new-mileage",
            "current mileage",
            "present mileage",
            "mileage new",
        ],
    );
    if req_f.is_none() && new_m.is_none() {
        return None;
    }
    let (date, time) = stamp(message.sent_at);
    let mut project = line_after(text, &["project"]);
    if project.is_empty() && hay.contains("mtn project") {
        project = "MTN".to_owned();
    }
    Some(Row {
        at: message.sent_at,
        date,
        time,
        sender: message.sender.clone(),
        vehicle,
        driver: line_after(text, &["driver name", "driver"]),
        project,
        req_station: line_after(text, &["filling station", "fillingstation", "station"]),
        region: line_after(text, &["region"]),
        last_m: number_after(
            text,
            &[
                "old mileage",
                "old milage",
                "old-mileage",
                "last mileage",
                "last milage",
                "previous mileage",
                "prev mileage",
                "mileage old",
            ],
        ),
        new_m,
        last_f: number_after(
            text,
            &["old fuel", "last fuel", "previous fuel", "last request", "last"],
        ),
        req_f,
        count: 1,
        ..Row::default()
    })
}

enum Event {
    Auth(Auth),
    Approval(Approval),
}

fn parse_event(message: &FuelMessage, text: &str) -> Option<Event> {
    let hay = lower(text);
    let at = message.sent_at;
    if hay.contains("puma energy") {
        let vehicle = plate_in(&line_after(text, &["license plate"]))
            .or_else(|| plate_in(text))
            .unwrap_or_default();
        let amount = hay.find('k').and_then(|_| {
            // The first K<amount> in the template.
            let mut from = 0;
            while let Some(found) = hay[from..].find('k') {
                let rest = &text[from + found + 1..];
                if let Some(value) = leading_number(rest.trim_start()) {
                    return Some(value);
                }
                from += found + 1;
            }
            None
        });
        return Some(Event::Auth(Auth {
            station: "Puma",
            at,
            vehicle,
            amount,
            litres: None,
            price: None,
            text: text.to_owned(),
            confirm: false,
        }));
    }
    if hay.contains("meru stations") {
        return Some(Event::Auth(Auth {
            station: "Meru",
            at,
            vehicle: plate_in(&line_after(text, &["vehicle"]))
                .or_else(|| plate_in(text))
                .unwrap_or_default(),
            amount: None,
            litres: number_after(text, &["fuel for"]),
            price: None,
            text: text.to_owned(),
            confirm: false,
        }));
    }
    if hay.contains("karan") && !decimals(text).is_empty() {
        let nums = decimals(text);
        let (litres, price, amount) = if nums.len() >= 3 {
            (
                Some(nums[nums.len() - 3]),
                Some(nums[nums.len() - 2]),
                Some(nums[nums.len() - 1]),
            )
        } else {
            (None, None, None)
        };
        // The plate stands last in the template.
        let vehicle = {
            let mut found = String::new();
            for line in text.split(|c: char| c.is_whitespace()) {
                if let Some(plate) = plate_in(line) {
                    found = plate;
                }
            }
            if found.is_empty() {
                plate_in(text).unwrap_or_default()
            } else {
                found
            }
        };
        return Some(Event::Auth(Auth {
            station: "Karan",
            at,
            vehicle,
            amount,
            litres,
            price,
            text: text.to_owned(),
            confirm: false,
        }));
    }
    let trimmed = hay.trim_start();
    if trimmed.starts_with("approved") {
        return Some(Event::Approval(Approval {
            at,
            litres: number_after(text, &["approved"]),
            cash: hay.contains("cash"),
            text: text.trim().to_owned(),
            sender: message.sender.clone(),
        }));
    }
    if trimmed.starts_with("done") && hay.contains("cash") {
        return Some(Event::Auth(Auth {
            station: "Cash",
            at,
            vehicle: String::new(),
            amount: None,
            litres: number_after(text, &["done"]),
            price: None,
            text: text.trim().to_owned(),
            confirm: true,
        }));
    }
    if trimmed.starts_with("confirmed") {
        return Some(Event::Auth(Auth {
            station: "Oasis",
            at,
            vehicle: String::new(),
            amount: None,
            litres: number_after(text, &["confirmed"]),
            price: None,
            text: text.trim().to_owned(),
            confirm: true,
        }));
    }
    None
}

fn attach(
    rows: &mut Vec<Row>,
    pending: &mut Vec<Approval>,
    event: Auth,
    cash_context: &mut Vec<Option<usize>>,
) {
    const DAY: i64 = 86_400;
    let mut candidates: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| {
            row.at <= event.at
                && event.at - row.at <= 4 * DAY
                && (!row.orphan
                    || (row.approval.is_some() && event.at - row.at <= 2 * DAY))
                && (event.confirm || row.vehicle == event.vehicle)
                && !row.auths.iter().any(|auth| auth.station == event.station)
                && (row.auths.is_empty() || event.at - row.at <= 36 * 3600)
        })
        .map(|(index, _)| index)
        .collect();
    if event.confirm && event.station == "Cash" && !cash_context.is_empty() {
        while let Some(first) = cash_context.first() {
            let spent = match first {
                None => true,
                Some(index) => {
                    rows[*index]
                        .auths
                        .iter()
                        .any(|auth| auth.station == "Cash")
                        || event.at - rows[*index].at > 4 * DAY
                }
            };
            if spent {
                cash_context.remove(0);
            } else {
                break;
            }
        }
        if let Some(Some(index)) = cash_context.first().copied() {
            candidates = vec![index];
            cash_context.remove(0);
        }
    }
    // No authorization yet first, then the latest request.
    candidates.sort_by(|a, b| {
        rows[*a]
            .auths
            .is_empty()
            .cmp(&rows[*b].auths.is_empty())
            .reverse()
            .then(rows[*b].at.cmp(&rows[*a].at))
    });
    let index = if let Some(index) = candidates.first().copied() {
        index
    } else {
        let (date, time) = stamp(event.at);
        rows.push(Row {
            orphan: true,
            at: event.at,
            date,
            time,
            vehicle: event.vehicle.clone(),
            notes: vec!["Unmatched station authorization: no request in export".to_owned()],
            count: 0,
            ..Row::default()
        });
        rows.len() - 1
    };
    let orphan = rows[index].orphan;
    if rows[index].approval.is_none() {
        let row_at = rows[index].at;
        let best = pending
            .iter()
            .rposition(|approval| {
                approval.at <= event.at && (orphan || approval.at >= row_at - 3600)
            });
        if let Some(best) = best {
            rows[index].approval = Some(pending.remove(best));
            if orphan {
                rows[index].notes =
                    vec!["Orphan approval: no matching request in export".to_owned()];
            }
        }
    }
    // Confirmed litres: the station template first; Puma
    // states amount only, so approval litres stand there.
    let row = &mut rows[index];
    if event.litres.is_some()
        && (row.confirmed.is_none() || row.confirmed_source == "Manager approval")
    {
        row.confirmed = event.litres;
        row.confirmed_source = if event.confirm {
            format!("{} confirmation", event.station)
        } else {
            format!("{} reply template", event.station)
        };
    } else if row.confirmed.is_none()
        && let Some(approval) = &row.approval
        && approval.litres.is_some()
    {
        row.confirmed = approval.litres;
        row.confirmed_source =
            "Manager approval (reply template states no litres)".to_owned();
    }
    row.auths.push(event);
}

fn build_rows(messages: &[FuelMessage]) -> Vec<Row> {
    // Fix524: match requests/approvals/replies inside their
    // own group only; several groups share one page safely.
    let mut groups: Vec<&str> = Vec::new();
    for message in messages {
        if !groups.contains(&message.group.as_str()) {
            groups.push(&message.group);
        }
    }
    if groups.len() > 1 {
        let mut all = Vec::new();
        for group in groups {
            let mine: Vec<FuelMessage> = messages
                .iter()
                .filter(|message| message.group == group)
                .cloned()
                .collect();
            all.extend(build_rows(&mine));
        }
        all.sort_by_key(|row| row.at);
        demote_no_otp_copies(&mut all);
        return all;
    }
    let group = groups.first().copied().unwrap_or_default().to_owned();
    let mut rows = build_rows_one(messages);
    for row in &mut rows {
        row.group = group.clone();
    }
    rows
}

fn build_rows_one(messages: &[FuelMessage]) -> Vec<Row> {
    const DAY: i64 = 86_400;
    let mut rows: Vec<Row> = Vec::new();
    let mut pending: Vec<Approval> = Vec::new();
    let mut cash_context: Vec<Option<usize>> = Vec::new();
    for message in messages {
        let text = clean(&message.text);
        if text.trim().is_empty() {
            continue;
        }
        match parse_event(message, &text) {
            Some(Event::Approval(approval)) => {
                pending.push(approval);
                continue;
            }
            Some(Event::Auth(event)) => {
                attach(&mut rows, &mut pending, event, &mut cash_context);
                continue;
            }
            None => {}
        }
        let hay = lower(&text);
        let cash = hay.contains("support with cash")
            || hay.contains("kindly support cash")
            || hay.contains("support cash");
        if let Some(row) = parse_request(message, &text) {
            rows.push(row);
            if cash {
                cash_context.push(Some(rows.len() - 1));
            }
        } else if cash {
            let mine = rows
                .iter()
                .rposition(|row| row.sender == message.sender)
                .or_else(|| rows.len().checked_sub(1));
            cash_context.push(mine);
        }
    }
    // Approvals no station reply consumed: first open request.
    for approval in pending {
        if let Some(row) = rows.iter_mut().find(|row| {
            row.approval.is_none()
                && row.auths.is_empty()
                && row.at <= approval.at
                && approval.at <= row.at + 3 * DAY
        }) {
            if approval.litres.is_some() && row.confirmed.is_none() {
                row.confirmed = approval.litres;
                row.confirmed_source = "Manager approval".to_owned();
            }
            if approval.cash {
                row.auths.push(Auth {
                    station: "Cash",
                    at: approval.at,
                    vehicle: String::new(),
                    amount: None,
                    litres: approval.litres,
                    price: None,
                    text: "Approved as cash; payment confirmation not stated".to_owned(),
                    confirm: true,
                });
            }
            row.approval = Some(approval);
        }
    }
    mark_duplicates(&mut rows);
    rows
}

fn mark_duplicates(rows: &mut [Row]) {
    const DAY: i64 = 86_400;
    // Fix529: one request sent more than once is one fuel event.
    // The copy that received the OTP / voucher is the confirmed
    // (Collected) one and the only counted copy; a copy with no
    // OTP is Duplicate even when it carries the approval, and
    // that approval moves to the OTP copy so approver and
    // approval litres stand on the confirmed row.
    let mut clusters: Vec<Vec<usize>> = Vec::new();
    for index in 0..rows.len() {
        if rows[index].orphan || rows[index].new_m.is_none() {
            continue;
        }
        let home = clusters.iter().position(|cluster| {
            cluster.iter().any(|member| {
                rows[*member].vehicle == rows[index].vehicle
                    && rows[*member].new_m == rows[index].new_m
                    && rows[*member].req_f == rows[index].req_f
                    && (rows[index].at - rows[*member].at).abs() < 2 * DAY
            })
        });
        match home {
            Some(home) => clusters[home].push(index),
            None => clusters.push(vec![index]),
        }
    }
    for cluster in clusters.iter().filter(|cluster| cluster.len() > 1) {
        // Winner: OTP/voucher first, then approval, then the
        // latest copy (the resend that was acted on).
        let winner = *cluster
            .iter()
            .max_by_key(|index| {
                (
                    !rows[**index].auths.is_empty(),
                    rows[**index].approval.is_some(),
                    rows[**index].confirmed.is_some(),
                    rows[**index].at,
                )
            })
            .unwrap();
        if rows[winner].approval.is_none()
            && let Some(donor) = cluster
                .iter()
                .copied()
                .find(|index| *index != winner && rows[*index].approval.is_some())
        {
            rows[winner].approval = rows[donor].approval.take();
            if rows[winner].confirmed.is_none()
                && let Some(litres) = rows[winner]
                    .approval
                    .as_ref()
                    .and_then(|approval| approval.litres)
            {
                rows[winner].confirmed = Some(litres);
                rows[winner].confirmed_source =
                    "Manager approval (reply template states no litres)".to_owned();
            }
        }
        let winner_time = format!("{} {}", rows[winner].date, rows[winner].time);
        let winner_otp = !rows[winner].auths.is_empty();
        rows[winner].count = 1;
        for index in cluster.iter().copied().filter(|index| *index != winner) {
            rows[index].count = 0;
            rows[index].notes.push(if winner_otp && rows[index].auths.is_empty() {
                format!(
                    "Duplicate request; no OTP on this copy, OTP counted on {winner_time} copy"
                )
            } else {
                format!("Duplicate request message; counted once on {winner_time} copy")
            });
        }
    }
    // Fix531: a station OTP/voucher whose request copy did not
    // parse/match stands as an orphan row created count=0, and
    // the request clusters above skip orphans -- so the OTP copy
    // itself showed Duplicate (BLA 7217: Puma K1,909 Confirmed
    // but Duplicate). An orphan authorization is real fuel:
    // cluster orphan copies of one vehicle/station, count the
    // OTP/amount copy once as Collected, mark the rest
    // Duplicate. If a counted request row already carries that
    // station authorization, the orphan stays Duplicate.
    let amount_of = |rows: &[Row], index: usize| {
        rows[index].auths.iter().find_map(|auth| auth.amount)
    };
    let mut orphan_clusters: Vec<Vec<usize>> = Vec::new();
    for index in 0..rows.len() {
        if !rows[index].orphan || rows[index].auths.is_empty() {
            continue;
        }
        let home = orphan_clusters.iter().position(|cluster| {
            cluster.iter().any(|member| {
                rows[*member].vehicle == rows[index].vehicle
                    && rows[*member].auths.iter().any(|auth| {
                        rows[index]
                            .auths
                            .iter()
                            .any(|other| other.station == auth.station)
                    })
                    && match (amount_of(rows, *member), amount_of(rows, index)) {
                        (Some(first), Some(second)) => {
                            first == second && (rows[index].at - rows[*member].at).abs() < 2 * DAY
                        }
                        _ => (rows[index].at - rows[*member].at).abs() < 6 * 3600,
                    }
            })
        });
        match home {
            Some(home) => orphan_clusters[home].push(index),
            None => orphan_clusters.push(vec![index]),
        }
    }
    for cluster in &orphan_clusters {
        let counted_request = rows.iter().position(|row| {
            !row.orphan
                && row.count != 0
                && row.vehicle == rows[cluster[0]].vehicle
                && row.auths.iter().any(|auth| {
                    cluster.iter().any(|index| {
                        rows[*index]
                            .auths
                            .iter()
                            .any(|other| other.station == auth.station)
                            && (rows[*index].at - row.at).abs() < 2 * DAY
                    })
                })
        });
        if let Some(request) = counted_request {
            let request_time = format!("{} {}", rows[request].date, rows[request].time);
            for index in cluster.iter().copied() {
                rows[index].count = 0;
                rows[index].notes.push(format!(
                    "Duplicate OTP/voucher copy; counted once on {request_time} request copy"
                ));
            }
            continue;
        }
        let winner = *cluster
            .iter()
            .max_by_key(|index| {
                (
                    amount_of(rows, **index).is_some(),
                    rows[**index].confirmed.is_some(),
                    rows[**index].approval.is_some(),
                    rows[**index].at,
                )
            })
            .unwrap();
        let winner_time = format!("{} {}", rows[winner].date, rows[winner].time);
        rows[winner].count = 1;
        rows[winner].notes.retain(|note| {
            !note.starts_with("Unmatched station authorization")
                && !note.starts_with("Orphan approval")
        });
        rows[winner].notes.push(
            "OTP/voucher copy counted as Collected; request copy not matched".to_owned(),
        );
        for index in cluster.iter().copied().filter(|index| *index != winner) {
            rows[index].count = 0;
            rows[index].notes.push(format!(
                "Duplicate OTP/voucher copy; OTP counted on {winner_time} copy"
            ));
        }
    }
    for index in 0..rows.len() {
        if rows[index].orphan || rows[index].count == 0 || !rows[index].auths.is_empty() {
            continue;
        }
        // Fix529: a corrected request supersedes only when the
        // corrected copy itself still counts; otherwise every
        // copy ended Duplicate and the OTP cost counted nowhere.
        let corrected = rows[index + 1..].iter().any(|later| {
            !later.orphan
                && later.count != 0
                && later.vehicle == rows[index].vehicle
                && later.date == rows[index].date
                && later.new_m == rows[index].new_m
                && later.req_f != rows[index].req_f
        });
        if corrected {
            rows[index].count = 0;
            rows[index].notes.push(
                "Corrected/superseded request; counted once on corrected request".to_owned(),
            );
        }
    }
    demote_no_otp_copies(rows);
}

/// Fix533: only the OTP copy is Collected. A counted copy with
/// a station auth but no amount and no confirmed litres (the
/// 10:26 BLA 7217 copy: Puma, Estimated, no OTP) must not stand
/// Collected beside the counted amount/OTP copy (10:29,
/// K1,909 Confirmed) for the same vehicle and station, even
/// when the copies landed in separate clusters or groups and
/// each elected its own winner. Demote the no-OTP copy to
/// Duplicate; a lone no-amount copy stays Collected.
fn demote_no_otp_copies(rows: &mut [Row]) {
    const DAY: i64 = 86_400;
    let amount_of = |row: &Row| row.auths.iter().find_map(|auth| auth.amount);
    for index in 0..rows.len() {
        if rows[index].count == 0
            || rows[index].auths.is_empty()
            || amount_of(&rows[index]).is_some()
            || rows[index].confirmed.is_some()
        {
            continue;
        }
        let otp = rows.iter().position(|row| {
            row.count != 0
                && row.vehicle == rows[index].vehicle
                && amount_of(row).is_some()
                && row.auths.iter().any(|auth| {
                    rows[index]
                        .auths
                        .iter()
                        .any(|other| other.station == auth.station)
                })
                && (rows[index].at - row.at).abs() < 2 * DAY
        });
        if let Some(otp) = otp {
            let otp_time = format!("{} {}", rows[otp].date, rows[otp].time);
            rows[index].count = 0;
            rows[index]
                .notes
                .retain(|note| !note.starts_with("OTP/voucher copy counted as Collected"));
            rows[index].notes.push(format!(
                "Duplicate request; no OTP on this copy, OTP counted on {otp_time} copy"
            ));
        }
    }
}

fn bad_mileage(row: &Row) -> bool {
    match (row.last_m, row.new_m) {
        (Some(last), Some(new)) => new < last || new - last > 10_000.0,
        _ => false,
    }
}

/// The confirmed station, recorded amount and full voucher
/// messages; notes completed on the row.
fn finalize(row: &mut Row) -> (String, Option<f64>, String) {
    let mut stations: Vec<&str> = Vec::new();
    let mut amount = None;
    let mut voucher = String::new();
    for auth in &row.auths {
        if !stations.contains(&auth.station) {
            stations.push(auth.station);
        }
        if amount.is_none() {
            amount = auth.amount;
        }
        if !auth.text.trim().is_empty() {
            if !voucher.is_empty() {
                voucher.push_str("\n---\n");
            }
            voucher.push_str(auth.text.trim());
        }
        row.notes.push(match auth.station {
            "Puma" => "Puma voucher issued".to_owned(),
            "Meru" => "Meru OTP authorization; not proof fuel dispensed".to_owned(),
            "Karan" => format!(
                "Karan authorization; unit price K{}/L",
                auth.price.map_or_else(|| "?".to_owned(), |p| p.to_string())
            ),
            "Oasis" => format!("Oasis confirmation: {}", auth.text),
            _ if auth.text.contains("Approved as cash") => auth.text.clone(),
            _ => format!("Cash confirmation: {}", auth.text),
        });
    }
    let station = match stations.len() {
        0 => "Unconfirmed".to_owned(),
        1 => stations[0].to_owned(),
        _ => {
            row.notes.push(
                "Multiple OTP Sent station authorizations; fuel/cost counted once, manual verification required"
                    .to_owned(),
            );
            row.notes
                .push(format!("Confirmed stations: {}", stations.join(" / ")));
            "Multiple OTP Sent".to_owned()
        }
    };
    if !row.orphan && row.auths.is_empty() && row.approval.is_none() {
        row.notes.push("No approval found in export".to_owned());
    }
    if row.approval.is_some() && row.confirmed.is_none() {
        row.notes
            .push("Approval litres not stated and no station litres matched".to_owned());
    }
    if row.req_f.is_some_and(|req| req > 200.0) {
        row.notes
            .push("Requested fuel unusually high; preserved as written".to_owned());
    }
    if bad_mileage(row) {
        row.notes.push(
            "MILEAGE ERROR: mileage difference invalid; consumption left blank".to_owned(),
        );
    }
    let mut seen = HashSet::new();
    row.notes.retain(|note| seen.insert(note.clone()));
    (station, amount, voucher)
}

// ---- XLSX writer -------------------------------------------------

#[derive(Default, Clone)]
struct Cell {
    text: String,
    num: Option<f64>,
    formula: String,
    style: usize,
}

impl Cell {
    fn text(value: impl Into<String>) -> Self {
        Self {
            text: value.into(),
            ..Self::default()
        }
    }
    fn num(value: Option<f64>) -> Self {
        Self {
            num: value,
            ..Self::default()
        }
    }
    fn formula(value: String) -> Self {
        Self {
            formula: value,
            ..Self::default()
        }
    }
}

#[derive(Default)]
struct Styler {
    fills: Vec<String>,
    xfs: Vec<String>,
    index: std::collections::HashMap<String, usize>,
}

impl Styler {
    fn new() -> Self {
        Self {
            fills: vec!["none".to_owned(), "gray125".to_owned()],
            ..Self::default()
        }
    }
    fn style(&mut self, fill: &str, font: usize, num_fmt: usize) -> usize {
        self.style_border(fill, font, num_fmt, 0)
    }
    fn style_border(&mut self, fill: &str, font: usize, num_fmt: usize, border: usize) -> usize {
        let key = format!("{fill}|{font}|{num_fmt}|{border}");
        if let Some(index) = self.index.get(&key) {
            return *index;
        }
        let fill_id = if fill.is_empty() {
            0
        } else if let Some(at) = self.fills.iter().position(|kept| kept == fill) {
            at
        } else {
            self.fills.push(fill.to_owned());
            self.fills.len() - 1
        };
        self.xfs.push(format!(
            "<xf numFmtId=\"{num_fmt}\" fontId=\"{font}\" fillId=\"{fill_id}\" borderId=\"{border}\" xfId=\"0\" applyBorder=\"1\" applyNumberFormat=\"{}\" applyFont=\"1\" applyFill=\"1\" applyAlignment=\"1\"><alignment wrapText=\"1\" vertical=\"center\"/></xf>",
            usize::from(num_fmt != 0)
        ));
        let index = self.xfs.len() - 1;
        self.index.insert(key, index);
        index
    }
    fn xml(&self) -> String {
        let mut out = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\
             <numFmts count=\"2\"><numFmt numFmtId=\"164\" formatCode=\"K#,##0.00\"/><numFmt numFmtId=\"165\" formatCode=\"#,##0\"/></numFmts>\
             <fonts count=\"3\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font><font><b/><color rgb=\"FFFFFFFF\"/><sz val=\"11\"/><name val=\"Calibri\"/></font><font><b/><color rgb=\"FF9B0000\"/><sz val=\"11\"/><name val=\"Calibri\"/></font></fonts>",
        );
        out.push_str(&format!("<fills count=\"{}\">", self.fills.len()));
        for fill in &self.fills {
            if fill == "none" || fill == "gray125" {
                out.push_str(&format!("<fill><patternFill patternType=\"{fill}\"/></fill>"));
            } else {
                out.push_str(&format!(
                    "<fill><patternFill patternType=\"solid\"><fgColor rgb=\"FF{fill}\"/><bgColor rgb=\"FF{fill}\"/></patternFill></fill>"
                ));
            }
        }
        out.push_str("</fills><borders count=\"2\"><border/><border><left style=\"medium\"><color rgb=\"FFD32F2F\"/></left></border></borders><cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs>");
        out.push_str(&format!("<cellXfs count=\"{}\">", self.xfs.len()));
        for xf in &self.xfs {
            out.push_str(xf);
        }
        out.push_str("</cellXfs><cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles></styleSheet>");
        out
    }
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn column_name(mut index: usize) -> String {
    let mut name = String::new();
    while index > 0 {
        index -= 1;
        name.insert(0, (b'A' + u8::try_from(index % 26).unwrap_or(0)) as char);
        index /= 26;
    }
    name
}

fn sheet_xml(rows: &[Vec<Cell>], widths: &[f64], freeze: &str) -> String {
    let columns = rows.first().map_or(0, Vec::len);
    let mut out = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\
         <sheetPr><pageSetUpPr fitToPage=\"1\"/></sheetPr><dimension ref=\"A1:{}{}\"/><sheetViews><sheetView workbookViewId=\"0\">",
        column_name(columns),
        rows.len()
    );
    if !freeze.is_empty() {
        let parts: Vec<&str> = freeze.split(',').collect();
        out.push_str(&format!(
            "<pane xSplit=\"{}\" ySplit=\"{}\" topLeftCell=\"{}\" activePane=\"bottomRight\" state=\"frozen\"/>",
            parts[0], parts[1], parts[2]
        ));
    }
    out.push_str("</sheetView></sheetViews>");
    if !widths.is_empty() {
        out.push_str("<cols>");
        for (index, width) in widths.iter().enumerate() {
            out.push_str(&format!(
                "<col min=\"{}\" max=\"{}\" width=\"{width:.1}\" customWidth=\"1\"/>",
                index + 1,
                index + 1
            ));
        }
        out.push_str("</cols>");
    }
    out.push_str("<sheetData>");
    for (row_index, row) in rows.iter().enumerate() {
        let number = row_index + 1;
        if row_index == 0 {
            out.push_str(&format!("<row r=\"{number}\" ht=\"36\" customHeight=\"1\">"));
        } else {
            out.push_str(&format!("<row r=\"{number}\">"));
        }
        for (column, cell) in row.iter().enumerate() {
            let at = format!("{}{number}", column_name(column + 1));
            if !cell.formula.is_empty() {
                out.push_str(&format!(
                    "<c r=\"{at}\" s=\"{}\"><f>{}</f></c>",
                    cell.style,
                    xml_escape(&cell.formula)
                ));
            } else if let Some(num) = cell.num {
                out.push_str(&format!("<c r=\"{at}\" s=\"{}\"><v>{num}</v></c>", cell.style));
            } else if !cell.text.is_empty() {
                out.push_str(&format!(
                    "<c r=\"{at}\" s=\"{}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>",
                    cell.style,
                    xml_escape(&cell.text)
                ));
            } else {
                out.push_str(&format!("<c r=\"{at}\" s=\"{}\"/>", cell.style));
            }
        }
        out.push_str("</row>");
    }
    out.push_str(&format!(
        "</sheetData><autoFilter ref=\"A1:{}{}\"/><pageSetup orientation=\"landscape\" fitToWidth=\"1\" fitToHeight=\"0\"/></worksheet>",
        column_name(columns),
        rows.len()
    ));
    out
}

fn status_color(status: &str) -> &'static str {
    match status {
        "Pending" => "FFE699",
        "Approved" => "BDD7EE",
        "Collected" => "C6EFCE",
        "Duplicate" => "FFC7CE",
        _ => "E7E7E7",
    }
}

fn station_color(station: &str) -> &'static str {
    match station {
        "Puma" => "DCEEFF",
        "Meru" => "DDF2D5",
        "Karan" => "E8DDF5",
        "Oasis" => "D5F0EE",
        "Cash" => "FFE5CC",
        "Multiple OTP Sent" => "F8D7DA",
        _ => "E7E7E7",
    }
}

/// The Fuel Consumption workbook: consumption, station and
/// vehicle summaries, price assumptions -- formulas live, so
/// the shared price stays editable.
pub(crate) fn fuel_xlsx(messages: &[FuelMessage]) -> std::io::Result<Vec<u8>> {
    let mut rows = build_rows(messages);
    let mut styler = Styler::new();
    let header = styler.style("17365D", 1, 0);
    let plain = styler.style("", 0, 0);
    let num_fmt = |column: usize| match column {
        10 => 164,
        3 | 4 | 14 => 165,
        5..=7 | 15 | 16 | 24 => 2,
        _ => 0,
    };
    let mut sheet1: Vec<Vec<Cell>> = vec![
        HEADERS
            .iter()
            .map(|name| Cell {
                text: (*name).to_owned(),
                style: header,
                ..Cell::default()
            })
            .collect(),
    ];
    for (index, row) in rows.iter_mut().enumerate() {
        let i = index + 2;
        let (station, amount, voucher) = finalize(row);
        let status = if row.count == 0 {
            "Duplicate"
        } else if !row.auths.is_empty() {
            "Collected"
        } else if row.approval.is_some() {
            "Approved"
        } else {
            "Pending"
        };
        let dup_reason = if row.count == 0 {
            row.notes
                .iter()
                .find(|n| n.contains("Duplicate") || n.contains("Corrected"))
                .cloned()
                .unwrap_or_else(|| "Duplicate; counted once".to_owned())
        } else {
            String::new()
        };
        // Duplicate rows: red tint + red bold text + red left
        // line (fix530), over the station tint.
        let fill = if row.count == 0 {
            "F8CBCC"
        } else {
            station_color(&station)
        };
        let font = if row.count == 0 {
            2
        } else {
            usize::from(bad_mileage(row)) * 2
        };
        let station_fill = station_color(&station);
        let (approval_time, approver, approval_text) = row.approval.as_ref().map_or_else(
            || (String::new(), String::new(), String::new()),
            |approval| {
                let (date, time) = stamp(approval.at);
                (
                    format!("{date} {time}"),
                    approval.sender.clone(),
                    approval.text.clone(),
                )
            },
        );
        let (cost, amount_type, confirmed_kl) = if let Some(amount) = amount {
            (
                Cell::num(Some(amount)),
                "Confirmed",
                Cell::formula(format!("IF(OR(H{i}=\"\",H{i}=0),\"\",{amount}/H{i})")),
            )
        } else if row.confirmed.is_some() {
            (
                Cell::formula(format!(
                    "IF(H{i}<>\"\",H{i}*'Price Assumptions'!$B$5,\"\")"
                )),
                "Estimated",
                Cell::default(),
            )
        } else {
            (
                Cell::formula(format!(
                    "IF(H{i}<>\"\",H{i}*'Price Assumptions'!$B$5,\"\")"
                )),
                "Missing",
                Cell::default(),
            )
        };
        let mut cells = vec![
            Cell::text(row.date.clone()),
            Cell::text(row.vehicle.clone()),
            Cell::text(row.driver.clone()),
            Cell::num(row.last_m),
            Cell::num(row.new_m),
            Cell::num(row.last_f),
            Cell::num(row.req_f),
            Cell::num(row.confirmed),
            Cell::text(row.req_station.clone()),
            Cell::text(station),
            cost,
            Cell::text(amount_type),
            Cell::text(voucher),
            Cell::text(row.project.clone()),
            Cell::formula(format!(
                "IF(OR(D{i}=\"\",E{i}=\"\",E{i}<D{i},E{i}-D{i}>10000),\"\",E{i}-D{i})"
            )),
            Cell::formula(format!("IF(OR(O{i}=\"\",F{i}=\"\",F{i}=0),\"\",O{i}/F{i})")),
            Cell::formula(format!(
                "IF(OR(O{i}=\"\",O{i}=0,F{i}=\"\"),\"\",F{i}/O{i}*100)"
            )),
            Cell::text(row.notes.join("; ")),
            Cell::text(row.time.clone()),
            Cell::text(row.sender.clone()),
            Cell::text(row.region.clone()),
            Cell::text(approval_time),
            Cell::text(approver),
            Cell::text(approval_text),
            confirmed_kl,
            Cell::num(Some(row.count as f64)),
            Cell::formula(format!("IF(O{i}<>\"\",F{i},\"\")")),
            Cell::text(status),
            Cell::text(dup_reason),
        ];
        for (column, cell) in cells.iter_mut().enumerate() {
            cell.style = styler.style(fill, font, num_fmt(column));
        }
        // Confirmed Station cell in its station colour, Status
        // cell in its status colour (fix516).
        cells[9].style = styler.style(station_fill, font, 0);
        cells[27].style = styler.style(status_color(status), font, 0);
        if row.count == 0 {
            cells[0].style = styler.style_border(fill, font, num_fmt(0), 1);
            cells[28].style = styler.style("FFC7CE", 2, 0);
        }
        sheet1.push(cells);
    }
    let last = rows.len() + 1;
    let head_row = |names: &[&str]| {
        names
            .iter()
            .map(|name| Cell {
                text: (*name).to_owned(),
                style: header,
                ..Cell::default()
            })
            .collect::<Vec<_>>()
    };
    let stations = [
        "Puma", "Meru", "Karan", "Oasis", "Cash", "Multiple OTP Sent", "Unconfirmed",
    ];
    let mut sheet2 = vec![head_row(&[
        "Station",
        "Request Count",
        "Requested Fuel (L)",
        "Confirmed Fuel (L)",
        "Cost ZMW",
    ])];
    for (index, station) in stations.iter().enumerate() {
        let r = index + 2;
        let mut cells = vec![
            Cell::text(*station),
            Cell::formula(format!(
                "SUMIFS('Fuel Consumption'!$Z$2:$Z${last},'Fuel Consumption'!$J$2:$J${last},$A{r})"
            )),
            Cell::formula(format!(
                "SUMIFS('Fuel Consumption'!$G$2:$G${last},'Fuel Consumption'!$J$2:$J${last},$A{r},'Fuel Consumption'!$Z$2:$Z${last},1)"
            )),
            Cell::formula(format!(
                "SUMIF('Fuel Consumption'!$J$2:$J${last},$A{r},'Fuel Consumption'!$H$2:$H${last})"
            )),
            Cell::formula(format!(
                "SUMIF('Fuel Consumption'!$J$2:$J${last},$A{r},'Fuel Consumption'!$K$2:$K${last})"
            )),
        ];
        cells[0].style = styler.style(station_color(station), 0, 0);
        for cell in &mut cells[1..4] {
            cell.style = styler.style("", 0, 2);
        }
        cells[4].style = styler.style("", 0, 164);
        sheet2.push(cells);
    }
    let mut total = vec![
        Cell::text("Total"),
        Cell::formula("SUM(B2:B8)".to_owned()),
        Cell::formula("SUM(C2:C8)".to_owned()),
        Cell::formula("SUM(D2:D8)".to_owned()),
        Cell::formula("SUM(E2:E8)".to_owned()),
    ];
    for cell in &mut total {
        cell.style = plain;
    }
    total[4].style = styler.style("", 0, 164);
    sheet2.push(total);

    let mut vehicles: Vec<String> = rows
        .iter()
        .map(|row| row.vehicle.clone())
        .filter(|vehicle| !vehicle.is_empty())
        .collect();
    vehicles.sort();
    vehicles.dedup();
    let mut sheet3 = vec![head_row(&[
        "Vehicle",
        "Request Count",
        "Total Distance KM",
        "Total Last Fuel (L)",
        "Total Confirmed Fuel (L)",
        "Total Cost ZMW",
        "Estimated KM/L",
    ])];
    for (index, vehicle) in vehicles.iter().enumerate() {
        let r = index + 2;
        let mut cells = vec![
            Cell::text(vehicle.clone()),
            Cell::formula(format!(
                "SUMIFS('Fuel Consumption'!$Z$2:$Z${last},'Fuel Consumption'!$B$2:$B${last},$A{r})"
            )),
            Cell::formula(format!(
                "SUMIFS('Fuel Consumption'!$O$2:$O${last},'Fuel Consumption'!$B$2:$B${last},$A{r},'Fuel Consumption'!$Z$2:$Z${last},1)"
            )),
            Cell::formula(format!(
                "SUMIFS('Fuel Consumption'!$AA$2:$AA${last},'Fuel Consumption'!$B$2:$B${last},$A{r},'Fuel Consumption'!$Z$2:$Z${last},1)"
            )),
            Cell::formula(format!(
                "SUMIF('Fuel Consumption'!$B$2:$B${last},$A{r},'Fuel Consumption'!$H$2:$H${last})"
            )),
            Cell::formula(format!(
                "SUMIF('Fuel Consumption'!$B$2:$B${last},$A{r},'Fuel Consumption'!$K$2:$K${last})"
            )),
            Cell::formula(format!(
                "IF(OR(C{r}=\"\",D{r}=\"\",D{r}=0),\"\",C{r}/D{r})"
            )),
        ];
        cells[0].style = plain;
        for cell in &mut cells[1..5] {
            cell.style = styler.style("", 0, 2);
        }
        cells[5].style = styler.style("", 0, 164);
        cells[6].style = styler.style("", 0, 2);
        sheet3.push(cells);
    }
    let t = vehicles.len() + 2;
    let mut total = vec![
        Cell::text("Total"),
        Cell::formula(format!("SUM(B2:B{})", t - 1)),
        Cell::formula(format!("SUM(C2:C{})", t - 1)),
        Cell::formula(format!("SUM(D2:D{})", t - 1)),
        Cell::formula(format!("SUM(E2:E{})", t - 1)),
        Cell::formula(format!("SUM(F2:F{})", t - 1)),
        Cell::formula(format!("IF(D{t}=0,\"\",C{t}/D{t})")),
    ];
    for cell in &mut total {
        cell.style = plain;
    }
    total[5].style = styler.style("", 0, 164);
    total[6].style = styler.style("", 0, 2);
    sheet3.push(total);

    let currency = styler.style("", 0, 164);
    let plain_cell = |text: &str| Cell {
        text: text.to_owned(),
        style: plain,
        ..Cell::default()
    };
    let sheet4 = vec![
        head_row(&["Item", "Value"]),
        vec![
            plain_cell("Confirmed voucher example (ZMW)"),
            Cell {
                num: Some(1033.50),
                style: currency,
                ..Cell::default()
            },
        ],
        vec![
            plain_cell("Confirmed litres example"),
            Cell {
                num: Some(30.0),
                style: plain,
                ..Cell::default()
            },
        ],
        vec![
            plain_cell("Calculated price per litre (ZMW/L)"),
            Cell {
                formula: "B2/B3".to_owned(),
                style: currency,
                ..Cell::default()
            },
        ],
        vec![
            plain_cell("Shared estimated fuel price (ZMW/L)"),
            Cell {
                num: Some(34.45),
                style: currency,
                ..Cell::default()
            },
        ],
        vec![
            plain_cell("Explanation"),
            plain_cell(
                "Confirmed litres and station come from the station reply message template (Meru/Karan litres; Oasis/Cash confirmed litres; Puma template states amount, litres from approval). Cost = confirmed amount from the reply when stated, otherwise Confirmed Litres x Shared Price/L (Estimated). Voucher Number shows the full reply message.",
            ),
        ],
    ];

    let sheets: [(&str, String); 4] = [
        (
            "Fuel Consumption",
            sheet_xml(
                &sheet1,
                &[
                    11.0, 11.0, 16.0, 13.0, 13.0, 12.0, 14.0, 15.0, 16.0, 20.0, 13.0, 12.0,
                    70.0, 10.0, 12.0, 14.0, 15.0, 52.0, 11.0, 20.0, 24.0, 16.0, 18.0, 50.0,
                    12.0, 13.0, 16.0, 13.0, 42.0,
                ],
                "2,1,C2",
            ),
        ),
        (
            "Station Summary",
            sheet_xml(&sheet2, &[24.0, 16.0, 20.0, 20.0, 16.0], "0,1,A2"),
        ),
        (
            "Vehicle Summary",
            sheet_xml(
                &sheet3,
                &[16.0, 16.0, 20.0, 20.0, 22.0, 16.0, 16.0],
                "0,1,A2",
            ),
        ),
        (
            "Price Assumptions",
            sheet_xml(&sheet4, &[42.0, 90.0], "0,1,A2"),
        ),
    ];
    let mut content_types = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/><Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>",
    );
    let mut workbook = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets>",
    );
    let mut rels = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
    );
    for (index, (name, _)) in sheets.iter().enumerate() {
        let number = index + 1;
        content_types.push_str(&format!(
            "<Override PartName=\"/xl/worksheets/sheet{number}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>"
        ));
        workbook.push_str(&format!(
            "<sheet name=\"{}\" sheetId=\"{number}\" r:id=\"rId{number}\"/>",
            xml_escape(name)
        ));
        rels.push_str(&format!(
            "<Relationship Id=\"rId{number}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet{number}.xml\"/>"
        ));
    }
    rels.push_str(&format!(
        "<Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>",
        sheets.len() + 1
    ));
    content_types.push_str("</Types>");
    workbook.push_str("</sheets></workbook>");
    rels.push_str("</Relationships>");

    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let mut add = |name: &str, body: &str| -> std::io::Result<()> {
        zip.start_file(name, options)?;
        zip.write_all(body.as_bytes())?;
        Ok(())
    };
    add("[Content_Types].xml", &content_types)?;
    add(
        "_rels/.rels",
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>",
    )?;
    add("xl/workbook.xml", &workbook)?;
    add("xl/_rels/workbook.xml.rels", &rels)?;
    add("xl/styles.xml", &styler.xml())?;
    for (index, (_, sheet)) in sheets.iter().enumerate() {
        add(&format!("xl/worksheets/sheet{}.xml", index + 1), sheet)?;
    }
    Ok(zip.finish()?.into_inner())
}


/// The live Fuel dashboard (fix513): one local HTML file with
/// the rows embedded; the app rewrites it as new requests,
/// approvals and station replies land, and the page reloads
/// itself, keeping its filters. Cards, search, status/station/
/// vehicle/date filters, duplicates lit, row details, CSV and
/// print -- all in the file, no network. Fix514: Stop/Resume
/// refresh, request-sender and approver columns, labelled
/// calendar dates with presets, and multi-select drop-list
/// filters (status/station/vehicle/sender/approver). Fix515:
/// saved views, charts, pending age, consumption, export
/// selected, dark/light, column chooser, duplicate reason.
/// Fix518: filtered summary table (by station/vehicle/sender/
/// approver/status/date/driver/project) with sort, top-N,
/// share %, show/hide and summary CSV export; follows every
/// filter and saved view. Fix519: Station Summary cards
/// prominent like Vehicle Summary, same filtered rows.
/// Fix523: white/black grid style like Boss screenshot
/// (white page, light-grey header, thin grid, NO. column,
/// selected row lit); Black toggle inverts the same grid.
/// Fix521: Station/Vehicle Summary on its own page (tab,
/// #summary) inside the same file; the filter bar stays
/// visible on both pages so filters carry over and can be
/// changed from the summary page; page survives auto-refresh
/// and is saved in filters/views.
/// Fix524: followed fuel groups. Exporting Fuel HTML from a
/// group follows it; every followed group's page then carries
/// all followed groups, and the Fuel group multi-select
/// checks all or any of them. Returns page title + combined
/// messages (newest matching still per group in build_rows).
/// Fix541: the follow list persists on disk
/// (Downloads/YAYAChats/fuel-groups.json: title, store and
/// chat addresses per group), so after a restart or rebuild
/// exporting any one group re-reads every other followed
/// group from its store and merges it at once -- before, the
/// list lived only in memory, so the page showed one group
/// until the other was exported again in the same run, and
/// the saved page opened at once (fix540) only showed the
/// merged groups after its 30s reload.
/// Fix543: groups exported before fix541 were never persisted,
/// so the registry knew only the newest export and the All
/// fuel groups page showed that one group. Their saved pages
/// are still on disk, though: a group folder holding
/// "<group> - Fuel live.html" seeds the registry, matched to
/// its chat by subject in chats.db beside the store, so
/// exporting any one group merges every group ever exported
/// -- no need to export each group again first.
#[derive(Debug, Clone)]
pub(crate) struct FuelGroupSource {
    pub(crate) title: String,
    pub(crate) store: std::path::PathBuf,
    pub(crate) addresses: Vec<String>,
    pub(crate) you: String,
}

fn fuel_registry_path() -> std::path::PathBuf {
    downloads_dir().join("fuel-groups.json")
}

fn parse_fuel_registry(text: &str) -> Vec<FuelGroupSource> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return Vec::new();
    };
    let Some(list) = value.as_array() else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|entry| {
            let title = entry.get("title")?.as_str()?.to_owned();
            let store = entry.get("store")?.as_str()?.into();
            let addresses = entry
                .get("addresses")?
                .as_array()?
                .iter()
                .filter_map(|address| address.as_str().map(str::to_owned))
                .collect::<Vec<_>>();
            if title.is_empty() || addresses.is_empty() {
                return None;
            }
            Some(FuelGroupSource {
                title,
                store,
                addresses,
                you: entry
                    .get("you")
                    .and_then(|you| you.as_str())
                    .unwrap_or("You")
                    .to_owned(),
            })
        })
        .collect()
}

fn fuel_registry_text(groups: &[FuelGroupSource]) -> String {
    let list: Vec<serde_json::Value> = groups
        .iter()
        .map(|group| {
            serde_json::json!({
                "title": group.title,
                "store": group.store.to_string_lossy(),
                "addresses": group.addresses,
                "you": group.you,
            })
        })
        .collect();
    serde_json::to_string_pretty(&list).unwrap_or_else(|_| "[]".to_owned())
}

/// Every followed fuel group, from the persisted registry.
pub(crate) fn fuel_registry() -> Vec<FuelGroupSource> {
    std::fs::read_to_string(fuel_registry_path())
        .map(|text| parse_fuel_registry(&text))
        .unwrap_or_default()
}

fn save_fuel_registry(groups: &[FuelGroupSource]) {
    let path = fuel_registry_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, fuel_registry_text(groups));
}

/// One followed group's messages, re-read from its store.
pub(crate) fn fuel_read_group(source: &FuelGroupSource) -> Option<Vec<FuelMessage>> {
    let addresses: Vec<natizap_protocol::ChatId> = source
        .addresses
        .iter()
        .map(|address| natizap_protocol::ChatId::new(address))
        .collect();
    let messages = crate::store::MessageStore::open_reading(&source.store)
        .and_then(|store| store.history(&addresses, None, usize::MAX >> 1))
        .ok()?;
    Some(
        messages
            .iter()
            .filter(|message| !message.deleted)
            .filter_map(|message| {
                message.text.as_ref().map(|text| FuelMessage {
                    group: source.title.clone(),
                    sent_at: message.sent_at,
                    sender: if message.from_me {
                        source.you.clone()
                    } else {
                        message
                            .author
                            .clone()
                            .unwrap_or_else(|| source.title.clone())
                    },
                    text: text.clone(),
                })
            })
            .collect(),
    )
}

/// The one chat whose subject lands in this saved-page folder
/// (fix543), or none when no chat -- or several -- match, so a
/// folder is never seeded onto the wrong group.
fn fuel_folder_match<'a>(
    folder: &str,
    chats: &'a [(String, String)],
) -> Option<&'a (String, String)> {
    let mut found = None;
    for chat in chats {
        if fuel_folder(&chat.1) == folder {
            if found.is_some() {
                return None;
            }
            found = Some(chat);
        }
    }
    found
}

/// Seed the registry from saved Fuel pages already on disk
/// (fix543): every group folder holding its live page whose
/// group is not followed yet is matched to its chat by
/// subject in chats.db beside the store and followed, with
/// its aliases, so groups exported before the registry
/// existed merge in without being exported again. Runs where
/// fuel_follow runs -- the export and the live thread, never
/// the UI thread. Best effort: any miss leaves the group to
/// be followed by exporting it once.
fn seed_fuel_registry(registry: &mut Vec<FuelGroupSource>, source: &FuelGroupSource) {
    let Ok(entries) = std::fs::read_dir(downloads_dir()) else {
        return;
    };
    let mut folders = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if !path.is_dir()
            || name == "All fuel groups"
            || registry
                .iter()
                .any(|group| fuel_folder(&group.title) == name)
        {
            continue;
        }
        if path.join(format!("{name} - Fuel live.html")).is_file() {
            folders.push(name.to_owned());
        }
    }
    if folders.is_empty() {
        return;
    }
    let chats_db = source.store.with_file_name("chats.db");
    let Ok(db) = rusqlite::Connection::open_with_flags(
        &chats_db,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    ) else {
        return;
    };
    let Ok(mut stmt) =
        db.prepare("SELECT id, subject FROM chats WHERE subject IS NOT NULL AND subject <> ''")
    else {
        return;
    };
    let Ok(rows) = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    }) else {
        return;
    };
    let chats: Vec<(String, String)> = rows.flatten().collect();
    for folder in folders {
        let Some((id, subject)) = fuel_folder_match(&folder, &chats) else {
            continue;
        };
        if registry.iter().any(|group| group.addresses.contains(id)) {
            continue;
        }
        let mut addresses = vec![id.clone()];
        if let Ok(mut stmt) = db.prepare("SELECT alias FROM aliases WHERE chat = ?1") {
            if let Ok(rows) = stmt.query_map([id], |row| row.get::<_, String>(0)) {
                addresses.extend(rows.flatten());
            }
        }
        tracing::info!(group = %subject, "fuel group seeded from its saved page");
        registry.push(FuelGroupSource {
            title: subject.clone(),
            store: source.store.clone(),
            addresses,
            you: source.you.clone(),
        });
    }
}

pub(crate) fn fuel_follow(
    title: &str,
    messages: &[FuelMessage],
    source: Option<FuelGroupSource>,
) -> (String, Vec<FuelMessage>) {
    use std::collections::BTreeMap;
    use std::sync::{Mutex, OnceLock};
    static FOLLOWED: OnceLock<Mutex<BTreeMap<String, Vec<FuelMessage>>>> = OnceLock::new();
    let followed = FOLLOWED.get_or_init(|| Mutex::new(BTreeMap::new()));
    let mut map = followed.lock().unwrap_or_else(|e| e.into_inner());
    // Persist this group, and load every other followed group
    // not yet in memory from its store (first export after a
    // restart), so the merged page is complete immediately.
    let mut registry = if source.is_some() {
        fuel_registry()
    } else {
        Vec::new()
    };
    if let Some(source) = source {
        let stale: Vec<String> = registry
            .iter()
            .filter(|group| {
                group.title == source.title
                    || group
                        .addresses
                        .iter()
                        .any(|address| source.addresses.contains(address))
            })
            .map(|group| group.title.clone())
            .collect();
        registry.retain(|group| !stale.contains(&group.title));
        for old in stale {
            if old != title {
                map.remove(&old);
            }
        }
        registry.push(source.clone());
        // Fix543: groups exported before the registry existed
        // seed from their saved pages, then persist with it.
        seed_fuel_registry(&mut registry, &source);
        save_fuel_registry(&registry);
    }
    for group in &registry {
        if group.title != title && !map.contains_key(&group.title) {
            if let Some(fuel) = fuel_read_group(group) {
                map.insert(group.title.clone(), fuel);
            }
        }
    }
    map.insert(title.to_owned(), messages.to_vec());
    let mut all: Vec<FuelMessage> = map.values().flat_map(|list| list.iter().cloned()).collect();
    all.sort_by_key(|message| message.sent_at);
    let count = map.len().max(registry.len());
    let title = if count > 1 {
        format!("All fuel groups ({count})")
    } else {
        title.to_owned()
    };
    (title, all)
}

/// Fix525: Fuel HTML auto-saves on hard disk under
/// Downloads/YAYAChats/<group>/<group> - Fuel live.html
/// (same group folder as its downloads), plus one
/// All fuel groups page beside it. Fixed names, so the
/// live rewrite always updates the same files.
fn fuel_folder(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|ch| {
            if ch.is_alphanumeric() || matches!(ch, ' ' | '-' | '_' | '.') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let clean = clean.trim().trim_matches('.').trim();
    if clean.is_empty() { "Fuel group".to_owned() } else { clean.to_owned() }
}

fn downloads_dir() -> std::path::PathBuf {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(std::path::PathBuf::from)
        .unwrap_or_default();
    home.join("Downloads").join("YAYAChats")
}

pub(crate) fn fuel_page_path(title: &str) -> std::path::PathBuf {
    let group = fuel_folder(title);
    downloads_dir()
        .join(&group)
        .join(format!("{group} - Fuel live.html"))
}

pub(crate) fn fuel_all_page_path() -> std::path::PathBuf {
    downloads_dir()
        .join("All fuel groups")
        .join("All fuel groups - Fuel live.html")
}

/// Write a Fuel page, recreating its folder if it was moved
/// or deleted, so auto-save never silently stops.
pub(crate) fn write_fuel_page(
    path: &std::path::Path,
    title: &str,
    messages: &[FuelMessage],
) -> std::io::Result<()> {
    write_fuel_html(path, &fuel_html(title, messages))
}

/// Fix540: write an already-built Fuel page. The group page and
/// the All fuel groups page carry the same HTML, so building it
/// once and writing it twice halves the wait before opening.
pub(crate) fn write_fuel_html(path: &std::path::Path, html: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, html)
}

/// Open the saved Fuel page in the default browser.
pub(crate) fn open_fuel_page(path: &std::path::Path) {
    #[cfg(windows)]
    let _ = std::process::Command::new("cmd")
        .args(["/C", "start", ""])
        .arg(path)
        .spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(path).spawn();
    #[cfg(not(any(windows, target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(path).spawn();
}

pub(crate) fn fuel_html(title: &str, messages: &[FuelMessage]) -> String {
    let mut rows = build_rows(messages);
    let mut data = Vec::new();
    for row in rows.iter_mut() {
        let (station, amount, voucher) = finalize(row);
        let status = if row.count == 0 {
            "Duplicate"
        } else if !row.auths.is_empty() {
            "Collected"
        } else if row.approval.is_some() {
            "Approved"
        } else {
            "Pending"
        };
        let (cost, cost_type) = match amount {
            Some(amount) => (Some(amount), "Confirmed"),
            None => (row.confirmed.map(|l| l * 34.45), "Estimated"),
        };
        let distance = match (row.last_m, row.new_m) {
            (Some(last), Some(new)) if new >= last && new - last <= 10_000.0 => {
                Some(new - last)
            }
            _ => None,
        };
        let (approval_time, approver, approval_text) =
            row.approval.as_ref().map_or_else(
                || (String::new(), String::new(), String::new()),
                |approval| {
                    let (date, time) = stamp(approval.at);
                    (
                        format!("{date} {time}"),
                        approval.sender.clone(),
                        approval.text.clone(),
                    )
                },
            );
        data.push(serde_json::json!({
            "group": row.group,
            "at": row.at, "date": row.date, "time": row.time,
            "vehicle": row.vehicle, "driver": row.driver,
            "sender": row.sender, "project": row.project,
            "station": station, "reqStation": row.req_station,
            "region": row.region, "lastM": row.last_m,
            "newM": row.new_m, "lastF": row.last_f,
            "reqF": row.req_f, "confirmed": row.confirmed,
            "cost": cost, "costType": cost_type, "status": status,
            "notes": row.notes.join("; "), "voucher": voucher,
            "approvalTime": approval_time, "approver": approver,
            "approval": approval_text, "count": row.count,
            "dupReason": if row.count == 0 {
                row.notes.iter().find(|n| n.contains("Duplicate")
                    || n.contains("Corrected")).cloned()
                    .unwrap_or_else(|| "Duplicate; counted once".to_owned())
            } else { String::new() },
            "distance": distance,
            "kmL": match (distance, row.last_f) {
                (Some(d), Some(f)) if f > 0.0 => Some(d / f),
                _ => None,
            },
        }));
    }
    let generated = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let json = serde_json::to_string(&data)
        .unwrap_or_else(|_| "[]".to_owned())
        .replace("</", "<\\/");
    FUEL_HTML
        .replace("__TITLE__", &xml_escape(title))
        .replace("__GENERATED__", &generated)
        .replace("__DATA__", &json)
}

const FUEL_HTML: &str = r##"<!doctype html><html><head><meta charset="utf-8">
<title>⛽ __TITLE__ - Fuel live</title>
<style>
/* fix523: white/black grid like Boss screenshot - white page,
   light-grey header, thin grid lines, square corners;
   Black toggle inverts to black/white, same grid. */
body{font-family:Arial,system-ui,sans-serif;background:#fff;color:#111;margin:12px;font-size:13px}
h1{font-size:18px;margin:0 0 4px;color:#000}.sub{color:#666;font-size:12px;margin-bottom:10px}
.cards{display:flex;gap:8px;flex-wrap:wrap;margin-bottom:10px}
.card{background:#fff;border:1px solid #d9d9d9;border-radius:2px;padding:8px 12px;min-width:120px}
.card b{font-size:19px;display:block;color:#000}.card span{color:#666;font-size:12px}
.bar{display:flex;gap:6px;flex-wrap:wrap;margin-bottom:8px;align-items:center}
input,select,button{background:#fff;color:#111;border:1px solid #c8c8c8;border-radius:2px;padding:5px 8px;font-size:13px}
button{cursor:pointer}button:hover{background:#f0f0f0}
table{width:100%;border-collapse:collapse;font-size:13px;border:1px solid #d9d9d9;background:#fff}
th,td{padding:5px 8px;border-right:1px solid #e6e6e6;border-bottom:1px solid #e6e6e6;text-align:left;vertical-align:top}
th{background:#f5f5f5;color:#222;font-weight:600;position:sticky;top:0;border-bottom:1px solid #d9d9d9;white-space:nowrap}
td.no,td.selc{text-align:center;color:#444;width:34px}
tr.row{cursor:pointer;background:#fff}tr.row:hover td{background:#f5f5f5}
tr.row.selected td{background:#cfe8fc}
tr.row.dup td{background:#fdecec}tr.row.dup:hover td{background:#fbdcdc}
tr.row.dup td:first-child{box-shadow:inset 4px 0 #d32f2f}
tr.row.dup.selected td{background:#e8c8d8}
tr.detail.dup td{background:#fff5f5;box-shadow:inset 4px 0 #d32f2f}
.st{padding:1px 7px;border:1px solid #888;border-radius:99px;font-size:11px;white-space:nowrap;background:#fff;color:#111}
.Approved{background:#e8e8e8}.Collected{background:#111;color:#fff;border-color:#111}
.Duplicate{background:#fdecec;color:#b71c1c;border:2px solid #d32f2f;font-weight:bold}
.detail{background:#fafafa;color:#111;white-space:pre-wrap;font-size:12px}
details.drop{position:relative}details.drop summary{background:#fff;border:1px solid #c8c8c8;
border-radius:2px;padding:5px 8px;cursor:pointer;list-style:none}
details.drop .menu{position:absolute;z-index:5;background:#fff;border:1px solid #c8c8c8;
border-radius:2px;padding:6px;max-height:240px;overflow:auto;min-width:180px;box-shadow:0 2px 8px rgba(0,0,0,.18)}
details.drop label{display:block;padding:3px 4px;white-space:nowrap;cursor:pointer}
details.drop label:hover{background:#f0f0f0}
.cal{display:flex;gap:4px;align-items:center}.cal span{color:#666;font-size:12px}
.charts{display:flex;gap:8px;flex-wrap:wrap;margin-bottom:10px}
.chart{background:#fff;border:1px solid #d9d9d9;border-radius:2px;padding:8px 12px;min-width:240px;flex:1}
.chart h3{margin:0 0 8px;font-size:13px;color:#333}
.barrow{display:flex;align-items:center;gap:8px;font-size:12px;margin:3px 0}
.barrow span{width:110px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.barfill{height:11px;background:#111;border-radius:1px;min-width:2px}
.old{color:#000;font-weight:bold;text-decoration:underline}
.summary{background:#fff;border:1px solid #d9d9d9;border-top:3px solid #111;border-radius:2px;padding:10px 12px;margin-bottom:10px}
.summary h3{margin:0;font-size:14px;color:#000}.summary .bar{margin:8px 0}
.summary h3.station{margin:2px 0 8px}
.summary td.num,.summary th.num{text-align:right}
tr.subtotal td{background:#f0f0f0;font-weight:bold}
.tabs{display:flex;gap:6px;margin-bottom:10px}
.tabs button{font-size:14px;padding:7px 14px}
.tabs button.active{background:#111;color:#fff;border-color:#111;font-weight:bold}
/* fix527: dark theme colour touches - navy base, accent
   tabs/cards, coloured status pills, station chips, chart
   bars; white theme unchanged. */
body.dark{background:#0b1220;color:#e6edf7}body.dark h1{color:#fff}
body.dark .summary h3{color:#cfe0ff}body.dark .sub,body.dark .card span,
body.dark .cal span{color:#9fb0c9}
body.dark .card,body.dark .chart,body.dark .summary,body.dark table,
body.dark details.drop summary,body.dark details.drop .menu{background:#141d2e;border-color:#26354f}
body.dark .card{border-top:3px solid #4da3ff}body.dark .card b{color:#fff}
body.dark .card:nth-child(2){border-top-color:#2dd4bf}
body.dark .card:nth-child(3){border-top-color:#f5b544}
body.dark .card:nth-child(4){border-top-color:#a78bfa}
body.dark .card:nth-child(5){border-top-color:#ff7b72}
body.dark .card:nth-child(6){border-top-color:#5eeaa0}
body.dark .card:nth-child(7){border-top-color:#f472b6}
body.dark .card:nth-child(8){border-top-color:#7cc0ff}
body.dark input,body.dark select,body.dark button{background:#141d2e;color:#e6edf7;border-color:#33465f}
body.dark button:hover,body.dark details.drop label:hover{background:#1d2a42}
body.dark th{background:#1a2740;color:#cfe0ff;border-color:#26354f}
body.dark td{border-color:#22314a}body.dark td.no,body.dark td.selc{color:#8fa6c4}
body.dark tr.row{background:#0e1626}body.dark tr.row:hover td{background:#16233c}
body.dark tr.row.selected td{background:#1d3a5f}
body.dark tr.row.dup td{background:#3a1418}body.dark tr.row.dup:hover td{background:#4a1a20}
body.dark tr.row.dup td:first-child{box-shadow:inset 4px 0 #ff5252}
body.dark tr.row.dup.selected td{background:#4a2438}
body.dark tr.detail.dup td{background:#2a1013;box-shadow:inset 4px 0 #ff5252}
body.dark .st{background:#1a2740;color:#e6edf7;border-color:#4da3ff}
body.dark .Pending{background:#4a3608;color:#ffd166;border-color:#b8860b}
body.dark .Approved{background:#123a66;color:#7cc0ff;border-color:#2f7de1}
body.dark .Collected{background:#0f3d24;color:#5eeaa0;border-color:#1f9d63}
body.dark .Duplicate{background:#4a1414;color:#ff9a9a;border-color:#e5534b}
body.dark .detail{background:#101a2c;color:#c6d0e4}body.dark .chart h3{color:#cfe0ff}
body.dark .barfill{background:linear-gradient(90deg,#2f7de1,#4da3ff)}
body.dark .chart:nth-child(1) .barfill{background:linear-gradient(90deg,#e07b2a,#f5a544)}
body.dark .chart:nth-child(2) .barfill{background:linear-gradient(90deg,#0f766e,#2dd4bf)}
body.dark .chart:nth-child(3) .barfill{background:linear-gradient(90deg,#6d4fc2,#a78bfa)}
body.dark .chart:nth-child(4) .barfill{background:linear-gradient(90deg,#b8860b,#ffd166)}
body.dark .old{color:#ff7b72}
body.dark .summary{border-top-color:#4da3ff}body.dark tr.subtotal td{background:#1a2740;color:#cfe0ff}
body.dark .tabs button.active{background:#2f7de1;color:#fff;border-color:#2f7de1}
.stn{padding:1px 7px;border-radius:99px;white-space:nowrap;border:1px solid #c8c8c8}
body.dark .stn-Puma{background:#123a66;color:#7cc0ff;border-color:#2f7de1}
body.dark .stn-Meru{background:#0f3d24;color:#5eeaa0;border-color:#1f9d63}
body.dark .stn-Karan{background:#2e1a52;color:#c4b5fd;border-color:#7c5cd6}
body.dark .stn-Oasis{background:#07332f;color:#5eead4;border-color:#14b8a6}
body.dark .stn-Cash{background:#4a2c08;color:#fbbf24;border-color:#d97706}
body.dark .stn-Unconfirmed{background:#26303f;color:#9fb0c9;border-color:#475569}
/* fix542: offline UI polish (library-style cards/table/
   controls inlined, no CDN - page stays a local file):
   rounded cards, soft shadow, sticky header in a scrolling
   table wrap, focus rings, animated bars and totals. */
.card,.chart,.summary{border-radius:10px;box-shadow:0 1px 3px rgba(15,23,42,.08)}
.card{transition:transform .15s ease,box-shadow .15s ease}
.card:hover{transform:translateY(-1px);box-shadow:0 4px 14px rgba(15,23,42,.14)}
input,select,button,details.drop summary{border-radius:8px;transition:background .15s,border-color .15s}
input:focus,select:focus,button:focus-visible,details.drop summary:focus-visible{outline:2px solid #2f7de1;outline-offset:1px}
.tablewrap{overflow:auto;border:1px solid #d9d9d9;border-radius:10px;box-shadow:0 1px 3px rgba(15,23,42,.08)}
.tablewrap table{border:0;min-width:1500px}
.tablewrap th{top:0;z-index:2}
td.num,th.num{text-align:right;font-variant-numeric:tabular-nums}
.card b{font-variant-numeric:tabular-nums}
.barfill{transform-origin:left;animation:barGrow .6s ease both}
@keyframes barGrow{from{transform:scaleX(0)}to{transform:scaleX(1)}}
.cards .card,.charts .chart{animation:fadeUp .35s ease both}
@keyframes fadeUp{from{opacity:0;transform:translateY(4px)}to{opacity:1;transform:none}}
body.dark .card,body.dark .chart,body.dark .summary,body.dark .tablewrap{border-color:#26354f;box-shadow:0 2px 10px rgba(0,0,0,.35)}
@media (prefers-reduced-motion:reduce){.card,.barfill,.cards .card,.charts .chart{animation:none;transition:none}}
/* fix545: detail arranged as labelled cards - fields grid,
   notes list, duplicate box, approval and each OTP/voucher
   in its own box; Multiple OTP Sent chip red. */
.detailwrap{display:grid;gap:8px;padding:4px 2px;text-align:left}
.dgrid{display:grid;grid-template-columns:repeat(auto-fit,minmax(180px,1fr));gap:8px}
.dfield{background:#fff;border:1px solid #e2e2e2;border-radius:8px;padding:6px 10px}
.dfield span{display:block;font-size:10px;text-transform:uppercase;letter-spacing:.06em;color:#777}
.dfield b{font-size:13px;word-break:break-word}
.dbox{background:#fff;border:1px solid #e2e2e2;border-left:4px solid #2f7de1;border-radius:8px;padding:8px 12px}
.dbox h4{margin:0 0 4px;font-size:12px}
.dbox p{margin:0}.dbox ul{margin:0;padding-left:18px}.dbox li{margin:2px 0}
.dupbox{border-left-color:#d32f2f;background:#fff5f5}
.otpbox{border-left-color:#1f9d63}
.dmono{white-space:pre-wrap;font-family:Consolas,monospace;font-size:12px;word-break:break-word}
.stn-Multiple{background:#fdecec;color:#b71c1c;border-color:#d32f2f;font-weight:bold}
body.dark .dfield,body.dark .dbox{background:#141d2e;border-color:#26354f}
body.dark .dfield span{color:#8fa6c4}body.dark .dfield b{color:#fff}
body.dark .dupbox{background:#2a1013;border-left-color:#ff5252}
body.dark .otpbox{border-left-color:#2dd4bf}
body.dark .stn-Multiple{background:#4a1414;color:#ff9a9a;border-color:#e5534b}
@media print{.bar,.tabs{display:none}body{background:#fff;color:#000}.tablewrap{overflow:visible;border:0;box-shadow:none}.tablewrap table{min-width:0}}
/* fix546: Boss v7 page enhancements ported into the generator
   (density, resizable columns, modern polish, approver width,
   sortable headers) so every export carries them. */
/* v3: Interactive row density & resizable column widths */
.tablewrap table {
  table-layout: auto;
  min-width: 900px;
}
.tablewrap th {
  position: sticky;
  top: 0;
  z-index: 3;
  user-select: none;
}
.col-resizer {
  position: absolute;
  top: 0;
  right: 0;
  width: 6px;
  height: 100%;
  cursor: col-resize;
  z-index: 4;
  background: transparent;
}
.col-resizer:hover,
.col-resizer.resizing {
  background: rgba(47, 125, 225, 0.55);
}
/* Row density modes */
body.density-compact .tablewrap th,
body.density-compact .tablewrap td {
  padding: 2px 6px !important;
  font-size: 11.5px !important;
  line-height: 1.2 !important;
}
body.density-normal .tablewrap th,
body.density-normal .tablewrap td {
  padding: 6px 10px !important;
  font-size: 12.5px !important;
  line-height: 1.35 !important;
}
body.density-comfortable .tablewrap th,
body.density-comfortable .tablewrap td {
  padding: 10px 12px !important;
  font-size: 13.5px !important;
  line-height: 1.5 !important;
}
/* Table size controls styling */
.table-size-controls {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  margin-left: 4px;
}
.table-size-controls select {
  padding: 4px 6px;
  font-size: 12px;
}
.table-size-controls button {
  padding: 4px 8px;
  font-size: 12px;
}
/* Let explicit column widths be respected when resized */
.tablewrap td,
.tablewrap th {
  box-sizing: border-box;
  overflow: hidden;
  text-overflow: ellipsis;
}

/* v4: Modern visual polish + compact calendar date controls */
:root {
  --bg: #f6f8fb;
  --surface: #ffffff;
  --surface-2: #f1f5f9;
  --border: #e2e8f0;
  --text: #0f172a;
  --muted: #64748b;
  --accent: #2563eb;
  --accent-soft: #eff6ff;
  --accent-hover: #1d4ed8;
  --shadow-sm: 0 1px 2px rgba(15, 23, 42, 0.05);
  --shadow-md: 0 6px 18px rgba(15, 23, 42, 0.08);
  --radius: 12px;
}

body {
  font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Inter, Roboto, Arial, sans-serif;
  background: var(--bg);
  color: var(--text);
  margin: 14px 18px;
  font-size: 13px;
  -webkit-font-smoothing: antialiased;
}

h1 {
  font-size: 20px;
  font-weight: 700;
  letter-spacing: -0.02em;
  margin: 0 0 4px;
  color: var(--text);
}

.sub {
  color: var(--muted);
  font-size: 12px;
  margin-bottom: 12px;
}

/* Modern pill tabs */
.tabs {
  display: inline-flex;
  gap: 4px;
  background: var(--surface-2);
  padding: 4px;
  border-radius: 10px;
  border: 1px solid var(--border);
  margin-bottom: 12px;
}
.tabs button {
  font-size: 13px;
  font-weight: 600;
  padding: 6px 14px;
  border: 0;
  border-radius: 8px;
  background: transparent;
  color: var(--muted);
  transition: all 0.15s ease;
}
.tabs button:hover {
  color: var(--text);
  background: rgba(255, 255, 255, 0.6);
}
.tabs button.active {
  background: var(--surface);
  color: var(--accent);
  box-shadow: var(--shadow-sm);
}

/* Modern toolbar surface */
.bar {
  display: flex;
  gap: 6px;
  flex-wrap: wrap;
  margin-bottom: 10px;
  align-items: center;
  background: var(--surface);
  border: 1px solid var(--border);
  border-radius: var(--radius);
  padding: 8px 10px;
  box-shadow: var(--shadow-sm);
}

input, select, button, details.drop summary {
  background: var(--surface);
  color: var(--text);
  border: 1px solid var(--border);
  border-radius: 8px;
  padding: 5px 9px;
  font-size: 12.5px;
  line-height: 1.3;
  transition: border-color 0.15s, background 0.15s, box-shadow 0.15s;
}
input:hover, select:hover, button:hover, details.drop summary:hover {
  border-color: #cbd5e1;
  background: var(--surface-2);
}
button {
  font-weight: 500;
  cursor: pointer;
}
#q {
  min-width: 220px;
  flex: 1 1 220px;
  max-width: 340px;
  background: var(--surface-2);
}
#q:focus {
  background: var(--surface);
}

/* Compact calendar date picker group */
.cal {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  background: var(--surface-2);
  border: 1px solid var(--border);
  border-radius: 8px;
  padding: 2px 6px;
}
.cal span {
  color: var(--muted);
  font-size: 11px;
  font-weight: 600;
  white-space: nowrap;
}
.cal input[type="date"] {
  border: 0;
  background: transparent;
  padding: 2px 2px;
  font-size: 11.5px;
  width: 112px;
  max-width: 118px;
  color: var(--text);
  cursor: pointer;
  outline: none;
  font-family: inherit;
}
.cal input[type="date"]:focus {
  outline: none;
  box-shadow: none;
}
.cal input[type="date"]::-webkit-calendar-picker-indicator {
  cursor: pointer;
  opacity: 0.65;
  padding: 0;
  margin-left: 2px;
  transform: scale(0.9);
}
.cal input[type="date"]::-webkit-calendar-picker-indicator:hover {
  opacity: 1;
}

/* Compact date range quick buttons */
button[data-range] {
  padding: 4px 8px;
  font-size: 11.5px;
  border-radius: 7px;
  background: var(--surface-2);
}
button[data-range]:hover {
  background: var(--accent-soft);
  color: var(--accent);
  border-color: #bfdbfe;
}

/* Modern KPI cards */
.cards {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(140px, 1fr));
  gap: 10px;
  margin-bottom: 12px;
}
.card {
  background: var(--surface);
  border: 1px solid var(--border);
  border-top: 3px solid var(--accent);
  border-radius: var(--radius);
  padding: 10px 14px;
  box-shadow: var(--shadow-sm);
  min-width: 0;
}
.card:nth-child(2) { border-top-color: #0d9488; }
.card:nth-child(3) { border-top-color: #d97706; }
.card:nth-child(4) { border-top-color: #7c3aed; }
.card:nth-child(5) { border-top-color: #e11d48; }
.card:nth-child(6) { border-top-color: #16a34a; }
.card b {
  font-size: 20px;
  font-weight: 700;
  letter-spacing: -0.02em;
  color: var(--text);
  margin-bottom: 2px;
}
.card span {
  color: var(--muted);
  font-size: 11.5px;
  font-weight: 500;
}

/* Modern charts & summary cards */
.chart, .summary {
  background: var(--surface);
  border: 1px solid var(--border);
  border-radius: var(--radius);
  padding: 12px 14px;
  box-shadow: var(--shadow-sm);
}
.chart h3 {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--text);
  margin-bottom: 10px;
}
.barfill {
  height: 10px;
  border-radius: 99px;
  background: linear-gradient(90deg, #2563eb, #60a5fa);
}

/* Modern table look */
.tablewrap {
  background: var(--surface);
  border: 1px solid var(--border);
  border-radius: var(--radius);
  box-shadow: var(--shadow-md);
}
.tablewrap th {
  background: #f8fafc;
  color: #334155;
  font-weight: 600;
  border-bottom: 1px solid var(--border);
  border-right: 1px solid #eef2f7;
}
.tablewrap td {
  border-right: 1px solid #f1f5f9;
  border-bottom: 1px solid #f1f5f9;
}
tr.row:nth-child(even) td {
  background: #fcfdff;
}
tr.row:hover td {
  background: #eff6ff !important;
}
tr.row.selected td {
  background: #dbeafe !important;
}

/* Modern status & station pills */
.st {
  padding: 2px 9px;
  border-radius: 99px;
  font-size: 11px;
  font-weight: 600;
  border: 1px solid transparent;
}
.Pending { background: #fef3c7; color: #92400e; border-color: #fde68a; }
.Approved { background: #dbeafe; color: #1e40af; border-color: #bfdbfe; }
.Collected { background: #dcfce7; color: #166534; border-color: #bbf7d0; }
.Duplicate { background: #fee2e2; color: #991b1b; border-color: #fecaca; }
.stn {
  padding: 2px 8px;
  border-radius: 99px;
  font-size: 11px;
  font-weight: 500;
  border: 1px solid var(--border);
  background: var(--surface-2);
}

/* Dropdown polish */
details.drop summary {
  font-weight: 500;
  white-space: nowrap;
}
details.drop[open] summary {
  border-color: var(--accent);
  background: var(--accent-soft);
  color: var(--accent);
}
details.drop .menu {
  margin-top: 4px;
  border: 1px solid var(--border);
  border-radius: 10px;
  box-shadow: var(--shadow-md);
}
details.drop label {
  border-radius: 6px;
  padding: 4px 6px;
  font-size: 12.5px;
}

/* Dark theme overrides for v4 */
body.dark {
  --bg: #0b1220;
  --surface: #111b2e;
  --surface-2: #17233a;
  --border: #24334d;
  --text: #e6edf7;
  --muted: #94a3b8;
  --accent: #3b82f6;
  --accent-soft: #172554;
}
body.dark .tabs button.active {
  background: var(--accent);
  color: #fff;
}
body.dark .bar,
body.dark .card,
body.dark .chart,
body.dark .summary,
body.dark .tablewrap {
  background: var(--surface);
  border-color: var(--border);
}
body.dark #q,
body.dark .cal,
body.dark button[data-range] {
  background: var(--surface-2);
  border-color: var(--border);
  color: var(--text);
}
body.dark .cal input[type="date"] {
  color: var(--text);
  color-scheme: dark;
}
body.dark .tablewrap th {
  background: #162238;
  color: #cbd5e1;
  border-color: var(--border);
}
body.dark .tablewrap td {
  border-color: #1c2a44;
}
body.dark tr.row:nth-child(even) td {
  background: #0f1829;
}
body.dark tr.row:hover td {
  background: #1a2a47 !important;
}
body.dark tr.row.selected td {
  background: #1d3a5f !important;
}
body.dark .Pending { background: #451a03; color: #fcd34d; border-color: #92400e; }
body.dark .Approved { background: #172554; color: #93c5fd; border-color: #1d4ed8; }
body.dark .Collected { background: #052e16; color: #86efac; border-color: #15803d; }
body.dark .Duplicate { background: #450a0a; color: #fca5a5; border-color: #b91c1c; }
body.dark details.drop[open] summary {
  background: #172554;
  color: #93c5fd;
  border-color: #3b82f6;
}

/* v5: Separate Date & Time columns + fit-all cell sizing (no cut-off text) */
.tablewrap table {
  table-layout: auto !important;
  width: max-content !important;
  min-width: 100% !important;
}
.tablewrap th,
.tablewrap td {
  white-space: nowrap !important;
  overflow: visible !important;
  text-overflow: clip !important;
  max-width: none !important;
  width: auto !important;
  box-sizing: border-box;
  vertical-align: middle;
}
/* Override v2 truncation so every column fits its full text */
td[data-col="driver"],
td[data-col="project"],
td[data-col="sender"],
td[data-col="approver"],
td[data-col="group"] {
  max-width: none !important;
  overflow: visible !important;
  text-overflow: clip !important;
  white-space: nowrap !important;
}
td.col-date, td.col-time, th[data-col="time"] {
  white-space: nowrap !important;
  font-variant-numeric: tabular-nums;
}
td.col-time {
  text-align: center;
  color: var(--muted, #64748b);
  font-size: 12px;
}
/* Keep detail expansion row wrapping neatly */
tr.detail td {
  white-space: pre-wrap !important;
  max-width: none !important;
  word-break: break-word;
}

/* v6: Color-coded structured details view */
tr.detail > td {
  padding: 10px 14px !important;
  white-space: normal !important;
  background: #f1f5f9 !important;
  border-left: 4px solid #3b82f6;
}
tr.detail.dup > td {
  background: #fef2f2 !important;
  border-left: 4px solid #ef4444;
}
body.dark tr.detail > td {
  background: #0d1526 !important;
  border-left: 4px solid #3b82f6;
}
body.dark tr.detail.dup > td {
  background: #230f13 !important;
  border-left: 4px solid #f87171;
}

.d-grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(240px, 1fr));
  gap: 8px;
  max-width: 1180px;
}
.d-card {
  border-radius: 8px;
  padding: 8px 11px;
  border: 1px solid #cbd5e1;
  border-left-width: 4px;
  background: #ffffff;
  box-shadow: 0 1px 2px rgba(15, 23, 42, 0.05);
}
.d-lbl {
  font-size: 11px;
  font-weight: 700;
  text-transform: uppercase;
  letter-spacing: 0.04em;
  margin-bottom: 4px;
}
.d-val {
  font-size: 12.5px;
  line-height: 1.45;
  white-space: pre-wrap;
  word-break: break-word;
  color: #1e293b;
}
.d-voucher {
  grid-column: 1 / -1;
  background: #f0fdf4;
  border-color: #86efac;
  border-left-color: #16a34a;
}
.d-voucher .d-lbl { color: #15803d; }
.d-voucher .d-val { font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace; font-size: 12px; color: #14532d; }

.d-group { background: #eff6ff; border-color: #bfdbfe; border-left-color: #2563eb; }
.d-group .d-lbl { color: #1d4ed8; }

.d-project { background: #f5f3ff; border-color: #ddd6fe; border-left-color: #7c3aed; }
.d-project .d-lbl { color: #6d28d9; }

.d-region { background: #ecfeff; border-color: #a5f3fc; border-left-color: #0891b2; }
.d-region .d-lbl { color: #0e7490; }

.d-notes { background: #fffbeb; border-color: #fde68a; border-left-color: #d97706; }
.d-notes .d-lbl { color: #b45309; }

.d-approval { background: #ecfdf5; border-color: #a7f3d0; border-left-color: #059669; }
.d-approval .d-lbl { color: #047857; }

.d-dup { background: #fef2f2; border-color: #fecaca; border-left-color: #dc2626; }
.d-dup .d-lbl { color: #b91c1c; }

.d-empty { font-size: 12px; color: #64748b; font-style: italic; }

/* Dark theme colors for detail cards */
body.dark .d-card {
  background: #131f36;
  border-color: #2a3c5c;
  box-shadow: 0 2px 6px rgba(0, 0, 0, 0.25);
}
body.dark .d-val { color: #e2e8f0; }

body.dark .d-group { background: #10203d; border-color: #1e3a8a; border-left-color: #60a5fa; }
body.dark .d-group .d-lbl { color: #93c5fd; }

body.dark .d-project { background: #1d1538; border-color: #4c1d95; border-left-color: #a78bfa; }
body.dark .d-project .d-lbl { color: #c4b5fd; }

body.dark .d-region { background: #0c2630; border-color: #155e75; border-left-color: #22d3ee; }
body.dark .d-region .d-lbl { color: #67e8f9; }

body.dark .d-notes { background: #261d09; border-color: #78350f; border-left-color: #fbbf24; }
body.dark .d-notes .d-lbl { color: #fcd34d; }

body.dark .d-approval { background: #0b261c; border-color: #065f46; border-left-color: #34d399; }
body.dark .d-approval .d-lbl { color: #6ee7b7; }

body.dark .d-dup { background: #2e1116; border-color: #7f1d1d; border-left-color: #f87171; }
body.dark .d-dup .d-lbl { color: #fca5a5; }

body.dark .d-voucher { background: #0b2616; border-color: #166534; border-left-color: #4ade80; }
body.dark .d-voucher .d-lbl { color: #86efac; }
body.dark .d-voucher .d-val { color: #dcfce7; }

/* v7: Constrain Approver column width + separate OTP boxes + sortable headers */
th[data-col="approver"],
td[data-col="approver"] {
  max-width: 185px !important;
  width: 185px !important;
  white-space: normal !important;
  word-break: break-word !important;
}
.d-voucher-split {
  grid-column: auto !important;
}
th[data-sort] {
  cursor: pointer;
}
th[data-sort]:hover {
  background: #e2e8f0 !important;
}
body.dark th[data-sort]:hover {
  background: #1e2e4a !important;
}
th[data-sort].sort-asc::after {
  content: " ▲";
  font-size: 10px;
  color: var(--accent, #2563eb);
}
th[data-sort].sort-desc::after {
  content: " ▼";
  font-size: 10px;
  color: var(--accent, #2563eb);
}

/* fix547: columns fit their text (no stretched Driver column),
   detail box fits the visible width, not the whole table. */
.tablewrap table{width:auto!important;min-width:0!important;table-layout:auto!important}
.tablewrap th,.tablewrap td{width:auto!important}
td[data-col="group"],th[data-col="group"]{max-width:175px!important;white-space:normal!important;overflow-wrap:anywhere}
td[data-col="driver"],th[data-col="driver"]{max-width:145px!important;white-space:normal!important;overflow-wrap:anywhere}
td[data-col="sender"],th[data-col="sender"]{max-width:195px!important;white-space:normal!important;overflow-wrap:anywhere}
td[data-col="approver"],th[data-col="approver"]{width:auto!important;max-width:185px!important;white-space:normal!important;overflow-wrap:anywhere}
td[data-col="project"],th[data-col="project"]{max-width:150px!important;white-space:normal!important;overflow-wrap:anywhere}
td[data-col="region"],th[data-col="region"]{max-width:120px!important;white-space:normal!important;overflow-wrap:anywhere}
td[data-col="station"],th[data-col="station"]{max-width:150px!important;white-space:normal!important}
td[data-col="mileage"],th[data-col="mileage"]{white-space:nowrap!important}
tr.detail>td{white-space:normal!important}
.detailwrap{position:sticky;left:10px;width:min(1180px,calc(100vw - 64px));max-width:calc(100vw - 64px);box-sizing:border-box}
.dgrid{grid-template-columns:repeat(auto-fit,minmax(150px,1fr))}
.dbox,.dfield{min-width:0;overflow-wrap:anywhere}
.dmono{overflow-wrap:anywhere}
@media print{.detailwrap{position:static;width:auto;max-width:none}}
/* fix548: minimum column widths - text wraps by words, never
   vertical letters. Detail cards (fix545/547) unchanged. Root:
   fix547 max-width + overflow-wrap:anywhere let the browser
   squeeze text columns to one letter wide. */
.tablewrap{overflow-x:auto!important}
.tablewrap th,.tablewrap td{overflow-wrap:break-word!important;word-break:normal!important}
td[data-col="group"],th[data-col="group"]{min-width:150px!important;width:160px!important;max-width:175px!important}
td[data-col="driver"],th[data-col="driver"]{min-width:105px!important;width:120px!important;max-width:145px!important}
td[data-col="sender"],th[data-col="sender"]{min-width:150px!important;width:170px!important;max-width:195px!important}
td[data-col="approver"],th[data-col="approver"]{min-width:150px!important;width:170px!important;max-width:185px!important}
td[data-col="project"],th[data-col="project"]{min-width:110px!important;width:130px!important;max-width:150px!important}
td[data-col="region"],th[data-col="region"]{min-width:85px!important;width:100px!important;max-width:120px!important}
td[data-col="station"],th[data-col="station"]{min-width:125px!important;width:140px!important;max-width:150px!important}
td[data-col="mileage"],th[data-col="mileage"]{min-width:150px!important}
td[data-col="distance"],th[data-col="distance"]{min-width:85px!important}
</style></head><body>
<h1>⛽ __TITLE__ — Fuel live</h1>
<div class="sub">Updated __GENERATED__ · <span id="refreshState">auto-refresh
<span id="cd">30</span>s</span> ·
local file, voucher text inside — do not share outside trusted people</div>
<div class="tabs">
<button id="tabLive" class="active">⛽ Fuel live</button>
<button id="tabSummary">📊 Station / Vehicle Summary</button>
</div>
<div class="bar">
<input id="q" placeholder="Search vehicle, driver, sender, approver, note…" size="34">
<details class="drop" id="drop-group"><summary>Fuel group ▾</summary><div class="menu"></div></details>
<details class="drop" id="drop-status"><summary>Status ▾</summary><div class="menu"></div></details>
<details class="drop" id="drop-station"><summary>Station ▾</summary><div class="menu"></div></details>
<details class="drop" id="drop-vehicle"><summary>Vehicle ▾</summary><div class="menu"></div></details>
<details class="drop" id="drop-sender"><summary>Request sender ▾</summary><div class="menu"></div></details>
<details class="drop" id="drop-approver"><summary>Approver ▾</summary><div class="menu"></div></details>
<label class="cal"><span>📅 From</span><input type="date" id="from"></label>
<label class="cal"><span>📅 To</span><input type="date" id="to"></label>
<button data-range="today">Today</button><button data-range="7">7 days</button>
<button data-range="30">30 days</button><button data-range="month">This month</button>
<button data-range="">All dates</button>
<label>Price K/L <input id="price" type="number" step="0.01" value="34.45" size="6"></label>
<button id="stop">⏸ Stop refresh</button>
<button id="csv">Export CSV</button><button id="print">Print</button>
<button id="clear">Clear</button><button id="now">Refresh now</button>
</div>
<section id="pageLive">
<div class="cards" id="cards"></div>
<div class="bar">
<input id="viewName" placeholder="Saved view name" size="18">
<button id="saveView">Save view</button>
<select id="views"><option value="">Saved views…</option></select>
<button id="delView">Delete view</button>
<button id="theme">🌙 Black</button>
<details class="drop" id="drop-cols"><summary>Columns ▾</summary><div class="menu"></div></details>
<button id="csvSel">Export selected CSV</button>
<label><input type="checkbox" id="groupDate"> Group by date</label>
<span id="selCount" class="sub"></span>
</div>
<div class="charts" id="charts"></div>
<div id="totals" class="sub"></div>
<div class="tablewrap"><table><thead><tr><th data-sort="no">NO.</th><th><input type="checkbox" id="selAll"></th><th data-sort="date">Date</th><th data-col="time" data-sort="time">Time</th><th data-sort="vehicle">Vehicle</th>
<th data-col="group" data-sort="group">Fuel group</th><th data-col="driver" data-sort="driver">Driver</th>
<th data-col="sender" data-sort="sender">Request sender</th><th data-col="approver" data-sort="approver">Approver</th>
<th data-col="project" data-sort="project">Project</th><th data-col="region" data-sort="region">Region</th>
<th data-col="mileage" data-sort="mileage">Mileage</th><th data-col="distance" class="num" data-sort="distance">Distance km</th>
<th data-col="req" class="num" data-sort="req">Req L</th><th class="num" data-sort="confirmed">Confirmed L</th>
<th data-col="station" data-sort="station">Station</th>
<th data-col="cost" class="num" data-sort="cost">Cost ZMW</th><th data-col="kml" class="num" data-sort="kml">KM/L</th>
<th data-col="age" data-sort="age">Pending age</th><th data-sort="status">Status</th></tr></thead>
<tbody id="body"></tbody></table></div>
</section>
<section id="pageSummary" hidden>
<div class="summary" id="summaryBox">
<div class="bar" style="align-items:center">
<h3>🚗 Vehicle Summary <span class="sub" id="summaryScope"></span></h3>
<label>Group by <select id="sumBy">
<option value="vehicle">Vehicle</option><option value="group">Fuel group</option><option value="station">Station</option>
<option value="sender">Request sender</option><option value="approver">Approver</option>
<option value="status">Status</option><option value="date">Date</option>
<option value="driver">Driver</option><option value="project">Project</option>
</select></label>
<label>Sort <select id="sumSort">
<option value="cost">Cost</option><option value="confirmed">Confirmed L</option>
<option value="requests">Requests</option><option value="name">Name</option>
</select></label>
<label>Show <select id="sumTop">
<option value="0">All</option><option value="5">Top 5</option>
<option value="10">Top 10</option><option value="20">Top 20</option>
</select></label>
<label><input type="checkbox" id="sumShow" checked> Show summary</label>
<button id="sumCsv">Export summary CSV</button>
</div>
<div class="sub" id="summaryFilters"></div>
<div class="cards" id="vehicleSummary"></div>
<h3 class="station">⛽ Station Summary <span class="sub">filtered, duplicates counted once</span></h3>
<div class="cards" id="stationSummary"></div>
<div id="summary"></div>
</div>
</section>
<script>
const DATA=__DATA__;
const $=id=>document.getElementById(id);
const esc=s=>String(s??'').replace(/[&<>"]/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;'}[c]));
const num=(v,d=2)=>v==null?'':Number(v).toLocaleString(undefined,{maximumFractionDigits:d});
const DROPS=[['group','group','Fuel group'],['status','status','Status'],['station','station','Station'],
  ['vehicle','vehicle','Vehicle'],['sender','sender','Request sender'],
  ['approver','approver','Approver']];
const saved=JSON.parse(localStorage.getItem('fuel-filters')||'{}');
let currentPage=(location.hash==='#summary'||saved.page==='summary'||
  localStorage.getItem('fuel-page')==='summary')&&location.hash!=='#live'
  ?'summary':'live';
function showPage(page){currentPage=page==='summary'?'summary':'live';
  $('pageLive').hidden=currentPage!=='live';
  $('pageSummary').hidden=currentPage!=='summary';
  $('tabLive').classList.toggle('active',currentPage==='live');
  $('tabSummary').classList.toggle('active',currentPage==='summary');
  localStorage.setItem('fuel-page',currentPage);
  history.replaceState(null,'','#'+currentPage);}
$('tabLive').onclick=()=>showPage('live');
$('tabSummary').onclick=()=>showPage('summary');
window.addEventListener('hashchange',()=>
  showPage(location.hash==='#summary'?'summary':'live'));
for(const [id,key,label] of DROPS){
  const menu=$('drop-'+id).querySelector('.menu');
  const values=id==='status'?['Pending','Approved','Collected','Duplicate']:
    [...new Set(DATA.map(r=>r[key]).filter(Boolean))].sort();
  const chosen=new Set(Array.isArray(saved[id])?saved[id]:
    (saved[id]?[saved[id]]:[]));
  menu.innerHTML='<label><button type="button" class="all">✓ Check all</button> '+
    '<button type="button" class="none">Uncheck all</button></label>'+
    (values.map(v=>`<label><input type="checkbox" value="${esc(v)}"
    ${chosen.has(v)?'checked':''}> ${esc(v)}</label>`).join('')||
    '<label>No values</label>');
  menu.querySelector('.all').onclick=()=>{menu.querySelectorAll('input')
    .forEach(i=>i.checked=true);render();};
  menu.querySelector('.none').onclick=()=>{menu.querySelectorAll('input')
    .forEach(i=>i.checked=false);render();};
  menu.addEventListener('change',render);
}
function picked(id){return [...$('drop-'+id).querySelectorAll('input:checked')]
  .map(i=>i.value);}
function dropLabels(){for(const [id,,label] of DROPS){const n=picked(id).length;
  $('drop-'+id).querySelector('summary').textContent=
    label+(n?` (${n})`:'')+' ▾';}}
for(const id of ['q','from','to','price'])
  if(saved[id]!=null)$(id).value=saved[id];
$('groupDate').checked=!!saved.groupDate;
$('groupDate').addEventListener('change',render);
for(const id of ['sumBy','sumSort','sumTop'])
  if(saved[id]!=null)$(id).value=saved[id];
$('sumShow').checked=saved.sumShow!==false;
for(const id of ['sumBy','sumSort','sumTop','sumShow'])
  $(id).addEventListener('change',render);
const COLS=[['time','Time'],['group','Fuel group'],['driver','Driver'],['sender','Request sender'],['approver','Approver'],
  ['project','Project'],['region','Region'],['mileage','Mileage'],['distance','Distance km'],
  ['req','Req L'],['station','Station'],['cost','Cost'],
  ['kml','KM/L'],['age','Pending age']];
/* fix542: v2 key - the old saved hidden set (Clear used to
   uncheck Columns too, hiding every field) is dropped, so
   all fields show again on first open. */
const hiddenCols=new Set(JSON.parse(localStorage.getItem('fuel-cols-v2')||'[]'));
$('drop-cols').querySelector('.menu').innerHTML=
  '<label><button type="button" id="colsAll">✓ Show all columns</button></label>'+
  COLS.map(([id,label])=>
  `<label><input type="checkbox" value="${id}" ${hiddenCols.has(id)?'':'checked'}>
  ${label}</label>`).join('');
function applyCols(){const off=new Set([...$('drop-cols')
  .querySelectorAll('input:not(:checked)')].map(i=>i.value));
  localStorage.setItem('fuel-cols-v2',JSON.stringify([...off]));
  $('drop-cols').querySelector('summary').textContent=
    'Columns ('+(COLS.length-off.size)+'/'+COLS.length+') ▾';
  document.querySelectorAll('[data-col]').forEach(el=>
    el.style.display=off.has(el.dataset.col)?'none':'');}
$('colsAll').onclick=()=>{$('drop-cols').querySelectorAll('input')
  .forEach(i=>i.checked=true);applyCols();};
$('drop-cols').addEventListener('change',applyCols);
function age(r){if(r.status!=='Pending')return '';
  const h=Math.max(0,(Date.now()/1000-r.at)/3600);
  return h<1?Math.round(h*60)+'m':h<48?num(h,1)+'h':num(h/24,1)+'d';}
function bars(title,entries){const max=Math.max(1,...entries.map(e=>e[1]));
  return `<div class="chart"><h3>${title}</h3>`+(entries.length?entries.map(([k,v])=>
  `<div class="barrow"><span title="${esc(k)}">${esc(k)}</span>
   <div class="barfill" style="width:${Math.round(v/max*160)}px"></div>
   <b>${num(v)}</b></div>`).join(''):'<span class="sub">No data</span>')+'</div>';}
function groupSum(rows,key,f){const m={};rows.forEach(r=>{const k=r[key]||'—';
  m[k]=(m[k]||0)+(f(r)||0);});
  return Object.entries(m).sort((a,b)=>b[1]-a[1]).slice(0,8);}
function cost(r){return r.costType==='Confirmed'?r.cost:
  (r.confirmed==null?null:r.confirmed*parseFloat($('price').value||34.45));}
/* fix546: Confirmed L fallback from voucher text (v7). */
function confirmedL(r){
  if (r.confirmed != null && r.confirmed !== '') return r.confirmed;
  const v = (r.voucher || '');
  // Meru OTP: "permitted to fuel for 50 Ltrs"
  let m = v.match(/permitted to fuel for\s+([\d.]+)\s*(?:Ltrs?|Liters?|L)\b/i);
  if (m) return parseFloat(m[1]);
  // Karan tab-separated: KP10  Karan Solwezi  ref  code  30.00  34.68 ...
  m = v.match(/KP\d+\t[^\t]+\t[^\t]+\t[^\t]+\t\s*([\d.]+)/i);
  if (m) return parseFloat(m[1]);
  // Cash confirmation: "Done 40l cash"
  m = v.match(/\bdone\s+([\d.]+)\s*l\b/i);
  if (m) return parseFloat(m[1]);
  return null;
}
function filtered(){
  const q=$('q').value.toLowerCase();
  const sel=Object.fromEntries(DROPS.map(([id,key])=>[key,picked(id)]));
  return DATA.filter(r=>
    DROPS.every(([,key])=>!sel[key].length||sel[key].includes(r[key]))&&
    (!$('from').value||r.date>=$('from').value)&&
    (!$('to').value||r.date<=$('to').value)&&
    (!q||JSON.stringify(r).toLowerCase().includes(q)))
    .sort((a,b)=>{
      const sk=window.__sortKey||'at',sd=window.__sortDir||-1;
      const getVal=r=>{
        if(sk==='at'||sk==='no')return r.at||0;
        if(sk==='date')return r.date||'';
        if(sk==='time')return r.time||'';
        if(sk==='confirmed')return confirmedL(r);
        if(sk==='cost')return cost(r);
        if(sk==='req')return r.reqF;
        if(sk==='distance')return r.distance;
        if(sk==='kml')return r.kmL;
        if(sk==='mileage')return r.newM!=null?r.newM:r.lastM;
        if(sk==='age')return r.status==='Pending'?(Date.now()/1000-r.at):-1;
        return (r[sk]||'').toString().toLowerCase();};
      const va=getVal(a),vb=getVal(b);
      if(va==null&&vb==null)return 0;
      if(va==null)return 1;
      if(vb==null)return -1;
      if(typeof va==='number'&&typeof vb==='number')return (va-vb)*sd;
      return String(va).localeCompare(String(vb),undefined,{numeric:true})*sd;});
}
let summaryRows=[];
function renderSummary(rows,counted,sum){
  const by=$('sumBy').value, labels={station:'Station',vehicle:'Vehicle',
    sender:'Request sender',approver:'Approver',status:'Status',date:'Date',group:'Fuel group',
    driver:'Driver',project:'Project'};
  $('summaryBox').querySelector('#summary').style.display=
    $('sumShow').checked?'':'none';
  $('summaryScope').textContent='— filtered: '+rows.length+' requests · by '+
    labels[by]+' · duplicates counted once in litres/cost';
  const active=[];
  if($('q').value)active.push('search “'+$('q').value+'”');
  for(const [id,,label] of DROPS){const p=picked(id);
    if(p.length)active.push(label+': '+p.join(', '));}
  if($('from').value||$('to').value)
    active.push('dates '+($('from').value||'…')+' → '+($('to').value||'…'));
  active.push('price K '+($('price').value||'34.45')+'/L');
  $('summaryFilters').textContent='Filters carried from Fuel live page '+
    '(change them in the bar above): '+(active.join(' · ')||'none');
  const veh={};
  for(const r of rows){const g=veh[r.vehicle||'—']||
    (veh[r.vehicle||'—']={name:r.vehicle||'—',requests:0,confirmed:0,cost:0,pending:0});
    g.requests++;if(r.status==='Pending')g.pending++;
    if(r.count!==0){g.confirmed+=r.confirmed||0;g.cost+=cost(r)||0;}}
  $('vehicleSummary').innerHTML=Object.values(veh)
    .sort((a,b)=>b.cost-a.cost).slice(0,8).map(g=>
    `<div class="card"><b>${esc(g.name)}</b><span>${g.requests} requests · `+
    `${num(g.confirmed)} L · K ${num(g.cost)}`+
    `${g.pending?' · ⏳ '+g.pending+' pending':''}</span></div>`).join('')||
    '<span class="sub">No vehicles match the filters</span>';
  const sta={}, staTotal=sum(counted,cost);
  for(const r of rows){const g=sta[r.station||'Unconfirmed']||
    (sta[r.station||'Unconfirmed']={name:r.station||'Unconfirmed',
      requests:0,confirmed:0,cost:0,pending:0});
    g.requests++;if(r.status==='Pending')g.pending++;
    if(r.count!==0){g.confirmed+=r.confirmed||0;g.cost+=cost(r)||0;}}
  $('stationSummary').innerHTML=Object.values(sta)
    .sort((a,b)=>b.cost-a.cost).slice(0,8).map(g=>
    `<div class="card"><b>${esc(g.name)}</b><span>${g.requests} requests · `+
    `${num(g.confirmed)} L · K ${num(g.cost)}`+
    `${staTotal?' · '+num(g.cost/staTotal*100,1)+'%':''}`+
    `${g.pending?' · ⏳ '+g.pending+' pending':''}</span></div>`).join('')||
    '<span class="sub">No stations match the filters</span>';
  const groups={};
  for(const r of rows){const k=r[by]||'—';
    const g=groups[k]||(groups[k]={name:k,requests:0,pending:0,approved:0,
      collected:0,duplicate:0,req:0,confirmed:0,cost:0,dist:0,lastF:0});
    g.requests++;g[r.status.toLowerCase()]=(g[r.status.toLowerCase()]||0)+1;
    if(r.count!==0){g.req+=r.reqF||0;g.confirmed+=r.confirmed||0;
      g.cost+=cost(r)||0;g.dist+=r.distance||0;g.lastF+=r.lastF||0;}}
  const totalCost=sum(counted,cost), totalConf=sum(counted,r=>r.confirmed);
  summaryRows=Object.values(groups).map(g=>Object.assign(g,{
    share:totalCost?g.cost/totalCost*100:0,
    kmL:g.lastF>0?g.dist/g.lastF:null}));
  const sort=$('sumSort').value;
  summaryRows.sort((a,b)=>sort==='name'?a.name.localeCompare(b.name):
    (b[sort]||0)-(a[sort]||0));
  const top=+$('sumTop').value;
  const shown=top?summaryRows.slice(0,top):summaryRows;
  const tot={requests:rows.length,
    pending:rows.filter(r=>r.status==='Pending').length,
    approved:rows.filter(r=>r.status==='Approved').length,
    collected:rows.filter(r=>r.status==='Collected').length,
    duplicate:rows.filter(r=>r.status==='Duplicate').length,
    req:sum(counted,r=>r.reqF),confirmed:totalConf,cost:totalCost};
  const line=(g,bold)=>`<tr${bold?' class="subtotal"':''}><td>${esc(g.name)}</td>
    <td class="num">${g.requests}</td><td class="num">${g.pending||0}</td>
    <td class="num">${g.approved||0}</td><td class="num">${g.collected||0}</td>
    <td class="num">${g.duplicate||0}</td><td class="num">${num(g.req)}</td>
    <td class="num">${num(g.confirmed)}</td><td class="num">K ${num(g.cost)}</td>
    <td class="num">${g.share==null?'100':num(g.share,1)}%</td>
    <td class="num">${num(g.kmL)}</td></tr>`;
  $('summary').innerHTML=shown.length?`<table><thead><tr><th>${labels[by]}</th>
    <th class="num">Requests</th><th class="num">Pending</th>
    <th class="num">Approved</th><th class="num">Collected</th>
    <th class="num">Duplicate</th><th class="num">Req L</th>
    <th class="num">Confirmed L</th><th class="num">Cost</th>
    <th class="num">Share</th><th class="num">KM/L</th></tr></thead><tbody>`+
    shown.map(g=>line(g)).join('')+
    line(Object.assign({name:'TOTAL (filtered)'},tot),true)+
    '</tbody></table>'+(top&&summaryRows.length>top?
    `<div class="sub">Showing top ${top} of ${summaryRows.length} — TOTAL is all filtered rows</div>`:'')
    :'<span class="sub">No rows match the filters</span>';
}
const cardPrev={};
function animateCards(){
  const reduce=matchMedia('(prefers-reduced-motion: reduce)').matches;
  document.querySelectorAll('#cards b[data-count]').forEach((el,i)=>{
    const to=parseFloat(el.dataset.count),dec=+el.dataset.dec;
    const from=cardPrev[i]??0;cardPrev[i]=to;
    const show=v=>el.textContent=el.dataset.pre+num(v,dec)+el.dataset.suf;
    if(reduce||from===to){show(to);return;}
    const t0=performance.now(),dur=600;
    const step=t=>{const k=Math.min(1,(t-t0)/dur);
      show(from+(to-from)*(1-Math.pow(1-k,3)));
      if(k<1)requestAnimationFrame(step);};
    requestAnimationFrame(step);});}
/* fix545: row detail as arranged cards, not one text block. */
function detailHtml(r){
  const field=(l,v)=>v?`<div class="dfield"><span>${l}</span><b>${esc(v)}</b></div>`:'';
  const notes=(r.notes||'').split('; ').filter(Boolean);
  const vouchers=(r.voucher||'').split('\n---\n').filter(Boolean);
  return `<div class="detailwrap">
  <div class="dgrid">${field('Fuel group',r.group)}${field('Project',r.project)}${field('Region',r.region)}${field('Vehicle',r.vehicle)}${field('Station',r.station)}${field('Status',r.status)}</div>
  ${r.dupReason?`<div class="dbox dupbox"><h4>⚠ Duplicate</h4><p>${esc(r.dupReason)}</p></div>`:''}
  ${notes.length?`<div class="dbox"><h4>Notes</h4><ul>${notes.map(n=>`<li>${esc(n)}</li>`).join('')}</ul></div>`:''}
  ${r.approval?`<div class="dbox"><h4>Approval · ${esc(r.approvalTime)} · ${esc(r.approver)}</h4><p class="dmono">${esc(r.approval)}</p></div>`:''}
  ${vouchers.map((v,i)=>`<div class="dbox otpbox"><h4>🎫 OTP / Voucher${vouchers.length>1?' '+(i+1)+' of '+vouchers.length:''}</h4><p class="dmono">${esc(v)}</p></div>`).join('')}
  </div>`;
}
function render(){
  dropLabels();
  localStorage.setItem('fuel-filters',JSON.stringify(Object.assign(
    Object.fromEntries(['q','from','to','price'].map(id=>[id,$(id).value])),
    Object.fromEntries(DROPS.map(([id])=>[id,picked(id)])),
    {groupDate:$('groupDate').checked,sumBy:$('sumBy').value,
    sumSort:$('sumSort').value,sumTop:$('sumTop').value,
    sumShow:$('sumShow').checked,page:currentPage})));
  const rows=filtered(), counted=rows.filter(r=>r.count!==0);
  const today=new Date().toISOString().slice(0,10), month=today.slice(0,7);
  const sum=(list,f)=>list.reduce((a,r)=>a+(f(r)||0),0);
  /* fix542: animated totals - count up from the previous
     value on each render (instant with reduced motion). */
  const card=(v,l,pre='',suf='',dec=2)=>v==null||!isFinite(v)?
    `<div class="card"><b>—</b><span>${l}</span></div>`:
    `<div class="card"><b data-count="${v}" data-pre="${pre}" data-suf="${suf}" data-dec="${dec}">${pre}${num(v,dec)}${suf}</b><span>${l}</span></div>`;
  $('cards').innerHTML=
    card(sum(counted.filter(r=>r.date===today),r=>r.confirmed),'Today confirmed','',' L')+
    card(sum(counted.filter(r=>r.date===today),cost),'Today cost','K ')+
    card(sum(counted.filter(r=>r.date.startsWith(month)),r=>r.confirmed),'Month confirmed','',' L')+
    card(sum(counted.filter(r=>r.date.startsWith(month)),cost),'Month cost','K ')+
    card(DATA.filter(r=>r.status==='Pending').length,'Pending','','',0)+
    card(DATA.filter(r=>r.status==='Duplicate').length,'Duplicates','','',0);
  const pend=DATA.filter(r=>r.status==='Pending');
  const oldest=pend.length?Math.max(...pend.map(r=>Date.now()/1000-r.at))/3600:0;
  const dist=sum(counted,r=>r.distance), lastF=sum(counted,r=>r.lastF);
  $('cards').innerHTML+=card(pend.length?oldest:null,'Oldest pending','','h',1)+
    card(lastF>0?dist/lastF:null,'Consumption (filtered)','',' km/L');
  animateCards();
  $('charts').innerHTML=
    bars('Confirmed litres by station',groupSum(counted,'station',r=>r.confirmed))+
    bars('Confirmed litres by vehicle',groupSum(counted,'vehicle',r=>r.confirmed))+
    bars('Cost K by day',groupSum(counted,'date',cost).sort((a,b)=>a[0]<b[0]?-1:1).slice(-14))+
    bars('Pending by sender',groupSum(pend,'sender',()=>1));
  $('totals').textContent=`Showing ${rows.length} of ${DATA.length} · `+
    `confirmed ${num(sum(counted,r=>r.confirmed))} L · cost K ${num(sum(counted,cost))} `+
    `(duplicates counted once)`;
  renderSummary(rows,counted,sum);
  const rowHtml=(r,i)=>`<tr class="row${r.status==='Duplicate'?' dup':''}" data-i="${i}">
    <td class="no">${i+1}</td>
    <td class="selc"><input type="checkbox" class="sel" data-i="${i}"></td>
    <td>${esc(r.date)}</td><td data-col="time">${esc(r.time)}</td><td>${esc(r.vehicle)}</td>
    <td data-col="group">${esc(r.group)}</td><td data-col="driver">${esc(r.driver)}</td><td data-col="sender">${esc(r.sender)}</td>
    <td data-col="approver">${esc(r.approver)}${r.approvalTime?`<br><small>${esc(r.approvalTime)}</small>`:''}</td>
    <td data-col="project">${esc(r.project)}</td><td data-col="region">${esc(r.region)}</td>
    <td data-col="mileage">${num(r.lastM,0)} → ${num(r.newM,0)}</td>
    <td data-col="distance" class="num">${num(r.distance,0)}</td>
    <td data-col="req" class="num">${num(r.reqF)}</td>
    <td class="num">${num(confirmedL(r))}</td><td data-col="station"><span class="stn stn-${esc((r.station||'Unconfirmed').split(' ')[0])}">${esc(r.station)}</span></td>
    <td data-col="cost" class="num">${num(cost(r))}<br><small>${esc(r.costType)}</small></td>
    <td data-col="kml" class="num">${num(r.kmL)}</td>
    <td data-col="age" class="${r.status==='Pending'&&(Date.now()/1000-r.at)>86400?'old':''}">${age(r)}</td>
    <td><span class="st ${r.status}">${r.status}</span>
    ${r.dupReason?`<br><small>${esc(r.dupReason)}</small>`:''}</td></tr>
    <tr class="detail${r.status==='Duplicate'?' dup':''}" id="d${i}" hidden><td colspan="20">${detailHtml(r)}</td></tr>`;
  if($('groupDate').checked){
    const dates=[...new Set(rows.map(r=>r.date))].sort().reverse();
    $('body').innerHTML=dates.map(date=>{
      const day=rows.map((r,i)=>[r,i]).filter(([r])=>r.date===date);
      const dayCounted=day.map(([r])=>r).filter(r=>r.count!==0);
      const head=`<tr class="subtotal"><td colspan="20">📅 ${esc(date)} · `+
        `${day.length} requests · confirmed ${num(sum(dayCounted,r=>r.confirmed))} L · `+
        `requested ${num(sum(dayCounted,r=>r.reqF))} L · cost K ${num(sum(dayCounted,cost))} · `+
        `pending ${day.filter(([r])=>r.status==='Pending').length}</td></tr>`;
      return head+day.map(([r,i])=>rowHtml(r,i)).join('');
    }).join('');
  }else{
    $('body').innerHTML=rows.map(rowHtml).join('');
  }
  applyCols();updateSel();
  document.querySelectorAll('tr.row').forEach(tr=>tr.onclick=e=>{
    if(e.target.classList.contains('sel'))return;
    const d=$('d'+tr.dataset.i);d.hidden=!d.hidden;});
  document.querySelectorAll('.sel').forEach(c=>c.onchange=updateSel);
}
for(const id of ['q','from','to','price'])
  $(id).addEventListener('input',render);
document.querySelectorAll('[data-range]').forEach(b=>b.onclick=()=>{
  const now=new Date(),iso=d=>d.toISOString().slice(0,10),r=b.dataset.range;
  if(!r){$('from').value='';$('to').value='';}
  else if(r==='today'){$('from').value=iso(now);$('to').value=iso(now);}
  else if(r==='month'){$('from').value=iso(now).slice(0,7)+'-01';$('to').value=iso(now);}
  else{const d=new Date(now);d.setDate(d.getDate()-(+r-1));
    $('from').value=iso(d);$('to').value=iso(now);}
  render();});
$('clear').onclick=()=>{for(const id of ['q','from','to'])$(id).value='';
  /* fix542: never uncheck Columns - Clear resets filters,
     not the chosen fields. */
  document.querySelectorAll('details.drop:not(#drop-cols) input:checked')
    .forEach(i=>i.checked=false);render();};
$('print').onclick=()=>print();
$('now').onclick=()=>location.reload();
function selectedRows(){const rows=filtered();
  return [...document.querySelectorAll('.sel:checked')]
    .map(c=>rows[+c.dataset.i]).filter(Boolean);}
function updateSel(){$('selCount').textContent=
  selectedRows().length+' selected';
  document.querySelectorAll('tr.row').forEach(tr=>{
    const c=tr.querySelector('.sel');
    tr.classList.toggle('selected',!!(c&&c.checked));});}
$('selAll').onchange=e=>{document.querySelectorAll('.sel')
  .forEach(c=>c.checked=e.target.checked);updateSel();};
function downloadCsv(rows,name){
  const cols=['group','date','time','vehicle','driver','sender','project','region','station',
    'reqStation','lastM','newM','lastF','reqF','confirmed','cost','costType',
    'status','dupReason','distance','kmL','notes','approvalTime','approver','approval','voucher'];
  const cell=v=>'"'+String(v??'').replace(/"/g,'""')+'"';
  const text=[cols.join(',')].concat(rows.map(r=>
    cols.map(c=>cell(c==='cost'?cost(r):r[c])).join(','))).join('\n');
  const a=document.createElement('a');
  a.href=URL.createObjectURL(new Blob([text],{type:'text/csv'}));
  a.download=name;a.click();}
$('csvSel').onclick=()=>{const rows=selectedRows();
  if(!rows.length){alert('Select rows first');return;}
  downloadCsv(rows,'fuel-selected.csv');};
function currentFilters(){return Object.assign(
  Object.fromEntries(['q','from','to','price'].map(id=>[id,$(id).value])),
  Object.fromEntries(DROPS.map(([id])=>[id,picked(id)])),
  {groupDate:$('groupDate').checked,sumBy:$('sumBy').value,
   sumSort:$('sumSort').value,sumTop:$('sumTop').value,
   sumShow:$('sumShow').checked,page:currentPage});}
function applyFilters(v){for(const id of ['q','from','to','price'])
    if(v[id]!=null)$(id).value=v[id];
  $('groupDate').checked=!!v.groupDate;
  for(const id of ['sumBy','sumSort','sumTop'])
    if(v[id]!=null)$(id).value=v[id];
  if(v.sumShow!=null)$('sumShow').checked=!!v.sumShow;
  if(v.page)showPage(v.page);
  for(const [id] of DROPS){const chosen=new Set(v[id]||[]);
    $('drop-'+id).querySelectorAll('input').forEach(i=>
      i.checked=chosen.has(i.value));}
  render();}
function views(){return JSON.parse(localStorage.getItem('fuel-views')||'{}');}
function refreshViews(){$('views').innerHTML='<option value="">Saved views…</option>'+
  Object.keys(views()).sort().map(n=>`<option>${esc(n)}</option>`).join('');}
$('saveView').onclick=()=>{const name=$('viewName').value.trim();
  if(!name){alert('Type a view name first');return;}
  const v=views();v[name]=currentFilters();
  localStorage.setItem('fuel-views',JSON.stringify(v));refreshViews();
  $('views').value=name;};
$('views').onchange=()=>{const v=views()[$('views').value];
  if(v)applyFilters(v);};
$('delView').onclick=()=>{const name=$('views').value;if(!name)return;
  const v=views();delete v[name];
  localStorage.setItem('fuel-views',JSON.stringify(v));refreshViews();};
refreshViews();
function applyTheme(dark){document.body.classList.toggle('dark',dark);
  $('theme').textContent=dark?'☀ White':'🌙 Black';
  localStorage.setItem('fuel-theme',dark?'dark':'light');}
$('theme').onclick=()=>applyTheme(!document.body.classList.contains('dark'));
applyTheme(localStorage.getItem('fuel-theme')==='dark');
$('csv').onclick=()=>{downloadCsv(filtered(),'fuel.csv');};
$('sumCsv').onclick=()=>{if(!summaryRows.length){alert('No summary rows');return;}
  const cell=v=>'"'+String(v??'').replace(/"/g,'""')+'"';
  const head=['Group','Requests','Pending','Approved','Collected','Duplicate',
    'Req L','Confirmed L','Cost ZMW','Share %','KM/L'];
  const text=[head.join(',')].concat(summaryRows.map(g=>
    [g.name,g.requests,g.pending||0,g.approved||0,g.collected||0,g.duplicate||0,
     g.req,g.confirmed,g.cost,g.share,g.kmL].map(cell).join(','))).join('\n');
  const a=document.createElement('a');
  a.href=URL.createObjectURL(new Blob([text],{type:'text/csv'}));
  a.download='fuel-summary-'+$('sumBy').value+'.csv';a.click();};
showPage(currentPage);
render();
let stopped=localStorage.getItem('fuel-refresh')==='off';
/* Fix541: the saved page opens at once while the fresh merged
   page is still being built; reload quickly the first few
   times in this tab so newly followed groups appear in
   seconds, not after the 30s countdown. Then 30s as before. */
const loads=+(sessionStorage.getItem('fuel-loads')||0);
sessionStorage.setItem('fuel-loads',loads+1);
let left=loads<3?4:30;
function refreshLabel(){$('stop').textContent=stopped?'▶ Resume refresh':'⏸ Stop refresh';
  $('refreshState').innerHTML=stopped?'refresh stopped':
    'auto-refresh <span id="cd">'+left+'</span>s';}
$('stop').onclick=()=>{stopped=!stopped;left=30;
  localStorage.setItem('fuel-refresh',stopped?'off':'on');refreshLabel();};
refreshLabel();
setInterval(()=>{if(stopped)return;left--;
  const cd=$('cd');if(cd)cd.textContent=left;
  if(left<=0)location.reload();},1000);
</script>
<script>
/* fix546: v7 drop search, density/height/resizable columns,
   sortable headers - ported so exports keep them. */
(function () {
  function injectDropSearch(drop) {
    const menu = drop.querySelector('.menu');
    if (!menu || menu.querySelector('.drop-search')) return;

    const search = document.createElement('input');
    search.type = 'search';
    search.className = 'drop-search';
    search.placeholder = 'Search options…';
    search.autocomplete = 'off';

    search.addEventListener('click', (e) => e.stopPropagation());
    search.addEventListener('keydown', (e) => {
      if (e.key === 'Escape') {
        drop.removeAttribute('open');
      }
      e.stopPropagation();
    });

    search.addEventListener('input', () => {
      const term = search.value.trim().toLowerCase();
      menu.querySelectorAll('label').forEach((lbl) => {
        const text = lbl.textContent.toLowerCase();
        lbl.style.display = text.includes(term) ? 'block' : 'none';
      });
    });

    menu.prepend(search);
  }

  document.querySelectorAll('details.drop').forEach((drop) => {
    injectDropSearch(drop);

    drop.addEventListener('toggle', () => {
      if (drop.open) {
        document.querySelectorAll('details.drop[open]').forEach((other) => {
          if (other !== drop) other.removeAttribute('open');
        });
        injectDropSearch(drop);
        const search = drop.querySelector('.drop-search');
        if (search) {
          search.value = '';
          search.dispatchEvent(new Event('input'));
          setTimeout(() => search.focus(), 10);
        }
      }
    });
  });

  document.addEventListener('click', (e) => {
    document.querySelectorAll('details.drop[open]').forEach((drop) => {
      if (!drop.contains(e.target)) {
        drop.removeAttribute('open');
      }
    });
  });

  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape') {
      document.querySelectorAll('details.drop[open]').forEach((drop) => {
        drop.removeAttribute('open');
      });
    }
  });
})();


(function () {
  const table = document.querySelector('.tablewrap table');
  if (!table) return;
  const thead = table.querySelector('thead');
  const headerRow = thead ? thead.querySelector('tr') : null;
  if (!headerRow) return;

  const LS_WIDTHS = 'fuelLive_colWidths_v7'; /* fix548: drop any narrow widths saved under fix547 */
  const LS_DENSITY = 'fuelLive_rowDensity_v3';
  const LS_HEIGHT = 'fuelLive_tableHeight_v3';

  // 1. Add Density, Table Height, and Reset Widths controls to the toolbar
  const liveBar = document.querySelector('#pageLive .bar');
  if (liveBar && !document.getElementById('rowDensity')) {
    const wrap = document.createElement('span');
    wrap.className = 'table-size-controls';

    const dLabel = document.createElement('label');
    dLabel.style.fontSize = '12px';
    dLabel.textContent = 'Rows ';
    const dSel = document.createElement('select');
    dSel.id = 'rowDensity';
    dSel.innerHTML =
      '<option value="compact">Compact</option>' +
      '<option value="normal" selected>Normal</option>' +
      '<option value="comfortable">Comfortable</option>';
    dLabel.appendChild(dSel);

    const hLabel = document.createElement('label');
    hLabel.style.fontSize = '12px';
    hLabel.textContent = 'Height ';
    const hSel = document.createElement('select');
    hSel.id = 'tableHeight';
    hSel.innerHTML =
      '<option value="50vh">Short</option>' +
      '<option value="68vh" selected>Medium</option>' +
      '<option value="82vh">Tall</option>' +
      '<option value="none">Full</option>';
    hLabel.appendChild(hSel);

    const resetBtn = document.createElement('button');
    resetBtn.type = 'button';
    resetBtn.id = 'resetColWidths';
    resetBtn.textContent = 'Fit columns'; resetBtn.title = 'Auto-fit every column to its text';

    wrap.appendChild(dLabel);
    wrap.appendChild(hLabel);
    wrap.appendChild(resetBtn);
    liveBar.appendChild(wrap);

    const applyDensity = (val) => {
      document.body.classList.remove('density-compact', 'density-normal', 'density-comfortable');
      document.body.classList.add('density-' + val);
      dSel.value = val;
      try { localStorage.setItem(LS_DENSITY, val); } catch (e) {}
    };

    const tableWrap = document.querySelector('.tablewrap');
    const applyHeight = (val) => {
      if (tableWrap) {
        tableWrap.style.maxHeight = val === 'none' ? 'none' : val;
      }
      hSel.value = val;
      try { localStorage.setItem(LS_HEIGHT, val); } catch (e) {}
    };

    dSel.addEventListener('change', () => applyDensity(dSel.value));
    hSel.addEventListener('change', () => applyHeight(hSel.value));
    resetBtn.addEventListener('click', () => {
      try { localStorage.removeItem(LS_WIDTHS); } catch (e) {}
      table.style.tableLayout = 'auto';
      headerRow.querySelectorAll('th').forEach((th) => {
        th.style.width = '';
        th.style.minWidth = '';
        th.style.maxWidth = '';
      });
    });

    // Restore saved density & height
    try {
      const savedD = localStorage.getItem(LS_DENSITY) || 'normal';
      applyDensity(savedD);
      const savedH = localStorage.getItem(LS_HEIGHT) || '68vh';
      applyHeight(savedH);
    } catch (e) {
      applyDensity('normal');
      applyHeight('68vh');
    }
  }

  // 2. Make every column header draggable to resize + double-click to auto-fit
  const ths = Array.from(headerRow.querySelectorAll('th'));
  let savedWidths = {};
  try {
    savedWidths = JSON.parse(localStorage.getItem(LS_WIDTHS) || '{}') || {};
  } catch (e) {}

  function saveWidths() {
    const out = {};
    ths.forEach((th, idx) => {
      const key = th.getAttribute('data-col') || ('idx_' + idx);
      if (th.style.width) out[key] = th.style.width;
    });
    try { localStorage.setItem(LS_WIDTHS, JSON.stringify(out)); } catch (e) {}
  }

  // Apply saved widths if present
  if (Object.keys(savedWidths).length > 0) {
    table.style.tableLayout = 'fixed';
    ths.forEach((th, idx) => {
      const key = th.getAttribute('data-col') || ('idx_' + idx);
      if (savedWidths[key]) {
        th.style.width = savedWidths[key];
      }
    });
  }

  ths.forEach((th, idx) => {
    const resizer = document.createElement('div');
    resizer.className = 'col-resizer';
    resizer.title = 'Drag to resize column (double-click to reset)';
    th.appendChild(resizer);

    resizer.addEventListener('click', (e) => e.stopPropagation());
    resizer.addEventListener('dblclick', (e) => {
      e.stopPropagation();
      th.style.width = '';
      saveWidths();
    });

    resizer.addEventListener('mousedown', (e) => {
      e.preventDefault();
      e.stopPropagation();

      // Lock current rendered widths before switching to fixed layout
      if (table.style.tableLayout !== 'fixed') {
        ths.forEach((h) => {
          h.style.width = Math.max(40, Math.round(h.getBoundingClientRect().width)) + 'px';
        });
        table.style.tableLayout = 'fixed';
      }

      const startX = e.pageX;
      const startW = th.getBoundingClientRect().width;
      resizer.classList.add('resizing');
      document.body.style.cursor = 'col-resize';

      function onMove(ev) {
        const newW = Math.max(42, Math.round(startW + (ev.pageX - startX)));
        th.style.width = newW + 'px';
      }

      function onUp() {
        resizer.classList.remove('resizing');
        document.body.style.cursor = '';
        document.removeEventListener('mousemove', onMove);
        document.removeEventListener('mouseup', onUp);
        saveWidths();
      }

      document.addEventListener('mousemove', onMove);
      document.addEventListener('mouseup', onUp);
    });
  });
})();


(function () {
  window.__sortKey = 'at';
  window.__sortDir = -1;
  document.querySelectorAll('th[data-sort]').forEach((th) => {
    th.title = 'Click to sort ascending / descending';
    th.addEventListener('click', (e) => {
      if (e.target.classList.contains('col-resizer')) return;
      const key = th.getAttribute('data-sort');
      if (window.__sortKey === key) {
        window.__sortDir = -window.__sortDir;
      } else {
        window.__sortKey = key;
        window.__sortDir = 1;
      }
      document.querySelectorAll('th[data-sort]').forEach((h) => {
        h.classList.remove('sort-asc', 'sort-desc');
      });
      th.classList.add(window.__sortDir === 1 ? 'sort-asc' : 'sort-desc');
      if (typeof render === 'function') render();
    });
  });
})();
</script></body></html>"##;

#[cfg(test)]
mod tests {
    use super::*;

    fn message(at: i64, sender: &str, text: &str) -> FuelMessage {
        FuelMessage {
            group: "Fuel A".to_owned(),
            sent_at: at,
            sender: sender.to_owned(),
            text: text.to_owned(),
        }
    }

    #[test]
    fn request_approval_and_puma_template_match() {
        let rows = build_rows(&[
            message(
                1_700_000_000,
                "Driver",
                "Plate Number: ABC 1234\nDriver: John\nLast mileage: 1000\nNew mileage: 1300\nLast fuel: Diesel 30\nNew fuel: Diesel 40\nProject: MTN\nStation: Puma",
            ),
            message(1_700_003_600, "Boss", "Approved 35L"),
            message(
                1_700_007_200,
                "Station",
                "PUMA Energy voucher\nLicense plate ABC1234\nAmount K1,205.75\nVoucher #123",
            ),
        ]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].vehicle, "ABC 1234");
        assert_eq!(rows[0].confirmed, Some(35.0));
        assert_eq!(rows[0].auths[0].amount, Some(1205.75));
        let bytes = fuel_xlsx(&[message(
            1_700_000_000,
            "Driver",
            "Plate: ABC 1234\nNew mileage: 1300\nNew fuel: 40",
        )])
        .unwrap();
        assert!(bytes.len() > 1_000);
    }

    #[test]
    fn old_new_mileage_variants_give_distance() {
        // Boss BAC 778: "Old mileage :140758" / "New mileage:141044".
        let rows = build_rows(&[message(
            1_700_000_000,
            "Mr Muma Collins",
            "FUEL REQUEST\nPlate No : BAC 778\nVehicle Model: Hilux\nFuel Type: Diesel\nProject: HUAWEI\nOld mileage :140758\nNew mileage:141044\nOld fuel:40L\nNew fuel:30L\nOld date: 28/12/26\nNew date:30/12/26\nFilling station: Karan Solwezi",
        )]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].vehicle, "BAC 778");
        assert_eq!(rows[0].last_m, Some(140_758.0));
        assert_eq!(rows[0].new_m, Some(141_044.0));
        assert_eq!(rows[0].new_m.unwrap() - rows[0].last_m.unwrap(), 286.0);
        assert_eq!(rows[0].last_f, Some(40.0));
        assert_eq!(rows[0].req_f, Some(30.0));
        let html = fuel_html("Fuel", &[message(
            1_700_000_000,
            "Mr Muma Collins",
            "Plate No : BAC 778\nOld mileage :140,758\nNew mileage:141,044\nOld fuel:40L\nNew fuel:30L",
        )]);
        assert!(html.contains("140758"), "old mileage in page data");
        assert!(html.contains("\"distance\":286.0"), "distance 286 in page data");
    }

    #[test]
    fn meru_template_litres_win_over_approval() {
        let rows = build_rows(&[
            message(
                1_700_000_000,
                "Driver",
                "Plate: XYZ 999\nNew mileage: 500\nNew fuel: 50",
            ),
            message(1_700_003_600, "Boss", "Approved 45L"),
            message(
                1_700_007_200,
                "Station",
                "Dear Customer, 123456 use at MERU stations, vehicle XYZ999, fuel for 42 Ltrs",
            ),
        ]);
        assert_eq!(rows[0].confirmed, Some(42.0));
    }

    #[test]
    fn fuel_html_dashboard_carries_rows_and_tools() {
        let html = fuel_html("Fuel <Group>", &[message(
            1_700_000_000,
            "Driver",
            "Plate: ABC 1234\nNew mileage: 1300\nNew fuel: 40",
        )]);
        assert!(html.contains("Fuel &lt;Group&gt;"));
        assert!(html.contains("ABC 1234"));
        assert!(html.contains("Pending"));
        assert!(html.contains("Export CSV"));
        assert!(html.contains("auto-refresh"));
        assert!(html.contains("Stop refresh"));
        assert!(html.contains("Request sender"));
        assert!(html.contains("Approver"));
        assert!(html.contains("drop-approver"));
        assert!(html.contains("📅 From"));
        assert!(html.contains("Saved views"));
        assert!(html.contains("Export selected CSV"));
        assert!(html.contains("Pending age"));
        assert!(html.contains("dupReason"));
        assert_eq!(status_color("Pending"), "FFE699");
        assert_eq!(status_color("Duplicate"), "FFC7CE");
        assert!(html.contains("tr.row.dup td"));
        assert!(html.contains("body.dark tr.row.dup td"));
        assert!(html.contains("dup':''"));
        assert!(html.contains("Group by date"));
        assert!(html.contains("Summary"));
        assert!(html.contains("sumBy"));
        assert!(html.contains("Export summary CSV"));
        assert!(html.contains("Vehicle Summary"));
        assert!(html.contains("Station Summary"));
        assert!(html.contains("white/black grid"));
        assert!(html.contains("<th data-sort=\"no\">NO.</th>"));
        assert!(html.contains("stationSummary"));
        assert!(html.contains("Station / Vehicle Summary"));
        assert!(html.contains("pageSummary"));
        assert!(html.contains("tabSummary"));
        assert!(html.contains("#summary"));
        assert!(html.contains("summaryFilters"));
        assert!(html.contains("drop-group"));
        assert!(html.contains("Check all"));
        assert!(html.contains("Fuel group"));
        assert!(html.contains("dark theme colour touches"));
        assert!(fuel_page_path("Huawei MS / Fuel").ends_with("Huawei MS _ Fuel - Fuel live.html"));
        assert!(fuel_all_page_path().ends_with("All fuel groups - Fuel live.html"));
        let (title, all) = fuel_follow(
            "Fuel A",
            &[message(
                1_700_000_000,
                "Driver",
                "Plate: ABC 1234\nNew mileage: 1300\nNew fuel: 40",
            )],
            None,
        );
        assert_eq!(title, "Fuel A");
        assert_eq!(all.len(), 1);
        // Fix541: persisted follow registry round-trips.
        let groups = vec![
            FuelGroupSource {
                title: "Fuel A".to_owned(),
                store: "C:\\data\\messages.db".into(),
                addresses: vec!["111@g.us".to_owned()],
                you: "You".to_owned(),
            },
            FuelGroupSource {
                title: "Fuel B".to_owned(),
                store: "C:\\data\\messages.db".into(),
                addresses: vec!["222@g.us".to_owned()],
                you: "You".to_owned(),
            },
        ];
        let back = parse_fuel_registry(&fuel_registry_text(&groups));
        assert_eq!(back.len(), 2);
        assert_eq!(back[1].title, "Fuel B");
        assert_eq!(back[1].addresses, vec!["222@g.us".to_owned()]);
        assert!(html.contains("fuel-loads"));
        // Fix542: all fields back, more columns, offline polish.
        assert!(html.contains("fuel-cols-v2"));
        assert!(html.contains("Show all columns"));
        assert!(html.contains("details.drop:not(#drop-cols)"));
        assert!(html.contains("data-col=\"project\""));
        assert!(html.contains("data-col=\"region\""));
        // Fix547: columns fit text, detail fits visible width.
        // Fix548: minimum widths, no vertical letters.
        assert!(html.contains("fuelLive_colWidths_v7"));
        assert!(html.contains("min-width:150px!important;width:160px"));
        assert!(html.contains("Fit columns"));
        assert!(html.contains("calc(100vw - 64px)"));
        assert!(html.contains("data-col=\"distance\""));
        assert!(html.contains("animateCards"));
        assert!(html.contains("tablewrap"));
        // Fix545: Multiple OTP Sent label, detail cards.
        assert!(html.contains("detailHtml"));
        assert!(html.contains("data-sort"));
        assert!(html.contains("rowDensity"));
        assert!(html.contains("confirmedL"));
        assert!(html.contains("detailwrap"));
        assert!(html.contains("otpbox"));
        assert!(!html.contains("Multiple / Unresolved"));
        assert!(!html.contains("https://cdn"));
    }

    #[test]
    fn saved_fuel_page_folder_seeds_its_group() {
        // Fix543: a group exported before the registry existed
        // is seeded from its saved page folder, matched to the
        // one chat whose subject lands in that folder.
        let chats = vec![
            (
                "111@g.us".to_owned(),
                "Huawei MS , Fuel Requests".to_owned(),
            ),
            (
                "222@g.us".to_owned(),
                "Multi Project Vehicle Refueling".to_owned(),
            ),
        ];
        let folder = fuel_folder("Huawei MS , Fuel Requests");
        let found = fuel_folder_match(&folder, &chats).unwrap();
        assert_eq!(found.0, "111@g.us");
        // No chat, and two chats landing in one folder, seed
        // nothing rather than guessing the group.
        assert!(fuel_folder_match("No Such Group", &chats).is_none());
        let twins = vec![
            ("111@g.us".to_owned(), "Fuel / A".to_owned()),
            ("222@g.us".to_owned(), "Fuel _ A".to_owned()),
        ];
        assert!(fuel_folder_match(&fuel_folder("Fuel / A"), &twins).is_none());
    }

    #[test]
    fn duplicate_otp_copy_is_the_confirmed_one() {
        // Fix529: same request sent twice, OTP on one copy only.
        // That copy is Collected/counted; the other is Duplicate.
        let request = "Plate: BLA 7217\nNew mileage: 2000\nNew fuel: 50";
        let rows = build_rows(&[
            message(1_700_000_000, "Driver", request),
            message(1_700_000_180, "Driver", request),
            message(1_700_003_600, "Boss", "Approved 50L"),
            message(
                1_700_007_200,
                "Station",
                "Dear Customer, 123456 use at MERU stations, vehicle BLA7217, fuel for 50 Ltrs",
            ),
        ]);
        assert_eq!(rows.len(), 2);
        let counted: Vec<&Row> = rows.iter().filter(|row| row.count != 0).collect();
        assert_eq!(counted.len(), 1);
        assert!(!counted[0].auths.is_empty(), "OTP copy must be the counted one");
        assert!(counted[0].approval.is_some());
        let duplicate = rows.iter().find(|row| row.count == 0).unwrap();
        assert!(duplicate.auths.is_empty());
        assert!(
            duplicate
                .notes
                .iter()
                .any(|note| note.contains("no OTP on this copy"))
        );
    }

    #[test]
    fn orphan_otp_copy_is_collected_not_duplicate() {
        // Fix531: BLA 7217 -- Puma voucher copies with no matched
        // request row stood orphan count=0, so even the K1,909
        // OTP copy showed Duplicate. The amount copy counts once.
        let rows = build_rows(&[
            message(
                1_700_000_000,
                "Station",
                "PUMA Energy voucher\nLicense plate BLA7217\nVoucher #1",
            ),
            message(
                1_700_000_180,
                "Station",
                "PUMA Energy voucher\nLicense plate BLA7217\nVoucher #2",
            ),
            message(
                1_700_000_360,
                "Station",
                "PUMA Energy voucher\nLicense plate BLA7217\nAmount K1,909\nVoucher #3",
            ),
        ]);
        assert_eq!(rows.len(), 3);
        let counted: Vec<&Row> = rows.iter().filter(|row| row.count != 0).collect();
        assert_eq!(counted.len(), 1);
        assert_eq!(counted[0].auths[0].amount, Some(1909.0));
        assert!(
            counted[0]
                .notes
                .iter()
                .any(|note| note.contains("counted as Collected"))
        );
        assert_eq!(rows.iter().filter(|row| row.count == 0).count(), 2);
        // A lone orphan OTP is Collected too, never Duplicate.
        let rows = build_rows(&[message(
            1_700_000_000,
            "Station",
            "PUMA Energy voucher\nLicense plate BLA7217\nAmount K1,909",
        )]);
        assert_eq!(rows[0].count, 1);
    }

    #[test]
    fn no_otp_copy_not_collected_beside_otp_copy() {
        // Fix533: BLA 7217 -- 10:29 amount copy Collected, but
        // the 10:26 no-amount/no-OTP copy also stood Collected
        // (separate cluster/group winner). Only OTP copy counts.
        let mut no_otp = message(
            1_700_000_000,
            "Station",
            "PUMA Energy voucher\nLicense plate BLA7217\nVoucher #1",
        );
        no_otp.group = "Fuel B".to_owned();
        let rows = build_rows(&[
            no_otp,
            message(
                1_700_000_180,
                "Station",
                "PUMA Energy voucher\nLicense plate BLA7217\nAmount K1,909\nVoucher #2",
            ),
        ]);
        assert_eq!(rows.len(), 2);
        let counted: Vec<&Row> = rows.iter().filter(|row| row.count != 0).collect();
        assert_eq!(counted.len(), 1);
        assert_eq!(counted[0].auths[0].amount, Some(1909.0));
        let duplicate = rows.iter().find(|row| row.count == 0).unwrap();
        assert!(
            duplicate
                .notes
                .iter()
                .any(|note| note.contains("no OTP on this copy"))
        );
    }
}
