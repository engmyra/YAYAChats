//! The tools natizap offers agents: what each takes, and what it does with
//! what the app answers.

use std::collections::HashMap;

use chrono::{Local, NaiveDate, TimeZone as _};
use gpui::AsyncApp;
use natizap_protocol::{ChatId, PersonName};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::access::Access;
use crate::activity::{Doing, Summary};
use crate::directory::{self, Chat, Message};
use crate::server::Asker;

/// Chats listed when the agent does not say how many.
const CHATS_LISTED: usize = 50;
/// Contacts listed when the agent does not say how many.
const CONTACTS_LISTED: usize = 100;
/// Messages read or found when the agent does not say how many.
const MESSAGES_READ: usize = 50;
/// The most messages one call reads or finds, so an answer stays a size an
/// agent can take in.
const MOST_MESSAGES: usize = 500;
/// The most messages one date-range read returns: a range is asked for
/// whole (a month of a busy group is past one 500 page), so its cap is
/// far higher, and reaching it says `truncated` instead of silently
/// stopping at a page.
const MOST_IN_RANGE: usize = 20_000;

/// A tool call, with its arguments.
#[derive(Debug, Deserialize)]
#[serde(tag = "name", content = "arguments", rename_all = "snake_case")]
pub(crate) enum Tool {
    ListChats(ListChats),
    ListContacts(ListContacts),
    ReadMessages(ReadMessages),
    SearchMessages(SearchMessages),
    SendMessage(SendMessage),
}

#[derive(Debug, Deserialize)]
pub(crate) struct ListChats {
    query: Option<String>,
    #[serde(default)]
    unread_only: bool,
    #[serde(default)]
    include_archived: bool,
    limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ListContacts {
    query: Option<String>,
    limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ReadMessages {
    chat: String,
    limit: Option<usize>,
    before: Option<i64>,
    from: Option<DayOrTime>,
    to: Option<DayOrTime>,
}

/// One end of a date range: a Unix second, or a local day written
/// `2026-11-01`, whose whole day counts.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub(crate) enum DayOrTime {
    Time(i64),
    Day(String),
}

impl DayOrTime {
    /// The first Unix second this end covers, when it opens a range.
    fn opens(&self) -> Result<i64, String> {
        match self {
            Self::Time(at) => Ok(*at),
            Self::Day(day) => day_bounds(day).map(|(first, _)| first),
        }
    }

    /// The last Unix second this end covers, when it closes a range.
    fn closes(&self) -> Result<i64, String> {
        match self {
            Self::Time(at) => Ok(*at),
            Self::Day(day) => day_bounds(day).map(|(_, last)| last),
        }
    }
}

/// A local day's first and last Unix seconds.
fn day_bounds(day: &str) -> Result<(i64, i64), String> {
    let day = NaiveDate::parse_from_str(day.trim(), "%Y-%m-%d")
        .map_err(|_| format!("{day:?} is not a date: write it as 2026-11-01"))?;
    let first = Local
        .from_local_datetime(&day.and_hms_opt(0, 0, 0).expect("midnight exists"))
        .earliest();
    let last = Local
        .from_local_datetime(&day.and_hms_opt(23, 59, 59).expect("the day's end exists"))
        .latest();
    match (first, last) {
        (Some(first), Some(last)) => Ok((first.timestamp(), last.timestamp())),
        _ => Err(format!("{day} does not happen in this time zone")),
    }
}

/// The range a read covers, first and last Unix second included, or
/// `None` for a plain page. Backwards ends swap rather than read
/// nothing, as export's calendars do; `before` closes the range
/// earlier when it falls inside it, so paging a truncated range
/// continues where it stopped.
fn range_bounds(args: &ReadMessages) -> Result<Option<(i64, i64)>, String> {
    if args.from.is_none() && args.to.is_none() {
        return Ok(None);
    }
    let mut first = args.from.as_ref().map(DayOrTime::opens).transpose()?;
    let mut last = args.to.as_ref().map(DayOrTime::closes).transpose()?;
    if let (Some(open), Some(close)) = (first, last)
        && open > close
    {
        // The ends were given backwards: each day still counts whole,
        // so they are re-read the other way round, not just swapped.
        first = args.to.as_ref().map(DayOrTime::opens).transpose()?;
        last = args.from.as_ref().map(DayOrTime::closes).transpose()?;
    }
    let first = first.unwrap_or(i64::MIN);
    let mut last = last.unwrap_or(i64::MAX);
    if let Some(before) = args.before {
        last = last.min(before.saturating_sub(1));
    }
    Ok(Some((first, last)))
}

#[derive(Debug, Deserialize)]
pub(crate) struct SearchMessages {
    query: String,
    chat: Option<String>,
    limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct SendMessage {
    chat: String,
    text: String,
}

impl Tool {
    /// The tool `tools/call`'s `params` name, with its arguments.
    ///
    /// # Errors
    ///
    /// Fails, saying why, for an unknown tool or arguments it does not
    /// take.
    pub(crate) fn parse(mut params: Value) -> Result<Self, String> {
        // Clients may leave out the arguments of a tool that needs none.
        if let Some(params) = params.as_object_mut() {
            params.entry("arguments").or_insert_with(|| json!({}));
        }
        serde_json::from_value(params).map_err(|error| error.to_string())
    }

    /// Why `access` does not let this tool run, if it does not.
    pub(crate) fn refused(&self, access: Access) -> Option<&'static str> {
        if !access.agents {
            Some("AI agents are turned off in YAYAChats: turn them on in Settings → Agents")
        } else if matches!(self, Self::SendMessage(_)) && !access.sending {
            Some("YAYAChats lets agents read but not send: allow sending in Settings → Agents")
        } else {
            None
        }
    }

    /// What the call does, as far as can be told before it runs.
    pub(crate) fn first_look(&self) -> Doing {
        match self {
            Self::ListChats(args) => Doing::ListingChats {
                query: args.query.clone(),
            },
            Self::ListContacts(args) => Doing::ListingContacts {
                query: args.query.clone(),
            },
            Self::ReadMessages(args) => Doing::Reading {
                chat: None,
                title: args.chat.clone(),
            },
            Self::SearchMessages(args) => Doing::Searching {
                query: args.query.clone(),
                within: args.chat.clone().map(|chat| (None, chat)),
            },
            Self::SendMessage(args) => Doing::Sending {
                chat: None,
                title: args.chat.clone(),
                text: args.text.clone(),
            },
        }
    }

    /// Runs the tool, asking the app through `asker` for what it needs and
    /// telling it, once found, which chat it works in.
    pub(crate) async fn run(self, asker: &Asker, cx: &mut AsyncApp) -> Result<Ran, String> {
        match self {
            Self::ListChats(args) => {
                let chats = asker.chats(cx).await?;
                Ok(Ran::new(
                    list_chats(&args, &chats),
                    ("{count} chat", "{count} chats"),
                ))
            }
            Self::ListContacts(args) => {
                let names = asker.names(cx).await?;
                Ok(Ran::new(
                    list_contacts(&args, &names),
                    ("{count} contact", "{count} contacts"),
                ))
            }
            Self::ReadMessages(args) => {
                let (chats, names) = (asker.chats(cx).await?, asker.names(cx).await?);
                let target =
                    directory::find(&args.chat, &chats, &names).map_err(|why| why.to_string())?;
                asker.clarify(
                    Doing::Reading {
                        chat: Some(target.id.clone()),
                        title: target.title.clone(),
                    },
                    cx,
                );
                let range = range_bounds(&args)?;
                let (mut messages, older, truncated) = match range {
                    // A range is read whole in one answer, past one
                    // 500 page: one more than wanted is asked for, so
                    // a range holding still more says so instead of
                    // looking complete.
                    Some((first, last)) => {
                        let wanted = args
                            .limit
                            .map_or(MOST_IN_RANGE, |limit| limit.min(MOST_IN_RANGE));
                        let mut messages = asker
                            .history(
                                target.addresses.clone(),
                                None,
                                Some(first),
                                Some(last.saturating_add(1)),
                                wanted + 1,
                                cx,
                            )
                            .await?;
                        let truncated = messages.len() > wanted;
                        if truncated {
                            // The extra is the oldest: the newest
                            // `wanted` stay, and `older_before` pages
                            // on from the oldest of those.
                            messages.remove(0);
                        }
                        let older = truncated
                            .then(|| messages.first().map(|message| message.sent_at))
                            .flatten();
                        (messages, older, truncated)
                    }
                    None => {
                        let limit = args.limit.unwrap_or(MESSAGES_READ).min(MOST_MESSAGES);
                        let messages = asker
                            .history(target.addresses.clone(), args.before, None, None, limit, cx)
                            .await?;
                        // A full page may have older messages behind it.
                        let older = (messages.len() == limit)
                            .then(|| messages.first().map(|message| message.sent_at))
                            .flatten();
                        (messages, older, false)
                    }
                };
                messages.sort_by_key(|message| message.sent_at);
                let summary =
                    Summary::counted(("{count} message", "{count} messages"), messages.len());
                let senders = directory::Senders::of(&messages);
                let entries: Vec<_> = messages
                    .iter()
                    .map(|message| {
                        directory::message_entry(message, &target.title, &names, &senders)
                    })
                    .collect();
                let mut value = json!({
                    "chat": target.id.as_str(),
                    "title": target.title,
                    "messages": entries,
                    "older_before": older,
                });
                if let Some((first, last)) = range {
                    value["from"] = json!(first);
                    value["to"] = json!(last);
                    value["count"] = json!(entries.len());
                    value["truncated"] = json!(truncated);
                }
                Ok(Ran { value, summary })
            }
            Self::SearchMessages(args) => {
                let (chats, names) = (asker.chats(cx).await?, asker.names(cx).await?);
                let within = match &args.chat {
                    Some(chat) => {
                        let target =
                            directory::find(chat, &chats, &names).map_err(|why| why.to_string())?;
                        asker.clarify(
                            Doing::Searching {
                                query: args.query.clone(),
                                within: Some((Some(target.id.clone()), target.title.clone())),
                            },
                            cx,
                        );
                        Some(target.addresses)
                    }
                    None => None,
                };
                let limit = args.limit.unwrap_or(MESSAGES_READ).min(MOST_MESSAGES);
                let found = asker.search(within, args.query, limit, cx).await?;
                Ok(Ran::new(
                    search_hits(&found, &chats, &names),
                    ("{count} found", "{count} found"),
                ))
            }
            Self::SendMessage(args) => {
                if args.text.trim().is_empty() {
                    return Err("the message is empty".into());
                }
                let (chats, names) = (asker.chats(cx).await?, asker.names(cx).await?);
                let target =
                    directory::find(&args.chat, &chats, &names).map_err(|why| why.to_string())?;
                asker.clarify(
                    Doing::Sending {
                        chat: Some(target.id.clone()),
                        title: target.title.clone(),
                        text: args.text.clone(),
                    },
                    cx,
                );
                let id = asker.send(target.id.clone(), args.text, cx).await?;
                Ok(Ran {
                    value: json!({ "sent": true, "id": id, "chat": target.id.as_str(), "title": target.title }),
                    summary: Summary::said("Sent"),
                })
            }
        }
    }
}

/// What a tool call gave: the agent's answer, and what came of it in a few
/// words, for the activity card.
#[derive(Debug)]
pub(crate) struct Ran {
    pub(crate) value: Value,
    pub(crate) summary: Summary,
}

impl Ran {
    /// A list, summed up by how many things it holds, in `words`.
    fn new(list: Value, words: (&'static str, &'static str)) -> Self {
        let count = list.as_array().map_or(0, Vec::len);
        Self {
            value: list,
            summary: Summary::counted(words, count),
        }
    }
}

fn list_contacts(args: &ListContacts, names: &HashMap<ChatId, PersonName>) -> Value {
    let wanted = args.query.as_deref().map(str::to_lowercase);
    let mut people: Vec<_> = names
        .iter()
        .filter(|(_, name)| name.saved.is_some() || name.chosen.is_some() || name.business.is_some())
        .filter(|(id, _)| {
            wanted.as_ref().is_none_or(|wanted| {
                directory::name_of(names, id)
                    .is_some_and(|name| name.to_lowercase().contains(wanted))
                    || id.as_str().contains(wanted.as_str())
            })
        })
        .collect();
    people.sort_by_key(|(id, _)| directory::name_of(names, id));
    Value::Array(
        people
            .into_iter()
            .take(args.limit.unwrap_or(CONTACTS_LISTED))
            .map(|(id, name)| directory::contact_entry(id, name))
            .collect(),
    )
}

/// Messages found, each naming the chat it is in.
fn search_hits(found: &[Message], chats: &[Chat], names: &HashMap<ChatId, PersonName>) -> Value {
    let senders = directory::Senders::of(found);
    Value::Array(
        found
            .iter()
            .map(|message| {
                let chat = chats
                    .iter()
                    .find(|chat| chat.addresses.contains(&message.chat));
                let title = chat.map_or(message.chat.as_str(), |chat| &chat.title);
                let mut entry = directory::message_entry(message, title, names, &senders);
                entry["chat"] = json!(chat.map_or(&message.chat, |chat| &chat.id).as_str());
                entry["chat_title"] = json!(title);
                entry
            })
            .collect(),
    )
}

fn list_chats(args: &ListChats, chats: &[Chat]) -> Value {
    let wanted = args.query.as_deref().map(str::to_lowercase);
    let mut listed: Vec<&Chat> = chats
        .iter()
        .filter(|chat| args.include_archived || !chat.archived)
        .filter(|chat| !args.unread_only || chat.unread > 0)
        .filter(|chat| {
            wanted.as_ref().is_none_or(|wanted| {
                chat.title.to_lowercase().contains(wanted)
                    || chat.id.as_str().contains(wanted.as_str())
            })
        })
        .collect();
    if args.include_archived {
        // Archived chats arrive after every shown one, so taking the
        // first `limit` as they stand would leave them out whenever
        // more shown chats than the limit exist. One order by latest
        // message, pinned first as the list shows them, puts each
        // archived chat where its recency earns it.
        listed.sort_by(|a, b| b.pinned.cmp(&a.pinned).then(b.sent_at.cmp(&a.sent_at)));
    }
    Value::Array(
        listed
            .into_iter()
            .take(args.limit.unwrap_or(CHATS_LISTED))
            .map(directory::chat_entry)
            .collect(),
    )
}

/// What `tools/list` answers: each tool's name, what it is for and the
/// arguments it takes, as JSON Schema.
pub(crate) fn catalog() -> Value {
    let chat = json!({
        "type": "string",
        "description": "The chat: its id from list_chats or list_contacts, a phone \
            number with country code, or a chat's or contact's name.",
    });
    let limit = |default: usize| json!({ "type": "integer", "minimum": 1, "description": format!("At most this many; {default} by default.") });
    json!([
        {
            "name": "list_chats",
            "title": "List chats",
            "description": "The user's WhatsApp chats, most recent first, with unread \
                counts and each one's latest message.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Only chats whose name holds this." },
                    "unread_only": { "type": "boolean", "description": "Only chats with unread messages." },
                    "include_archived": { "type": "boolean", "description": "Archived chats too." },
                    "limit": limit(CHATS_LISTED),
                },
            },
            "annotations": { "readOnlyHint": true },
        },
        {
            "name": "list_contacts",
            "title": "List contacts",
            "description": "People the user knows on WhatsApp, with the name saved in \
                their address book, the name each chose, and their phone number.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Only people whose name or number holds this." },
                    "limit": limit(CONTACTS_LISTED),
                },
            },
            "annotations": { "readOnlyHint": true },
        },
        {
            "name": "read_messages",
            "title": "Read messages",
            "description": "A chat's messages, oldest first, ending with the newest. \
                To read further back, call again with `before` set to the \
                `older_before` the previous page gave. Give `from` and/or `to` \
                for a date range instead: every message in it comes back in \
                one answer, past the 500 one page holds. Attachments \
                YAYAChats downloaded name their `file`.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "chat": chat,
                    "limit": limit(MESSAGES_READ),
                    "before": { "type": "integer", "description": "Only messages sent before this Unix time, in seconds." },
                    "from": { "type": ["integer", "string"], "description": "Range start: a Unix time in seconds, or a local date as 2026-11-01, whose whole day is included. With a range, limit caps the newest that many (20000 at most) and no limit means the whole range." },
                    "to": { "type": ["integer", "string"], "description": "Range end, included: a Unix time in seconds, or a local date as 2026-11-01, whose whole day is included." },
                },
                "required": ["chat"],
            },
            "annotations": { "readOnlyHint": true },
        },
        {
            "name": "search_messages",
            "title": "Search messages",
            "description": "Messages holding a text, whatever its case, newest first, \
                in one chat or in all of them.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "The text to look for." },
                    "chat": chat,
                    "limit": limit(MESSAGES_READ),
                },
                "required": ["query"],
            },
            "annotations": { "readOnlyHint": true },
        },
        {
            "name": "send_message",
            "title": "Send a message",
            "description": "Sends a text message from the user's WhatsApp to a chat or \
                contact. WhatsApp formatting works: *bold*, _italic_, ~strike~.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "chat": chat,
                    "text": { "type": "string", "description": "What to send." },
                },
                "required": ["chat", "text"],
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "openWorldHint": true },
        },
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every tool listed is one natizap runs, given the arguments its
    /// schema requires.
    #[test]
    fn every_listed_tool_parses_with_its_required_arguments() {
        let catalog = catalog();
        let tools = catalog.as_array().map_or(&[][..], Vec::as_slice);
        assert_eq!(tools.len(), 5);
        for tool in tools {
            let required = tool["inputSchema"]["required"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let arguments: serde_json::Map<String, Value> = required
                .iter()
                .filter_map(Value::as_str)
                .map(|name| (name.to_owned(), json!("x")))
                .collect();
            let params = json!({ "name": tool["name"], "arguments": arguments });
            assert!(
                Tool::parse(params).is_ok(),
                "{} does not parse",
                tool["name"]
            );
        }
    }

    #[test]
    fn runs_nothing_until_agents_are_let_in_and_sends_only_when_allowed() -> Result<(), String> {
        let list = Tool::parse(json!({ "name": "list_chats" }))?;
        let send = Tool::parse(
            json!({ "name": "send_message", "arguments": { "chat": "x", "text": "hi" } }),
        )?;
        let closed = Access::default();
        let reading = Access {
            agents: true,
            sending: false,
            http: false,
        };
        assert!(list.refused(closed).is_some());
        assert!(list.refused(reading).is_none());
        assert!(send.refused(reading).is_some());
        assert!(
            send.refused(Access {
                agents: true,
                sending: true,
                http: false
            })
            .is_none()
        );
        Ok(())
    }

    #[test]
    fn refuses_a_call_missing_a_required_argument() {
        assert!(
            Tool::parse(json!({ "name": "send_message", "arguments": { "chat": "x" } })).is_err()
        );
    }

    #[test]
    fn lists_unarchived_chats_unless_asked_and_filters_by_name() {
        let chat = |id: &str, title: &str, archived: bool, unread: u32| Chat {
            id: ChatId::new(id),
            addresses: vec![ChatId::new(id)],
            title: title.into(),
            unread,
            pinned: false,
            muted: false,
            archived,
            preview: None,
            sent_at: None,
        };
        let chats = [
            chat("1@g.us", "Family", false, 2),
            chat("2@g.us", "Old family", true, 0),
            chat("3@g.us", "Work", false, 0),
        ];
        let args = |query: Option<&str>, unread_only, include_archived| ListChats {
            query: query.map(str::to_owned),
            unread_only,
            include_archived,
            limit: None,
        };
        let count = |value: Value| value.as_array().map_or(0, Vec::len);
        assert_eq!(count(list_chats(&args(None, false, false), &chats)), 2);
        assert_eq!(
            count(list_chats(&args(Some("family"), false, true), &chats)),
            2
        );
        assert_eq!(count(list_chats(&args(None, true, false), &chats)), 1);
    }

    #[test]
    fn a_date_range_covers_whole_local_days_and_swaps_backwards_ends() {
        let read = |from: Option<&str>, to: Option<&str>, before: Option<i64>| ReadMessages {
            chat: "x".into(),
            limit: None,
            before,
            from: from.map(|day| DayOrTime::Day(day.into())),
            to: to.map(|day| DayOrTime::Day(day.into())),
        };
        assert_eq!(range_bounds(&read(None, None, None)), Ok(None));
        let (first, last) = range_bounds(&read(Some("2026-11-01"), Some("2026-11-01"), None))
            .unwrap()
            .unwrap();
        // One whole local day: 23 to 25 hours of seconds, DST or not.
        assert!((23 * 3600 - 1..=25 * 3600 - 1).contains(&(last - first)));
        assert_eq!(
            range_bounds(&read(Some("2026-11-02"), Some("2026-11-01"), None)),
            range_bounds(&read(Some("2026-11-01"), Some("2026-11-02"), None))
        );
        // `before` closes the range earlier, for paging a truncated one.
        let (_, closed) = range_bounds(&read(Some("2026-11-01"), None, Some(first + 10)))
            .unwrap()
            .unwrap();
        assert_eq!(closed, first + 9);
        assert!(range_bounds(&read(Some("1/11/2026"), None, None)).is_err());
        // A Unix second is taken as it stands, at either end.
        let timed = ReadMessages {
            chat: "x".into(),
            limit: None,
            before: None,
            from: Some(DayOrTime::Time(100)),
            to: Some(DayOrTime::Time(200)),
        };
        assert_eq!(range_bounds(&timed), Ok(Some((100, 200))));
        // And the tool parses both forms off the wire.
        assert!(
            Tool::parse(json!({
                "name": "read_messages",
                "arguments": { "chat": "x", "from": "2026-11-01", "to": 1796000000 },
            }))
            .is_ok()
        );
    }

    #[test]
    fn archived_chats_are_not_cut_off_behind_every_shown_chat() {
        let chat = |id: &str, archived: bool, sent_at: i64| Chat {
            id: ChatId::new(id),
            addresses: vec![ChatId::new(id)],
            title: id.into(),
            unread: 0,
            pinned: false,
            muted: false,
            archived,
            preview: None,
            sent_at: Some(sent_at),
        };
        // As the app answers: every shown chat first, archived after.
        let mut chats: Vec<Chat> = (0..60)
            .map(|n| chat(&format!("shown{n}@g.us"), false, 1_000 - n))
            .collect();
        chats.push(chat("archived@g.us", true, 2_000));
        let args = ListChats {
            query: None,
            unread_only: false,
            include_archived: true,
            limit: None,
        };
        let listed = list_chats(&args, &chats);
        let titles: Vec<&str> = listed
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|chat| chat["title"].as_str())
            .collect();
        assert_eq!(titles.len(), CHATS_LISTED);
        assert_eq!(titles.first(), Some(&"archived@g.us"));
    }
}
