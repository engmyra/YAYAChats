//! Contact notes and follow-ups, kept on this computer only in
//! `crm.conf` beside `chats.db`: free-text notes, colored tags,
//! company/role/site lines, a follow-up date, and a "remind me if they
//! do not reply in X days" timer that starts at my last outgoing
//! message to the chat and is cancelled by their reply. Nothing here
//! is synced to the phone or to WhatsApp.

use std::collections::HashMap;
use std::path::Path;

use natizap_protocol::ChatId;

const DAY: i64 = 24 * 60 * 60;

/// A colored tag on a contact, as the profile panel shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrmTag {
    /// What the tag says.
    pub name: String,
    /// A key of `natizap_ui::theme::LABEL_COLORS`.
    pub color: String,
}

/// Everything kept about one contact, as the profile panel edits it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CrmEntry {
    /// Free-text notes.
    pub notes: String,
    /// Colored tags.
    pub tags: Vec<CrmTag>,
    /// Where they work.
    pub company: String,
    /// What they do there.
    pub role: String,
    /// Their site, office or place.
    pub site: String,
    /// When to follow up, in Unix seconds, when a date was picked.
    pub follow_up_at: Option<i64>,
    /// Remind me when they have not replied this many days after my
    /// last outgoing message, when armed.
    pub no_reply_days: Option<u32>,
    /// My last outgoing message to them that natizap saw, in Unix
    /// seconds; the no-reply timer counts from it.
    pub last_outgoing_at: Option<i64>,
}

/// What a search found in the notes kept about a chat (fix458): which
/// field answered, and its words on one line, so the row can say
/// `Note: …` instead of showing the chat with no reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrmHit {
    /// The field that answered: "Note", "Tag", "Company", "Role" or "Site".
    pub label: &'static str,
    /// That field's words, breaks folded to spaces.
    pub line: String,
}

impl CrmEntry {
    /// Whether nothing at all is kept: no words and no follow-up.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.notes.trim().is_empty()
            && self.tags.is_empty()
            && self.company.trim().is_empty()
            && self.role.trim().is_empty()
            && self.site.trim().is_empty()
            && self.follow_up_at.is_none()
            && self.no_reply_days.is_none()
    }
}

/// One follow-up waiting, for the chat list's Follow-ups filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FollowUp {
    /// The chat to follow up, by the address it was kept under.
    pub chat: ChatId,
    /// When it falls due, in Unix seconds.
    pub due_at: i64,
    /// It is a no-reply timer rather than a picked date.
    pub no_reply: bool,
}

/// A follow-up fell due: the binary hands it to the account's
/// `Notifier::remind`, so it shows as a desktop notification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FollowUpDue {
    /// The chat to follow up.
    pub chat: ChatId,
    /// What the notification says.
    pub summary: String,
}

/// One contact's record: the entry, plus the timer's own state.
#[derive(Debug, Clone, Default)]
struct Record {
    entry: CrmEntry,
    /// When the no-reply timer was armed, in Unix seconds: it counts
    /// from here when no outgoing message has been seen yet.
    armed_at: Option<i64>,
    /// Snoozed until this Unix second, when snoozed from the list.
    snooze_until: Option<i64>,
    /// The due moment already notified about, so it rings once.
    notified_for: Option<i64>,
}

impl Record {
    /// When this record falls due, in Unix seconds, when it does.
    fn due_at(&self) -> Option<i64> {
        let no_reply = self.entry.no_reply_days.map(|days| {
            let from = self
                .entry
                .last_outgoing_at
                .or(self.armed_at)
                .unwrap_or_default();
            from + i64::from(days) * DAY
        });
        let due = [self.entry.follow_up_at, no_reply]
            .into_iter()
            .flatten()
            .min()?;
        Some(match self.snooze_until {
            Some(until) => due.max(until),
            None => due,
        })
    }
}

/// Every contact's notes and follow-ups, and when each chat last heard
/// from me or from them, so a no-reply timer can be armed and a reply
/// can cancel it.
#[derive(Debug, Default)]
pub(crate) struct CrmBook {
    records: HashMap<ChatId, Record>,
    /// Last outgoing and incoming message seen per chat, in Unix
    /// seconds, for chats with or without notes yet.
    seen: HashMap<ChatId, (Option<i64>, Option<i64>)>,
}

impl CrmBook {
    /// Reads `path`; a missing or unreadable file is nothing kept yet.
    pub(crate) fn load(path: &Path) -> Self {
        let mut book = Self::default();
        let Ok(text) = std::fs::read_to_string(path) else {
            return book;
        };
        for line in text.lines() {
            let parts: Vec<&str> = line.split('\t').collect();
            match parts.first().copied() {
                Some("seen") if parts.len() == 4 => {
                    book.seen
                        .insert(ChatId::new(parts[1]), (number(parts[2]), number(parts[3])));
                }
                Some("crm") if parts.len() == 12 => {
                    let chat = ChatId::new(parts[1]);
                    let last_outgoing_at = book.seen.get(&chat).and_then(|(outgoing, _)| *outgoing);
                    book.records.insert(
                        chat,
                        Record {
                            entry: CrmEntry {
                                notes: unescape(parts[2]),
                                company: unescape(parts[3]),
                                role: unescape(parts[4]),
                                site: unescape(parts[5]),
                                follow_up_at: number(parts[6]),
                                no_reply_days: number(parts[7])
                                    .and_then(|days| u32::try_from(days).ok())
                                    .filter(|days| *days > 0),
                                last_outgoing_at,
                                tags: tags(parts[11]),
                            },
                            armed_at: number(parts[8]),
                            snooze_until: number(parts[9]),
                            notified_for: number(parts[10]),
                        },
                    );
                }
                _ => {}
            }
        }
        book
    }

    /// Writes everything to `path`.
    pub(crate) fn save(&self, path: &Path) {
        let mut text = String::from("v1\n");
        let mut seen: Vec<_> = self.seen.iter().collect();
        seen.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
        for (chat, (outgoing, incoming)) in seen {
            text.push_str(&format!(
                "seen\t{}\t{}\t{}\n",
                chat.as_str(),
                stamp(*outgoing),
                stamp(*incoming)
            ));
        }
        let mut records: Vec<_> = self.records.iter().collect();
        records.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
        for (chat, record) in records {
            let entry = &record.entry;
            let tags: Vec<String> = entry
                .tags
                .iter()
                .map(|tag| format!("{}:{}", escape(&tag.name), tag.color))
                .collect();
            text.push_str(&format!(
                "crm\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                chat.as_str(),
                escape(&entry.notes),
                escape(&entry.company),
                escape(&entry.role),
                escape(&entry.site),
                stamp(entry.follow_up_at),
                entry
                    .no_reply_days
                    .map_or_else(|| "-".to_owned(), |days| days.to_string()),
                stamp(record.armed_at),
                stamp(record.snooze_until),
                stamp(record.notified_for),
                tags.join(";"),
            ));
        }
        if let Err(error) = std::fs::write(path, text) {
            tracing::warn!(%error, path = %path.display(), "could not keep the contact notes");
        }
    }

    /// The entry kept under any of `addresses`, with the last outgoing
    /// message any of them saw.
    pub(crate) fn entry_for(&self, addresses: &[ChatId]) -> Option<CrmEntry> {
        let mut entry = addresses
            .iter()
            .find_map(|chat| self.records.get(chat))
            .map(|record| record.entry.clone())?;
        entry.last_outgoing_at = addresses
            .iter()
            .filter_map(|chat| self.seen.get(chat).and_then(|(outgoing, _)| *outgoing))
            .max()
            .or(entry.last_outgoing_at);
        Some(entry)
    }

    /// Keeps `entry` under `chat`, armed at `now` when its no-reply
    /// timer is new or changed; an empty entry is forgotten.
    /// Moves everything kept for the chats in `moves` onto the address
    /// each moved to, so a note or a tag written while a chat was known
    /// by its LID address follows the chat to its phone number. Nothing
    /// is overwritten where the phone number already has data: the notes
    /// are joined with the phone number's first, the tags are united with
    /// the phone number's first, company, role and site keep the phone
    /// number's own words and take the moved ones only where they are
    /// empty, a follow-up keeps whichever falls due first, the no-reply
    /// timer keeps the shorter wait, and the last outgoing message keeps
    /// the later one. Returns the chats something was moved for; running
    /// it again after a move finds nothing left to do.
    pub(crate) fn move_chats(&mut self, moves: &[(ChatId, ChatId)]) -> Vec<(ChatId, ChatId)> {
        let mut moved: Vec<(ChatId, ChatId)> = Vec::new();
        for (from, to) in moves {
            if from == to {
                continue;
            }
            let mut touched = false;
            if let Some(record) = self.records.remove(from) {
                let target = self.records.entry(to.clone()).or_default();
                merge_entry(&mut target.entry, record.entry);
                target.armed_at = target.armed_at.or(record.armed_at);
                target.snooze_until = target.snooze_until.or(record.snooze_until);
                target.notified_for = target.notified_for.or(record.notified_for);
                touched = true;
            }
            if let Some(seen) = self.seen.remove(from) {
                let target = self.seen.entry(to.clone()).or_default();
                target.0 = later(target.0, seen.0);
                target.1 = later(target.1, seen.1);
                touched = true;
            }
            if touched {
                moved.push((from.clone(), to.clone()));
            }
        }
        moved
    }

    pub(crate) fn save_entry(&mut self, chat: &ChatId, mut entry: CrmEntry, now: i64) {
        entry.last_outgoing_at = self
            .seen
            .get(chat)
            .and_then(|(outgoing, _)| *outgoing)
            .or(entry.last_outgoing_at);
        if entry.is_empty() {
            self.records.remove(chat);
            return;
        }
        let previous = self.records.get(chat);
        let armed_at = match entry.no_reply_days {
            None => None,
            Some(days)
                if previous.is_some_and(|record| record.entry.no_reply_days == Some(days)) =>
            {
                previous.and_then(|record| record.armed_at)
            }
            Some(_) => Some(now),
        };
        // A changed due moment may ring again; an unchanged one that
        // already rang stays rung.
        let mut record = Record {
            entry,
            armed_at,
            snooze_until: previous.and_then(|record| record.snooze_until),
            notified_for: previous.and_then(|record| record.notified_for),
        };
        if record.notified_for.is_some() && record.notified_for != record.due_at() {
            record.notified_for = None;
            record.snooze_until = None;
        }
        self.records.insert(chat.clone(), record);
    }

    /// A message in `chat` at `at`: mine moves the no-reply timer's
    /// start, theirs cancels it. Returns whether anything changed.
    pub(crate) fn heard(&mut self, chat: &ChatId, from_me: bool, at: i64) -> bool {
        if chat.is_group() || at <= 0 {
            return false;
        }
        let seen = self.seen.entry(chat.clone()).or_default();
        let slot = if from_me { &mut seen.0 } else { &mut seen.1 };
        if slot.is_some_and(|known| known >= at) {
            return false;
        }
        *slot = Some(at);
        if let Some(record) = self.records.get_mut(chat) {
            if from_me {
                record.entry.last_outgoing_at = Some(at);
                if record.notified_for.is_some() && record.notified_for != record.due_at() {
                    record.notified_for = None;
                    record.snooze_until = None;
                }
            } else if record.entry.no_reply_days.is_some()
                && match record.entry.last_outgoing_at {
                    // A reply to my message cancels whenever it
                    // lands, even delivered late after the timer
                    // was armed: it answers that message.
                    Some(outgoing) => at > outgoing,
                    // No message of mine known: only a reply
                    // after arming counts, an older one delivered
                    // late is not an answer to anything.
                    None => at >= record.armed_at.unwrap_or_default(),
                }
            {
                // They replied: the no-reply timer is done. A picked
                // follow-up date, if any, still stands.
                record.entry.no_reply_days = None;
                record.armed_at = None;
                record.notified_for = None;
                if record.entry.follow_up_at.is_none() {
                    record.snooze_until = None;
                }
                if record.entry.is_empty() {
                    self.records.remove(chat);
                }
            }
        }
        true
    }

    /// Every follow-up waiting, soonest first.
    pub(crate) fn follow_ups(&self) -> Vec<FollowUp> {
        let mut waiting: Vec<FollowUp> = self
            .records
            .iter()
            .filter_map(|(chat, record)| {
                record.due_at().map(|due_at| FollowUp {
                    chat: chat.clone(),
                    due_at,
                    no_reply: record.entry.no_reply_days.is_some()
                        && record
                            .entry
                            .follow_up_at
                            .is_none_or(|picked| due_at <= picked),
                })
            })
            .collect();
        waiting.sort_by_key(|follow_up| follow_up.due_at);
        waiting
    }

    /// The follow-ups due by `now` that have not rung yet, marked rung.
    pub(crate) fn take_due(&mut self, now: i64) -> Vec<ChatId> {
        let mut due = Vec::new();
        for (chat, record) in &mut self.records {
            if let Some(due_at) = record.due_at()
                && due_at <= now
                && record.notified_for != Some(due_at)
            {
                record.notified_for = Some(due_at);
                due.push(chat.clone());
            }
        }
        due
    }

    /// Puts `chat`'s follow-up off by a day from `now`.
    pub(crate) fn snooze(&mut self, chat: &ChatId, now: i64) {
        if let Some(record) = self.records.get_mut(chat) {
            record.snooze_until = Some(now + DAY);
            record.notified_for = None;
        }
    }

    /// `chat`'s follow-up is done: its date and timer go, its notes stay.
    pub(crate) fn finish(&mut self, chat: &ChatId) {
        if let Some(record) = self.records.get_mut(chat) {
            record.entry.follow_up_at = None;
            record.entry.no_reply_days = None;
            record.armed_at = None;
            record.snooze_until = None;
            record.notified_for = None;
            if record.entry.is_empty() {
                self.records.remove(chat);
            }
        }
    }

    /// Whether the notes kept under any of `addresses` answer `query`.
    pub(crate) fn matches(&self, addresses: &[ChatId], query: &str) -> bool {
        self.search_hit(addresses, query).is_some()
    }

    /// What the notes kept under any of `addresses` answer `query`
    /// with (fix458): every word of the query, in any order, across
    /// notes, tags, company, role and site together — "tower vip"
    /// finds a note saying tower under a VIP tag — ignoring case.
    /// The field shown is the first holding a word, notes first.
    pub(crate) fn search_hit(&self, addresses: &[ChatId], query: &str) -> Option<CrmHit> {
        let words: Vec<String> = query
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        if words.is_empty() {
            return None;
        }
        addresses
            .iter()
            .filter_map(|chat| self.records.get(chat))
            .find_map(|record| {
                let entry = &record.entry;
                let fields: Vec<(&'static str, &str)> = [
                    ("Note", entry.notes.as_str()),
                    ("Company", entry.company.as_str()),
                    ("Role", entry.role.as_str()),
                    ("Site", entry.site.as_str()),
                ]
                .into_iter()
                .chain(entry.tags.iter().map(|tag| ("Tag", tag.name.as_str())))
                .filter(|(_, text)| !text.trim().is_empty())
                .collect();
                let lowered: Vec<String> =
                    fields.iter().map(|(_, text)| text.to_lowercase()).collect();
                let answers = words
                    .iter()
                    .all(|word| lowered.iter().any(|text| text.contains(word.as_str())));
                if !answers {
                    return None;
                }
                fields
                    .iter()
                    .zip(&lowered)
                    .find(|(_, text)| words.iter().any(|word| text.contains(word.as_str())))
                    .map(|((label, text), _)| CrmHit {
                        label,
                        line: text.split_whitespace().collect::<Vec<_>>().join(" "),
                    })
            })
    }

    /// Every chat/contact whose notes answer `query` (fix463),
    /// for the Messages search's Notes filter: the record's own
    /// address and what answered, as `search_hit` labels it.
    pub(crate) fn hits(&self, query: &str) -> Vec<(ChatId, CrmHit)> {
        let mut hits: Vec<(ChatId, CrmHit)> = self
            .records
            .keys()
            .filter_map(|chat| {
                self.search_hit(std::slice::from_ref(chat), query)
                    .map(|hit| (chat.clone(), hit))
            })
            .collect();
        hits.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
        hits
    }

    /// Every entry as CSV, named by `titles` where it knows a chat.
    pub(crate) fn csv(&self, titles: &HashMap<ChatId, String>) -> String {
        let mut text =
            String::from("chat,name,company,role,site,tags,notes,follow_up_at,no_reply_days\n");
        let mut records: Vec<_> = self.records.iter().collect();
        records.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
        for (chat, record) in records {
            let entry = &record.entry;
            let name = titles.get(chat).cloned().unwrap_or_default();
            let tags: Vec<&str> = entry.tags.iter().map(|tag| tag.name.as_str()).collect();
            let follow_up = entry
                .follow_up_at
                .and_then(|at| chrono::DateTime::from_timestamp(at, 0))
                .map(|at| {
                    at.with_timezone(&chrono::Local)
                        .format("%Y-%m-%d %H:%M")
                        .to_string()
                })
                .unwrap_or_default();
            let row = [
                chat.as_str().to_owned(),
                name,
                entry.company.clone(),
                entry.role.clone(),
                entry.site.clone(),
                tags.join("; "),
                entry.notes.clone(),
                follow_up,
                entry
                    .no_reply_days
                    .map_or_else(String::new, |days| days.to_string()),
            ];
            text.push_str(
                &row.iter()
                    .map(|field| csv_field(field))
                    .collect::<Vec<_>>()
                    .join(","),
            );
            text.push('\n');
        }
        text
    }
}

fn stamp(at: Option<i64>) -> String {
    at.map_or_else(|| "-".to_owned(), |at| at.to_string())
}

fn number(text: &str) -> Option<i64> {
    text.parse().ok().filter(|at| *at > 0)
}

fn tags(text: &str) -> Vec<CrmTag> {
    text.split(';')
        .filter(|tag| !tag.is_empty())
        .filter_map(|tag| {
            let (name, color) = tag.rsplit_once(':')?;
            let name = unescape(name);
            (!name.is_empty()).then(|| CrmTag {
                name,
                color: color.to_owned(),
            })
        })
        .collect()
}

/// `text` with the file's own separators escaped, so notes may hold
/// tabs and new lines.
fn escape(text: &str) -> String {
    text.replace('%', "%25")
        .replace('\t', "%09")
        .replace('\n', "%0A")
        .replace('\r', "%0D")
        .replace(';', "%3B")
        .replace(':', "%3A")
}

fn unescape(text: &str) -> String {
    text.replace("%3A", ":")
        .replace("%3B", ";")
        .replace("%0D", "\r")
        .replace("%0A", "\n")
        .replace("%09", "\t")
        .replace("%25", "%")
}

/// One CSV field, quoted when it holds a comma, quote or new line.
pub(crate) fn csv_field(text: &str) -> String {
    if text.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_owned()
    }
}

/// Folds the notes, tags and details of a chat that moved into the ones
/// the address it moved to already held, keeping both.
fn merge_entry(to: &mut CrmEntry, from: CrmEntry) {
    let notes = from.notes.trim();
    if !notes.is_empty() && !to.notes.contains(notes) {
        to.notes = if to.notes.trim().is_empty() {
            from.notes
        } else {
            format!("{}\n\n{notes}", to.notes.trim_end())
        };
    }
    for tag in from.tags {
        if !to
            .tags
            .iter()
            .any(|kept| kept.name == tag.name && kept.color == tag.color)
        {
            to.tags.push(tag);
        }
    }
    if to.company.trim().is_empty() {
        to.company = from.company;
    }
    if to.role.trim().is_empty() {
        to.role = from.role;
    }
    if to.site.trim().is_empty() {
        to.site = from.site;
    }
    to.follow_up_at = match (to.follow_up_at, from.follow_up_at) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    };
    to.no_reply_days = match (to.no_reply_days, from.no_reply_days) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    };
    to.last_outgoing_at = match (to.last_outgoing_at, from.last_outgoing_at) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    };
}

/// The later of two moments kept as options.
fn later(a: Option<i64>, b: Option<i64>) -> Option<i64> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat() -> ChatId {
        ChatId::new("5511987654321@s.whatsapp.net")
    }

    #[test]
    fn no_reply_counts_from_my_last_message_and_a_reply_cancels_it() {
        let mut book = CrmBook::default();
        assert!(book.heard(&chat(), true, 1_000));
        book.save_entry(
            &chat(),
            CrmEntry {
                no_reply_days: Some(3),
                ..CrmEntry::default()
            },
            2_000,
        );
        assert_eq!(book.follow_ups()[0].due_at, 1_000 + 3 * DAY);
        // An older incoming message is not a reply to it.
        assert!(book.heard(&chat(), false, 500));
        assert_eq!(book.follow_ups().len(), 1);
        assert!(book.heard(&chat(), false, 1_500));
        assert!(book.follow_ups().is_empty());
    }

    #[test]
    fn due_rings_once_until_snoozed() {
        let mut book = CrmBook::default();
        book.save_entry(
            &chat(),
            CrmEntry {
                follow_up_at: Some(100),
                ..CrmEntry::default()
            },
            0,
        );
        assert_eq!(book.take_due(100), [chat()]);
        assert!(book.take_due(200).is_empty());
        book.snooze(&chat(), 200);
        assert!(book.take_due(200).is_empty());
        assert_eq!(book.take_due(200 + DAY), [chat()]);
        book.finish(&chat());
        assert!(book.follow_ups().is_empty());
    }

    #[test]
    fn notes_with_separators_survive_the_file() {
        let mut book = CrmBook::default();
        book.save_entry(
            &chat(),
            CrmEntry {
                notes: "line one\nline\ttwo; 100%".into(),
                tags: vec![CrmTag {
                    name: "VIP: A".into(),
                    color: "green".into(),
                }],
                company: "Acme, Inc".into(),
                ..CrmEntry::default()
            },
            0,
        );
        let path = std::env::temp_dir().join("natizap-crm-test.conf");
        book.save(&path);
        let loaded = CrmBook::load(&path);
        let entry = loaded.entry_for(&[chat()]).expect("entry kept");
        assert_eq!(entry.notes, "line one\nline\ttwo; 100%");
        assert_eq!(entry.tags[0].name, "VIP: A");
        assert!(loaded.matches(&[chat()], "acme"));
        assert!(loaded.csv(&HashMap::new()).contains("\"Acme, Inc\""));
    }

    #[test]
    fn search_words_answer_across_note_and_tag_in_any_order() {
        let mut book = CrmBook::default();
        book.save_entry(
            &chat(),
            CrmEntry {
                notes: "Tower survey Friday".into(),
                tags: vec![CrmTag {
                    name: "VIP".into(),
                    color: "green".into(),
                }],
                ..CrmEntry::default()
            },
            0,
        );
        let hit = book
            .search_hit(&[chat()], "vip tower")
            .expect("note and tag together answer");
        assert_eq!(hit.label, "Note");
        assert_eq!(hit.line, "Tower survey Friday");
        assert!(book.search_hit(&[chat()], "vip missing").is_none());
    }
}
