//! A chat written out to keep or hand on: a page to open in any browser,
//! with its photos, videos and voice notes beside it, and plain text in
//! the layout WhatsApp's own export uses, which other tools read.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{DateTime, Local};
use natizap_protocol::{ChatId, ContentKind, PersonName};
use natizap_ui::theme::Theme;

use crate::authors::{Members, Senders, Tint};
use crate::message::Message;

/// The words an export is written with, in the interface's language,
/// read before the work leaves the UI thread.
#[derive(Debug, Clone)]
pub(crate) struct Words {
    /// What this account is called.
    pub(crate) you: &'static str,
    /// What a message deleted for everyone says.
    pub(crate) deleted: &'static str,
    /// Each kind's name, where its content cannot be written.
    pub(crate) kinds: Vec<(ContentKind, &'static str)>,
    /// Beside an attachment's file name.
    pub(crate) attached: &'static str,
}

impl Words {
    fn kind(&self, kind: ContentKind) -> &'static str {
        self.kinds
            .iter()
            .find(|(each, _)| *each == kind)
            .map_or(kind.label(), |(_, word)| word)
    }
}

/// What an export is written as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExportFormat {
    /// Plain text only, as WhatsApp writes it.
    Text,
    /// The page only.
    Page,
    /// Both, in a folder.
    Both,
    /// Both and the attachments, in one zip file.
    Zip,
    /// JSON in the agent tools' shape, for handing to an AI.
    Json,
    /// The fuel report workbook, read from the group's
    /// messages (requests, approvals, station replies).
    Fuel,
    /// The live Fuel dashboard page (fix513): one local HTML
    /// file the app keeps rewriting as the group moves.
    FuelHtml,
}

impl ExportFormat {
    fn text(self) -> bool {
        matches!(self, Self::Text | Self::Both | Self::Zip)
    }

    fn page(self) -> bool {
        matches!(self, Self::Page | Self::Both | Self::Zip)
    }

    fn json(self) -> bool {
        matches!(self, Self::Json | Self::Zip)
    }
}

/// How an export is written, as its dialog chose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ExportOptions {
    pub(crate) format: ExportFormat,
    /// Copy the downloaded attachments beside the text.
    pub(crate) include_media: bool,
    /// Only messages sent at or after this Unix second, when given.
    pub(crate) from: Option<i64>,
    /// Only messages sent at or before this Unix second, when given.
    pub(crate) to: Option<i64>,
    /// Fix540: the saved Fuel page was already opened at once,
    /// before the fresh one was built, so writing must not open
    /// a second tab; the open page reloads itself onto the
    /// fresh file.
    pub(crate) fuel_opened: bool,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            format: ExportFormat::Both,
            include_media: true,
            from: None,
            to: None,
            fuel_opened: false,
        }
    }
}

/// One chat to write out.
#[derive(Debug, Clone)]
pub(crate) struct Export {
    /// The chat's address, as the agent tools name it.
    pub(crate) chat: ChatId,
    pub(crate) title: String,
    /// Whether it is a group, whose messages name their senders.
    pub(crate) group: bool,
    pub(crate) names: Arc<HashMap<ChatId, PersonName>>,
    /// Each group member's phone-number address by their other
    /// address, from the group's roster and from pairings the store
    /// holds outside the messages written: history messages carry
    /// no pairing of their own, and the roster is what names their
    /// senders in the conversation.
    pub(crate) phones: HashMap<ChatId, ChatId>,
    pub(crate) words: Words,
    pub(crate) theme: Theme,
    pub(crate) options: ExportOptions,
    /// Where the messages live and under which addresses, so a
    /// Fuel HTML page can be kept live after the export.
    pub(crate) live: Option<(PathBuf, Vec<ChatId>)>,
}

impl Export {
    /// Writes `messages`, oldest first, into `into` as the options
    /// chose: a new folder, or one zip file. Returns what was written:
    /// the page, the text, or the zip.
    pub(crate) fn write(&self, messages: &[Message], into: &Path) -> std::io::Result<PathBuf> {
        let options = self.options;
        let members = Members {
            phones: self.phones.clone(),
            names: Arc::clone(&self.names),
            ..Members::default()
        };
        let senders = Senders::of(messages, &members);
        // Mentions written out named, with the number beside the
        // name, in every format: the text, the page and the JSON
        // all read the same line.
        let namer = senders.mention_namer();
        let messages: Vec<&Message> = messages
            .iter()
            .filter(|message| {
                options.from.is_none_or(|from| message.sent_at >= from)
                    && options.to.is_none_or(|to| message.sent_at <= to)
            })
            .collect();
        // Attachments keep their names unless two would collide, when
        // the later ones are numbered: copying over would lose one.
        let mut taken: HashSet<String> = HashSet::new();
        let mut lines = Vec::with_capacity(messages.len());
        for message in &messages {
            // What opens only once is never copied out, downloaded
            // or not; its line says only what kind it was.
            let file = if options.include_media && message.view_once.is_none() {
                message
                    .media_file
                    .as_deref()
                    .filter(|file| file.is_file())
                    .map(|file| (file.to_path_buf(), unique_name(file, &mut taken)))
            } else {
                None
            };
            let who = if message.from_me {
                self.words.you.to_owned()
            } else if self.group {
                message.sender.as_ref().map_or_else(
                    || self.title.clone(),
                    |sender| senders.name_and_number(sender),
                )
            } else {
                self.title.clone()
            };
            let tint = message
                .sender
                .as_ref()
                .map(|sender| Tint::person(sender.as_str()).of(self.theme));
            lines.push(Line {
                id: message.id.clone(),
                sent_at: message.sent_at,
                deleted: message.deleted,
                at: DateTime::from_timestamp(message.sent_at, 0)
                    .map_or_else(DateTime::default, |at| at.with_timezone(&Local)),
                who,
                tint,
                mine: message.from_me,
                kind: message.kind,
                text: if message.deleted {
                    Some(self.words.deleted.to_owned())
                } else {
                    message.text.as_deref().map(|text| namer.name_text(text))
                },
                file: file.as_ref().map(|(_, name)| name.clone()),
                source: file.map(|(source, _)| source),
            });
        }
        if options.format == ExportFormat::Zip {
            return self.write_zip(&lines, into);
        }
        if options.format == ExportFormat::FuelHtml {
            let fuel: Vec<crate::fuel::FuelMessage> = lines
                .iter()
                .filter(|line| !line.deleted)
                .filter_map(|line| {
                    line.text.as_ref().map(|text| crate::fuel::FuelMessage {
                        group: self.title.clone(),
                        sent_at: line.sent_at,
                        sender: line.who.clone(),
                        text: text.clone(),
                    })
                })
                .collect();
            // Fix524: follow this group; the page carries every
            // followed fuel group, filter checks all / from all.
            // Fix541: persist the follow (store + addresses), so
            // groups exported before a restart merge back in.
            let source =
                self.live
                    .as_ref()
                    .map(|(store, addresses)| crate::fuel::FuelGroupSource {
                        title: self.title.clone(),
                        store: store.clone(),
                        addresses: addresses
                            .iter()
                            .map(|address| address.as_str().to_owned())
                            .collect(),
                        you: self.words.you.to_owned(),
                    });
            let (title, all) = crate::fuel::fuel_follow(&self.title, &fuel, source);
            // Fix525: auto-save in Downloads/YAYAChats/<group>/
            // on hard disk, same for All fuel groups, then open
            // the Fuel page. No folder choice needed.
            let path = crate::fuel::fuel_page_path(&self.title);
            // Fix540: build the page once, open it as soon as
            // its own file lands, and only then write the All
            // fuel groups copy -- opening no longer waits for
            // a second full build and write.
            let html = crate::fuel::fuel_html(&title, &all);
            crate::fuel::write_fuel_html(&path, &html)?;
            if !options.fuel_opened {
                crate::fuel::open_fuel_page(&path);
            }
            let _ = crate::fuel::write_fuel_html(&crate::fuel::fuel_all_page_path(), &html);
            // Fix541: every followed group's own page carries
            // all followed groups too, not only the newest
            // export -- rewrite them all with the merged page.
            for group in crate::fuel::fuel_registry() {
                let _ =
                    crate::fuel::write_fuel_html(&crate::fuel::fuel_page_path(&group.title), &html);
            }
            self.keep_fuel_live(path.clone());
            return Ok(path);
        }
        if options.format == ExportFormat::Fuel {
            // One workbook in the chosen folder, no JSON step:
            // the group's messages in range, read as requests,
            // approvals and station replies.
            let fuel: Vec<crate::fuel::FuelMessage> = lines
                .iter()
                .filter(|line| !line.deleted)
                .filter_map(|line| {
                    line.text.as_ref().map(|text| crate::fuel::FuelMessage {
                        group: self.title.clone(),
                        sent_at: line.sent_at,
                        sender: line.who.clone(),
                        text: text.clone(),
                    })
                })
                .collect();
            let name = file_name(&self.title);
            let path = free_file(into, &format!("{name} - Fuel"), "xlsx");
            fs::write(&path, crate::fuel::fuel_xlsx(&fuel)?)?;
            return Ok(path);
        }
        let folder = free_folder(into, &file_name(&self.title));
        fs::create_dir_all(&folder)?;
        if options.include_media && lines.iter().any(|line| line.source.is_some()) {
            let media = folder.join("media");
            fs::create_dir_all(&media)?;
            for line in &lines {
                if let (Some(source), Some(name)) = (&line.source, &line.file)
                    && let Err(error) = fs::copy(source, media.join(name))
                {
                    tracing::warn!(%error, file = %source.display(), "could not copy an attachment");
                }
            }
        }
        if options.format.text() {
            fs::write(folder.join("chat.txt"), self.text(&lines))?;
        }
        if options.format.json() {
            fs::write(folder.join("chat.json"), self.json(&lines))?;
        }
        if options.format.page() {
            let page = folder.join("chat.html");
            fs::write(&page, self.page(&lines))?;
            Ok(page)
        } else if options.format.json() {
            Ok(folder.join("chat.json"))
        } else {
            Ok(folder.join("chat.txt"))
        }
    }

    /// Keeps Fuel HTML pages live (fix513): a quiet thread
    /// re-reads the store every half minute and rewrites the
    /// files, so open pages -- which reload themselves -- show
    /// new requests, approvals and station replies without
    /// another export. Fix541: one central thread for every
    /// followed group in the persisted registry; it re-reads
    /// all of them and rewrites every group page plus the All
    /// fuel groups file with the same merged page, so no page
    /// is left showing only its own group. It ends with the
    /// app, and a failed rewrite is only logged.
    fn keep_fuel_live(&self, _page: PathBuf) {
        use std::sync::atomic::{AtomicBool, Ordering};
        static LIVE: AtomicBool = AtomicBool::new(false);
        if self.live.is_none() || LIVE.swap(true, Ordering::SeqCst) {
            return;
        }
        let _ = std::thread::Builder::new()
            .name("yayachats-fuel-live".into())
            .spawn(move || {
                loop {
                    std::thread::sleep(std::time::Duration::from_secs(30));
                    let registry = crate::fuel::fuel_registry();
                    let mut merged = None;
                    for group in &registry {
                        if let Some(fuel) = crate::fuel::fuel_read_group(group) {
                            merged = Some(crate::fuel::fuel_follow(
                                &group.title,
                                &fuel,
                                Some(group.clone()),
                            ));
                        }
                    }
                    let Some((title, all)) = merged else {
                        continue;
                    };
                    let html = crate::fuel::fuel_html(&title, &all);
                    let _ = crate::fuel::write_fuel_html(&crate::fuel::fuel_all_page_path(), &html);
                    for group in &registry {
                        if let Err(error) = crate::fuel::write_fuel_html(
                            &crate::fuel::fuel_page_path(&group.title),
                            &html,
                        ) {
                            tracing::warn!(%error, "could not refresh the Fuel page");
                        }
                    }
                }
            });
    }

    /// The export as one zip file in `into`, attachments under
    /// `media/` as in the folder form. Written by hand, stored
    /// uncompressed: the attachments are compressed formats already,
    /// and a zip writer is not worth a dependency for this.
    fn write_zip(&self, lines: &[Line], into: &Path) -> std::io::Result<PathBuf> {
        let name = file_name(&self.title);
        let path = free_file(into, &format!("{name} - YAYAChats"), "zip");
        let mut entries: Vec<(String, Vec<u8>)> = vec![
            ("chat.txt".to_owned(), self.text(lines).into_bytes()),
            ("chat.html".to_owned(), self.page(lines).into_bytes()),
            ("chat.json".to_owned(), self.json(lines).into_bytes()),
        ];
        for line in lines {
            if let (Some(source), Some(name)) = (&line.source, &line.file) {
                match fs::read(source) {
                    Ok(bytes) => entries.push((format!("media/{name}"), bytes)),
                    Err(error) => {
                        tracing::warn!(%error, file = %source.display(), "could not read an attachment");
                    }
                }
            }
        }
        fs::write(&path, zip_bytes(&entries)?)?;
        Ok(path)
    }

    /// The chat as JSON in `read_messages`' shape — chat, title,
    /// the chosen range, count, and each message's id, sent_at,
    /// time, from (name and number together), text, kind, file and
    /// deleted — plus a media manifest naming every attachment
    /// copied beside it, so an AI handed the folder or zip can
    /// match each message to its file under `media/`.
    fn json(&self, lines: &[Line]) -> String {
        let messages: Vec<_> = lines
            .iter()
            .map(|line| {
                let mut entry = serde_json::json!({
                    "id": line.id,
                    "sent_at": line.sent_at,
                    "time": line.at.format("%Y-%m-%d %H:%M").to_string(),
                    "from": if line.mine { "me" } else { line.who.as_str() },
                    "text": if line.deleted { None } else { line.text.as_deref() },
                });
                if line.kind != ContentKind::Text {
                    entry["kind"] = serde_json::json!(line.kind.label());
                }
                if let Some(file) = &line.file {
                    entry["file"] = serde_json::json!(format!("media/{file}"));
                }
                if line.deleted {
                    entry["deleted"] = serde_json::json!(true);
                }
                entry
            })
            .collect();
        let media: Vec<_> = lines
            .iter()
            .filter_map(|line| {
                let file = line.file.as_ref()?;
                Some(serde_json::json!({
                    "message_id": line.id,
                    "file": format!("media/{file}"),
                    "kind": line.kind.label(),
                    "size": line.source.as_ref()
                        .and_then(|source| fs::metadata(source).ok())
                        .map(|meta| meta.len()),
                }))
            })
            .collect();
        let value = serde_json::json!({
            "chat": self.chat.as_str(),
            "title": self.title,
            "from": self.options.from,
            "to": self.options.to,
            "count": messages.len(),
            "truncated": false,
            "older_before": None::<i64>,
            "messages": messages,
            "media": media,
        });
        serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{}".to_owned())
    }

    /// `02/12/2026 09:30 - Name: text`, as WhatsApp writes its exports.
    fn text(&self, lines: &[Line]) -> String {
        let mut text = String::new();
        for line in lines {
            let mut said = line.text.clone().unwrap_or_default();
            if let Some(file) = &line.file {
                let attached = format!("{file} ({})", self.words.attached);
                said = if said.is_empty() {
                    attached
                } else {
                    format!("{attached}\n{said}")
                };
            } else if said.is_empty() {
                said = format!("<{}>", self.words.kind(line.kind));
            }
            let _ = writeln!(
                text,
                "{} - {}: {said}",
                line.at.format("%d/%m/%Y %H:%M"),
                line.who
            );
        }
        text
    }

    /// The chat as a page, in the colours of the theme in use.
    fn page(&self, lines: &[Line]) -> String {
        let theme = self.theme;
        let mut body = String::new();
        let mut day = None;
        for line in lines {
            let today = line.at.date_naive();
            if day != Some(today) {
                day = Some(today);
                let _ = write!(
                    body,
                    "<div class=day><span>{}</span></div>",
                    today.format("%d/%m/%Y")
                );
            }
            let side = if line.mine { "mine" } else { "theirs" };
            let _ = write!(body, "<div class=\"bubble {side}\">");
            if self.group && !line.mine {
                let tint = line
                    .tint
                    .map_or_else(String::new, |tint| format!(" style=\"color:#{tint:06x}\""));
                let _ = write!(body, "<div class=who{tint}>{}</div>", escape(&line.who));
            }
            match (&line.file, line.kind) {
                (Some(file), ContentKind::Photo | ContentKind::Sticker) => {
                    let _ = write!(body, "<img src=\"media/{0}\" alt=\"{0}\">", escape(file));
                }
                (Some(file), ContentKind::Video) => {
                    let _ = write!(
                        body,
                        "<video controls src=\"media/{}\"></video>",
                        escape(file)
                    );
                }
                (Some(file), ContentKind::VoiceMessage | ContentKind::Audio) => {
                    let _ = write!(
                        body,
                        "<audio controls src=\"media/{}\"></audio>",
                        escape(file)
                    );
                }
                (Some(file), _) => {
                    let _ = write!(body, "<a href=\"media/{0}\">{0}</a>", escape(file));
                }
                (None, kind) if line.text.is_none() => {
                    let _ = write!(body, "<i>{}</i>", escape(self.words.kind(kind)));
                }
                (None, _) => {}
            }
            if let Some(text) = &line.text {
                let _ = write!(body, "<p>{}</p>", escape(text).replace('\n', "<br>"));
            }
            let _ = write!(body, "<time>{}</time></div>", line.at.format("%H:%M"));
        }
        let hex = |color: u32| format!("#{color:06x}");
        format!(
            "<!doctype html><html><head><meta charset=utf-8>\
             <meta name=viewport content=\"width=device-width\"><title>{title}</title><style>\
             body{{margin:0;background:{pane};color:{text};font:15px/1.4 system-ui,sans-serif}}\
             header{{position:sticky;top:0;background:{panel};padding:14px 20px;font-weight:600;\
             border-bottom:1px solid {line}}}\
             main{{max-width:760px;margin:0 auto;padding:12px 16px 40px;display:flex;flex-direction:column}}\
             .day{{text-align:center;margin:14px 0 6px}}\
             .day span{{background:{panel};color:{muted};font-size:12px;padding:3px 12px;border-radius:99px}}\
             .bubble{{max-width:75%;margin:2px 0;padding:6px 10px;border-radius:10px;background:{incoming}}}\
             .mine{{align-self:flex-end;background:{outgoing}}}\
             .who{{color:{accent};font-size:13px;font-weight:600}}\
             p{{margin:2px 0;white-space:pre-wrap;overflow-wrap:anywhere}}\
             img,video{{display:block;max-width:100%;max-height:420px;border-radius:6px;margin:2px 0}}\
             a{{color:{link}}}time{{display:block;text-align:right;color:{muted};font-size:11px}}\
             </style></head><body><header>{title}</header><main>{body}</main></body></html>",
            title = escape(&self.title),
            pane = hex(theme.pane),
            panel = hex(theme.panel),
            incoming = hex(theme.incoming),
            outgoing = hex(theme.outgoing),
            line = hex(theme.line),
            text = hex(theme.text),
            muted = hex(theme.muted),
            accent = hex(theme.accent),
            link = hex(theme.link),
        )
    }
}

/// One message as the export writes it.
struct Line {
    id: String,
    sent_at: i64,
    deleted: bool,
    at: DateTime<Local>,
    who: String,
    /// The colour their name is drawn in, in groups.
    tint: Option<u32>,
    mine: bool,
    kind: ContentKind,
    text: Option<String>,
    /// Its attachment's name in the export's media folder.
    file: Option<String>,
    /// Where the attachment is now, to copy or zip it from.
    source: Option<PathBuf>,
}

/// `file`'s name in the export, numbered when `taken` already holds
/// it, so two attachments called the same both survive.
fn unique_name(file: &Path, taken: &mut HashSet<String>) -> String {
    let name = file.file_name().map_or_else(
        || "file".to_owned(),
        |name| name.to_string_lossy().into_owned(),
    );
    if taken.insert(name.clone()) {
        return name;
    }
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem.to_owned(), format!(".{extension}")),
        _ => (name.clone(), String::new()),
    };
    (2..)
        .map(|n| format!("{stem} ({n}){extension}"))
        .find(|candidate| taken.insert(candidate.clone()))
        .unwrap_or(name)
}

/// `title` made safe as a file name on every system: no character a
/// path cannot hold, never empty, never a name Windows reserves for
/// a device (`CON`, `NUL`, `COM1`…), and short enough that the
/// folders and file under it still fit a Windows path.
pub(crate) fn file_name(title: &str) -> String {
    let name: String = title
        .chars()
        .filter(|c| !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200e}' | '\u{200f}' | '\u{feff}'))
        .map(|c| {
            if c.is_control() || "/\\:*?\"<>|".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let name: String = name.trim().trim_matches('.').chars().take(80).collect();
    let name = name.trim().trim_matches('.');
    if name.is_empty() {
        return "chat".to_owned();
    }
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit());
    if reserved {
        format!("{name}_")
    } else {
        name.to_owned()
    }
}

/// A folder named after `name` in `into` that does not exist yet.
fn free_folder(into: &Path, name: &str) -> PathBuf {
    let first = into.join(format!("{name} - YAYAChats"));
    if !first.exists() {
        return first;
    }
    (2..10_000)
        .map(|n| into.join(format!("{name} - YAYAChats ({n})")))
        .find(|folder| !folder.exists())
        .unwrap_or(first)
}

/// A file named `name`.`extension` in `into` that does not exist yet.
fn free_file(into: &Path, name: &str, extension: &str) -> PathBuf {
    let first = into.join(format!("{name}.{extension}"));
    if !first.exists() {
        return first;
    }
    (2..10_000)
        .map(|n| into.join(format!("{name} ({n}).{extension}")))
        .find(|file| !file.exists())
        .unwrap_or(first)
}

/// `entries` as a zip archive of stored (uncompressed) files, names
/// in UTF-8. Files over 4 GiB do not fit this form and are refused.
fn zip_bytes(entries: &[(String, Vec<u8>)]) -> std::io::Result<Vec<u8>> {
    let too_big = || std::io::Error::other("an attachment is too large to zip");
    let mut out: Vec<u8> = Vec::new();
    let mut central: Vec<u8> = Vec::new();
    for (name, bytes) in entries {
        let size = u32::try_from(bytes.len()).map_err(|_| too_big())?;
        let name_len = u16::try_from(name.len()).map_err(|_| too_big())?;
        let offset = u32::try_from(out.len()).map_err(|_| too_big())?;
        let crc = crc32(bytes);
        // Local file header, then the name and the bytes.
        out.extend_from_slice(&0x0403_4b50_u32.to_le_bytes());
        out.extend_from_slice(&20_u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0x0800_u16.to_le_bytes()); // UTF-8 names
        out.extend_from_slice(&0_u16.to_le_bytes()); // stored
        out.extend_from_slice(&0_u16.to_le_bytes()); // time
        out.extend_from_slice(&0x21_u16.to_le_bytes()); // 1980-01-01
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes()); // no extra field
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(bytes);
        // The same entry in the central directory, written at the end.
        central.extend_from_slice(&0x0201_4b50_u32.to_le_bytes());
        central.extend_from_slice(&20_u16.to_le_bytes()); // made by
        central.extend_from_slice(&20_u16.to_le_bytes()); // version needed
        central.extend_from_slice(&0x0800_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0x21_u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&name_len.to_le_bytes());
        central.extend_from_slice(&[0_u8; 12]); // extra, comment, disk, attributes
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let count = u16::try_from(entries.len()).map_err(|_| too_big())?;
    let central_at = u32::try_from(out.len()).map_err(|_| too_big())?;
    let central_len = u32::try_from(central.len()).map_err(|_| too_big())?;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50_u32.to_le_bytes());
    out.extend_from_slice(&[0_u8; 4]); // this disk, and the directory's
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&central_len.to_le_bytes());
    out.extend_from_slice(&central_at.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes()); // no comment
    Ok(out)
}

/// The CRC-32 (IEEE) a zip entry carries.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0_u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0_u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::text_message;

    fn export(group: bool) -> Export {
        Export {
            chat: ChatId::new("120363403574135500@g.us"),
            title: "Ana / Bia".into(),
            group,
            names: Arc::default(),
            phones: HashMap::new(),
            words: Words {
                you: "You",
                deleted: "This message was deleted",
                kinds: Vec::new(),
                attached: "file attached",
            },
            theme: natizap_ui::theme::NATIVE[0].1,
            options: ExportOptions::default(),
            live: None,
        }
    }

    #[test]
    fn writes_text_as_whatsapp_does_and_a_page_beside_it() -> std::io::Result<()> {
        let dir = std::env::temp_dir().join(format!("natizap-export-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir)?;
        let mut deleted = text_message("2", 1_000_060, false, "gone");
        deleted.deleted = true;
        let messages = [text_message("1", 1_000_000, true, "<b>hi</b>"), deleted];
        let page = export(false).write(&messages, &dir)?;
        assert_eq!(
            page.parent(),
            Some(dir.join("Ana _ Bia - YAYAChats").as_path())
        );
        let text = fs::read_to_string(dir.join("Ana _ Bia - YAYAChats").join("chat.txt"))?;
        let lines: Vec<&str> = text.lines().map(|line| &line[19..]).collect();
        assert_eq!(
            lines,
            ["You: <b>hi</b>", "Ana / Bia: This message was deleted"]
        );
        let html = fs::read_to_string(&page)?;
        assert!(html.contains("&lt;b&gt;hi&lt;/b&gt;"));
        assert!(!html.contains("<b>hi"));
        // A second export of the same chat keeps the first.
        let again = export(false).write(&messages, &dir)?;
        assert_ne!(again, page);
        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn group_export_names_a_lid_sender_by_their_number() -> std::io::Result<()> {
        let dir = std::env::temp_dir().join(format!("natizap-export-lid-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir)?;
        // A sender WhatsApp addressed by LID, paired with their number
        // on the message itself, with no name kept anywhere: the
        // export shows the number, never the raw LID. A chosen name
        // shows with the number beside it.
        let mut numbered = text_message("1", 1_000_000, false, "fuel");
        numbered.sender = Some(ChatId::new("78375167217883@lid"));
        numbered.sender_phone = Some(ChatId::new("260978754792@s.whatsapp.net"));
        let mut chosen = text_message("2", 1_000_060, false, "ok");
        chosen.sender = Some(ChatId::new("78375167217884@lid"));
        chosen.sender_phone = Some(ChatId::new("260964124007@s.whatsapp.net"));
        chosen.author = Some("John Kabaghe".into());
        export(true).write(&[numbered, chosen], &dir)?;
        let text = fs::read_to_string(dir.join("Ana _ Bia - YAYAChats").join("chat.txt"))?;
        assert!(text.contains("+260 978 754 792: fuel"), "{text}");
        assert!(
            text.contains("~ John Kabaghe  +260 964 124 007: ok"),
            "{text}"
        );
        assert!(!text.contains("@lid"), "{text}");
        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn group_export_pairs_a_history_sender_from_the_roster() -> std::io::Result<()> {
        let dir =
            std::env::temp_dir().join(format!("natizap-export-roster-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir)?;
        // A history message carries no pairing and no chosen name;
        // the roster's pairing alone names its sender by number.
        let mut old = text_message("1", 1_000_000, false, "fuel");
        old.sender = Some(ChatId::new("78375167217883@lid"));
        let mut export = export(true);
        export.phones.insert(
            ChatId::new("78375167217883@lid"),
            ChatId::new("260978754792@s.whatsapp.net"),
        );
        export.write(&[old], &dir)?;
        let text = fs::read_to_string(dir.join("Ana _ Bia - YAYAChats").join("chat.txt"))?;
        assert!(text.contains("+260 978 754 792: fuel"), "{text}");
        assert!(!text.contains("@lid"), "{text}");
        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn writes_json_in_the_tool_shape_for_the_range() -> std::io::Result<()> {
        let dir = std::env::temp_dir().join(format!("natizap-export-json-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("photo.jpg"), b"one")?;
        let mut photo = text_message("2", 1_000_060, false, "fuel");
        photo.kind = ContentKind::Photo;
        photo.sender = Some(ChatId::new("78375167217883@lid"));
        photo.sender_phone = Some(ChatId::new("260978754792@s.whatsapp.net"));
        photo.author = Some("Fleet".into());
        photo.media_file = Some(dir.join("photo.jpg"));
        let old = text_message("0", 10, false, "too old");
        let mut export = export(true);
        export.options = ExportOptions {
            format: ExportFormat::Json,
            include_media: true,
            from: Some(999_999),
            to: Some(1_000_120),
            fuel_opened: false,
        };
        let path = export.write(&[old, photo], &dir)?;
        assert_eq!(
            path.file_name().and_then(|name| name.to_str()),
            Some("chat.json")
        );
        let value: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path)?).expect("valid json");
        assert_eq!(value["title"], "Ana / Bia");
        assert_eq!(value["from"], 999_999);
        assert_eq!(value["to"], 1_000_120);
        assert_eq!(value["count"], 1);
        assert_eq!(value["truncated"], false);
        let message = &value["messages"][0];
        assert_eq!(message["from"], "~ Fleet  +260 978 754 792");
        assert_eq!(message["kind"], "Photo");
        assert_eq!(message["file"], "media/photo.jpg");
        assert_eq!(value["media"][0]["message_id"], "2");
        assert_eq!(value["media"][0]["size"], 3);
        assert!(path.with_file_name("media/photo.jpg").is_file());
        assert!(!path.with_file_name("chat.txt").exists());
        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn zips_only_the_range_asked_for_and_numbers_colliding_names() -> std::io::Result<()> {
        let dir = std::env::temp_dir().join(format!("natizap-export-zip-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("a"))?;
        fs::create_dir_all(dir.join("b"))?;
        fs::write(dir.join("a/photo.jpg"), b"one")?;
        fs::write(dir.join("b/photo.jpg"), b"two")?;
        let mut first = text_message("1", 1_000_000, false, "first");
        first.media_file = Some(dir.join("a/photo.jpg"));
        let mut second = text_message("2", 1_000_060, false, "second");
        second.media_file = Some(dir.join("b/photo.jpg"));
        let old = text_message("0", 10, false, "too old");
        let mut export = export(false);
        export.options = ExportOptions {
            format: ExportFormat::Zip,
            include_media: true,
            from: Some(999_999),
            to: None,
            fuel_opened: false,
        };
        let path = export.write(&[old, first, second], &dir)?;
        assert_eq!(path.extension().and_then(|ext| ext.to_str()), Some("zip"));
        let bytes = fs::read(&path)?;
        // Stored entries: each name stands in the archive, and the
        // text itself is readable in place.
        let archive = String::from_utf8_lossy(&bytes);
        for name in [
            "chat.txt",
            "chat.html",
            "chat.json",
            "media/photo.jpg",
            "media/photo (2).jpg",
        ] {
            assert!(archive.contains(name), "{name} in the zip");
        }
        assert!(!archive.contains("too old"));
        assert!(archive.contains("second"));
        assert_eq!(&bytes[..4], b"PK\x03\x04");
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        // Without media, the folder holds only the text asked for.
        export.options = ExportOptions {
            format: ExportFormat::Text,
            include_media: false,
            from: None,
            to: None,
            fuel_opened: false,
        };
        let text_only = export.write(&[text_message("3", 1_000_120, true, "hi")], &dir)?;
        assert_eq!(
            text_only.file_name().and_then(|name| name.to_str()),
            Some("chat.txt")
        );
        assert!(!text_only.with_file_name("chat.html").exists());
        assert!(!text_only.with_file_name("media").exists());
        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }
}
