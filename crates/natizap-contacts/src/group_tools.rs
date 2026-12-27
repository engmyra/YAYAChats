//! Group tools in a group's profile, for its admins: exporting the
//! member list as CSV, seeing who has not written in the history on
//! this computer, and adding members in bulk from pasted numbers.
//! Adding goes one by one through the same member change an admin's
//! Add members uses, so privacy refusals come back per person.

mod view;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::{AppContext as _, ClipboardItem, Context, Entity, SharedString};
use natizap_protocol::{ChatId, MemberChange, Role};
use natizap_ui::{TextInput, Tr as _, fill};

use crate::members::{Listed, listed};
use crate::panel::ProfilePanel;

/// Which inactive members show: none in this many days, or none ever
/// in the history on this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Inactive {
    Days(u32),
    Never,
}

/// Which members an export or a copy of the numbers takes: all of
/// them, only those saved in the address book, or only the rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Export {
    All,
    Saved,
    Unsaved,
}

impl Export {
    /// Whether `member` is taken. This account counts as saved: it
    /// is never one of the unsaved numbers being collected.
    fn takes(self, member: &Listed) -> bool {
        match self {
            Self::All => true,
            Self::Saved => member.saved || member.own,
            Self::Unsaved => !member.saved && !member.own,
        }
    }

    /// What the file is called, after the group's name.
    fn suffix(self) -> &'static str {
        match self {
            Self::All => "members",
            Self::Saved => "members-saved",
            Self::Unsaved => "members-unsaved",
        }
    }
}

/// Pasted numbers as read: who to add, what could not be read, and
/// how many are in the group already.
#[derive(Debug, Clone, Default)]
pub(crate) struct Parsed {
    pub(crate) people: Vec<ChatId>,
    pub(crate) invalid: Vec<String>,
    pub(crate) already: usize,
}

/// Adding in bulk: the field, the numbers waiting for confirmation,
/// and how far the adding has got.
#[derive(Debug)]
pub(crate) struct Bulk {
    pub(crate) input: Entity<TextInput>,
    pub(crate) confirm: Option<Parsed>,
    /// Added so far, and how many there are to add.
    pub(crate) progress: Option<(usize, usize)>,
    pub(crate) stop: bool,
}

/// The tools' state in the panel.
#[derive(Debug, Default)]
pub(crate) struct ToolsState {
    /// When each member last wrote in the history on this computer,
    /// by address, once the app has read it.
    pub(crate) last_active: Option<Arc<HashMap<ChatId, i64>>>,
    pub(crate) inactive: Option<Inactive>,
    pub(crate) bulk: Option<Bulk>,
    /// What the last tool did, or why it could not.
    pub(crate) note: Option<SharedString>,
    /// Who could not be added in bulk, and why, by number.
    pub(crate) failures: Vec<(String, String)>,
}

impl ProfilePanel {
    /// Shows when each member last wrote, from the history on this
    /// computer only, as the app read it.
    pub fn set_last_active(&mut self, last_active: HashMap<ChatId, i64>, cx: &mut Context<Self>) {
        self.tools.last_active = Some(Arc::new(last_active));
        cx.notify();
    }

    /// The members `which` takes, as listed.
    fn members_for(&self, which: Export, cx: &Context<Self>) -> Vec<Listed> {
        let Some(group) = &self.group else {
            return Vec::new();
        };
        listed(&group.members, &self.names, |address| {
            self.protocol.read(cx).is_own(address)
        })
        .into_iter()
        .filter(|member| which.takes(member))
        .collect()
    }

    /// Writes the member list as CSV where the user picks, starting in
    /// the downloads folder as saving an attachment does: name,
    /// number (`+` and digits with country code, blank only when the
    /// group shares no number for them), admin, saved contact, and
    /// joined — WhatsApp does not say when someone joined, so that
    /// column stays blank.
    pub(crate) fn export_members(&mut self, which: Export, cx: &mut Context<Self>) {
        if self.group.is_none() {
            return;
        }
        let members = self.members_for(which, cx);
        let mut text = String::from("name,number,admin,saved_contact,joined\n");
        for member in &members {
            let name = if member.own {
                self.title.to_string()
            } else {
                member.name.trim_start_matches("~ ").to_owned()
            };
            let admin = if member.role == Role::Member {
                "no"
            } else {
                "yes"
            };
            let saved = if member.saved || member.own {
                "yes"
            } else {
                "no"
            };
            text.push_str(&format!(
                "{},{},{},{},\n",
                csv_field(&name),
                csv_field(member.number.as_deref().unwrap_or_default()),
                admin,
                saved
            ));
        }
        let Some(dir) = dirs::download_dir().or_else(dirs::home_dir) else {
            self.tools.note = Some(cx.tr("No folder to save the member list in").into());
            cx.notify();
            return;
        };
        let file = format!("{}-{}.csv", file_name(&self.title), which.suffix());
        let picking = cx.prompt_for_new_path(&dir, Some(&file));
        cx.spawn(async move |this, cx| {
            let dest = match picking.await {
                Ok(Ok(Some(dest))) => dest,
                Ok(Ok(None)) | Err(_) => return,
                Ok(Err(error)) => {
                    tracing::warn!(%error, "could not ask where to save the member list");
                    return;
                }
            };
            let written = cx
                .background_spawn(async move { std::fs::write(&dest, text) })
                .await;
            let _ = this.update(cx, |panel, cx| {
                panel.tools.note = Some(match written {
                    Ok(()) => cx.tr("Member list exported").into(),
                    Err(error) => {
                        tracing::warn!(%error, "could not export the member list");
                        cx.tr("Could not export the member list").into()
                    }
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// Copies the numbers `which` takes, one per line as `+` and
    /// digits with country code, ready to paste elsewhere. Members
    /// the group shares no number for are left out and counted in
    /// the note when there are any.
    pub(crate) fn copy_numbers(&mut self, which: Export, cx: &mut Context<Self>) {
        let members = self.members_for(which, cx);
        let numbers: Vec<&str> = members
            .iter()
            .filter_map(|member| member.number.as_deref())
            .collect();
        if numbers.is_empty() {
            self.tools.note = Some(cx.tr("No numbers to copy").into());
            cx.notify();
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(numbers.join("\n")));
        let missing = members.len() - numbers.len();
        self.tools.note = Some(
            if missing == 0 {
                fill(
                    cx.tr("{count} numbers copied"),
                    &[("count", &numbers.len().to_string())],
                )
            } else {
                fill(
                    cx.tr("{count} numbers copied; {missing} members share no number"),
                    &[
                        ("count", &numbers.len().to_string()),
                        ("missing", &missing.to_string()),
                    ],
                )
            }
            .into(),
        );
        cx.notify();
    }

    /// Reads the pasted numbers and asks before adding anyone.
    pub(crate) fn check_bulk(&mut self, cx: &mut Context<Self>) {
        let Some(bulk) = &self.tools.bulk else {
            return;
        };
        let text = bulk.input.read(cx).text().to_owned();
        let existing: HashSet<String> = self
            .group
            .as_ref()
            .map(|group| {
                group
                    .members
                    .iter()
                    .filter_map(|member| {
                        member
                            .phone
                            .as_ref()
                            .or(Some(&member.address))
                            .and_then(digits_of)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let parsed = parse_numbers(&text, &existing);
        if let Some(bulk) = &mut self.tools.bulk {
            bulk.confirm = Some(parsed);
        }
        self.tools.failures.clear();
        self.tools.note = None;
        cx.notify();
    }

    /// Adds `people` one by one, saying how far it has got and who
    /// could not be added and why.
    pub(crate) fn add_in_bulk(&mut self, people: Vec<ChatId>, cx: &mut Context<Self>) {
        if people.is_empty() || self.admin.busy {
            return;
        }
        // Privacy already refused a direct add for these people:
        // the bulk path must not send them again either, or it
        // walks around the single-add guard (fix339).
        let mut skipped: Vec<ChatId> = Vec::new();
        let people: Vec<ChatId> = people
            .into_iter()
            .filter(|person| {
                if crate::group_admin::invite_only::contains(&self.chat, person) {
                    skipped.push(person.clone());
                    false
                } else {
                    true
                }
            })
            .collect();
        if !skipped.is_empty() {
            // As in the single add: skipped here means nothing
            // was sent, so this line is the guard's only trace.
            natizap_ui::log_note(&format!(
                "bulk add refused locally count={}: privacy already refused",
                skipped.len()
            ));
        }
        if people.is_empty() {
            self.tools.note = Some(
                cx.tr(
                    "Their privacy does not allow a direct add. Send them the invite link below.",
                )
                .into(),
            );
            cx.notify();
            return;
        }
        if let Some(minutes) = self.add_cooldown_minutes() {
            self.tools.note = Some(
                fill(
                    cx.tr("Adding is resting after a refused add. Wait {minutes} minutes, or add from the phone."),
                    &[("minutes", &minutes.to_string())],
                )
                .into(),
            );
            cx.notify();
            return;
        }
        self.admin.busy = true;
        if let Some(bulk) = &mut self.tools.bulk {
            bulk.confirm = None;
            bulk.progress = Some((0, people.len()));
            bulk.stop = false;
        }
        self.tools.failures.clear();
        for person in skipped {
            let number = person
                .phone_number()
                .unwrap_or_else(|| person.as_str().to_owned());
            self.tools.failures.push((
                number,
                "not added: privacy already refused a direct add; send them the group invite link from the profile"
                    .to_owned(),
            ));
        }
        self.tools.note = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let total = people.len();
            let mut added = 0_usize;
            for (index, person) in people.into_iter().enumerate() {
                let number = person
                    .phone_number()
                    .unwrap_or_else(|| person.as_str().to_owned());
                natizap_ui::log_note("bulk add asked count=1");
                let adding = this.update(cx, |panel, cx| {
                    let bulk = panel.tools.bulk.as_mut()?;
                    if bulk.stop {
                        return None;
                    }
                    bulk.progress = Some((index, total));
                    cx.notify();
                    let chat = panel.chat.clone();
                    Some(panel.protocol.read(cx).change_group_members(
                        &chat,
                        MemberChange::Add,
                        std::slice::from_ref(&person),
                        cx,
                    ))
                });
                let Ok(Some(adding)) = adding else {
                    break;
                };
                // A privacy refusal also stands the person in
                // the kept invite-only guard, so no later add, single or bulk,
                // sends them again (fix339). An unresolved LID is
                // not a privacy refusal and does not.
                let (failure, privacy_refused) = match adding.await {
                    Ok((refused_people, detail)) if refused_people.is_empty() => {
                        natizap_ui::log_note(&format!(
                            "bulk add answered refused=0 {detail}"
                        ));
                        (None, false)
                    }
                    Ok((_, detail)) => {
                        natizap_ui::log_note(&format!(
                            "bulk add answered refused=1 {detail}"
                        ));
                        let privacy = detail.contains("mode=disabled")
                            || !detail.contains("unresolved=")
                            || detail.contains("unresolved=0");
                        (
                            Some(
                                "not added: privacy may not allow it; send them the group invite link from the profile"
                                    .to_owned(),
                            ),
                            privacy,
                        )
                    }
                    Err(error) => {
                        natizap_ui::log_note(&format!(
                            "bulk add failed error={error}"
                        ));
                        (Some(error.to_string()), false)
                    }
                };
                let stop_run = failure.is_some();
                if failure.is_none() {
                    added += 1;
                }
                let _ = this.update(cx, |panel, cx| {
                    if privacy_refused {
                        crate::group_admin::invite_only::add(&panel.chat, &person);
                    }
                    if failure.is_none() {
                        crate::group_admin::invite_only::remove(&panel.chat, &person);
                    }
                    if let Some(reason) = failure {
                        panel.tools.failures.push((number, reason));
                    }
                    if let Some(bulk) = &mut panel.tools.bulk {
                        bulk.progress = Some((index + 1, total));
                    }
                    cx.notify();
                });
                if stop_run {
                    natizap_ui::log_note("bulk add stopped at first refusal/error");
                    let _ = this.update(cx, |panel, _| {
                        panel.admin.add_cooldown_until = Some(
                            std::time::Instant::now()
                                + std::time::Duration::from_secs(600),
                        );
                    });
                    natizap_ui::log_note(
                        "add cooldown started after bulk refusal (600s)",
                    );
                    break;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(3))
                    .await;
            }
            let _ = this.update(cx, |panel, cx| {
                panel.admin.busy = false;
                if let Some(bulk) = &mut panel.tools.bulk {
                    bulk.progress = None;
                }
                panel.tools.note = Some(
                    fill(
                        cx.tr("{added} of {total} added"),
                        &[("added", &added.to_string()), ("total", &total.to_string())],
                    )
                    .into(),
                );
                // No reload after a bulk run, refused or not:
                // routing + full metadata + join requests right
                // after adds is the burst fix328 removed from
                // the single-add path (fix332).
                cx.notify();
            });
        })
        .detach();
    }
}

/// The numbers in `text`, one per line or split by commas, normalized
/// to digits with their country code: `+55 11 98765-4321`,
/// `0055…` and `5511987654321` are the same person. Numbers already
/// in the group (`existing`, by digits) are counted, not added again.
pub(crate) fn parse_numbers(text: &str, existing: &HashSet<String>) -> Parsed {
    let mut parsed = Parsed::default();
    let mut seen: HashSet<String> = HashSet::new();
    for token in text.split(['\n', '\r', ',', ';']) {
        let token = token.trim();
        if token.is_empty() {
            continue;
        }
        let Some(digits) = normalize(token) else {
            parsed.invalid.push(token.to_owned());
            continue;
        };
        if !seen.insert(digits.clone()) {
            continue;
        }
        if existing.contains(&digits) {
            parsed.already += 1;
            continue;
        }
        parsed
            .people
            .push(ChatId::new(&format!("{digits}@s.whatsapp.net")));
    }
    parsed
}

/// `token` as digits with country code, when it reads as a phone
/// number: 8 to 15 digits, written with the signs numbers use.
fn normalize(token: &str) -> Option<String> {
    if !token
        .chars()
        .all(|c| c.is_ascii_digit() || " +-().".contains(c))
    {
        return None;
    }
    let digits: String = token.chars().filter(char::is_ascii_digit).collect();
    let digits = digits.strip_prefix("00").unwrap_or(&digits);
    (8..=15).contains(&digits.len()).then(|| digits.to_owned())
}

/// The digits of a phone-number address, when it carries one.
fn digits_of(address: &ChatId) -> Option<String> {
    let user = address.as_str().strip_suffix("@s.whatsapp.net")?;
    user.chars()
        .all(|c| c.is_ascii_digit())
        .then(|| user.to_owned())
}

/// One CSV field, quoted when it holds a comma, quote or new line.
fn csv_field(text: &str) -> String {
    if text.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_owned()
    }
}

/// `title` as a file name may hold it.
fn file_name(title: &str) -> String {
    let name: String = title
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_".contains(c) {
                c
            } else {
                '-'
            }
        })
        .collect();
    let name = name.trim().trim_matches('-').trim();
    if name.is_empty() {
        "group".to_owned()
    } else {
        name.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pasted_numbers_normalize_and_dedupe() {
        let existing = HashSet::from(["5511911111111".to_owned()]);
        let parsed = parse_numbers(
            "+55 11 98765-4321\n0055 11 98765 4321, 5511911111111; not a number\n123",
            &existing,
        );
        assert_eq!(parsed.people.len(), 1);
        assert_eq!(parsed.people[0].as_str(), "5511987654321@s.whatsapp.net");
        assert_eq!(parsed.already, 1);
        assert_eq!(parsed.invalid, ["not a number", "123"]);
    }
}
