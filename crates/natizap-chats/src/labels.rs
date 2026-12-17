//! Colored labels put on chats, kept in `labels.conf` beside
//! `chats.db`, and synced with the phone's lists through WhatsApp's
//! app state when sync is on.
//!
//! A label the phone knows carries its id there (`remote`); one made
//! here and not yet sent has none. Every change is stamped, here and
//! on the phone, and the newer stamp wins when the two disagree
//! (last write wins): the phone replays its whole label state on
//! every launch, so an older replay must never undo a newer local
//! change whose push is still in flight or failed. Deletions and
//! unassignments leave tombstones for the same reason, and an
//! association that arrives before its label's definition is kept
//! aside until the definition lands.
//!
//! Only the phone's custom lists are taken in. Its built-in lists
//! (Unread, Favorites, Groups, …) and predefined business labels
//! already have their own places in natizap, and editing them from
//! here would fight the phone; they are logged and left alone.

use std::collections::HashMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use natizap_protocol::{ChatId, PhoneLabel};
use natizap_ui::theme::LABEL_COLORS;

mod phone;

pub(crate) use phone::{PhoneAssign, PhoneEdit};

/// The kind number of a custom list (`LabelEditAction.ListType`).
const CUSTOM: i32 = 5;

/// The most labels there may be in total. Making one past this is
/// refused here; labels already past it (made before the cap, or
/// arrived from the phone) are kept and shown, and no new one can
/// be made until deletions bring the total below the cap.
pub(crate) const MAX_LABELS: usize = 8;

/// One label: what it is called, which palette color its dot wears,
/// and what the phone calls it, once it knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Label {
    pub(crate) name: String,
    /// A key of [`LABEL_COLORS`].
    pub(crate) color: &'static str,
    /// The phone's side of this label, once synced.
    pub(crate) remote: Option<Remote>,
    /// When it last changed, here or on the phone (Unix ms).
    pub(crate) updated_ms: i64,
}

/// A label as the phone keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Remote {
    pub(crate) id: String,
    /// The phone is known to hold this label: it arrived from the
    /// phone, or a send of its definition succeeded. A label made
    /// here carries an id from the moment it is first sent, so the
    /// id alone never proved the phone accepted it — a created label
    /// whose send failed used to count as synced and silently never
    /// reach the phone.
    pub(crate) confirmed: bool,
    /// WhatsApp's color index, kept as sent so a color natizap's
    /// smaller palette only approximates round-trips unchanged.
    pub(crate) color: i32,
    pub(crate) kind: Option<i32>,
    pub(crate) order: Option<i32>,
    pub(crate) predefined: Option<i32>,
}

/// Whether a chat carries a label, and when that last changed. Off
/// entries are tombstones: a replayed older "on" must not undo them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Assign {
    on: bool,
    updated_ms: i64,
}

/// An association for a label whose definition has not arrived yet.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Orphan {
    remote_id: String,
    chat: ChatId,
    on: bool,
    updated_ms: i64,
}

/// Every label, which chats carry each, and the sync leftovers
/// (tombstones and associations waiting for their label).
#[derive(Debug)]
pub(crate) struct Labels {
    pub(crate) all: Vec<Label>,
    assigned: HashMap<ChatId, HashMap<String, Assign>>,
    orphans: Vec<Orphan>,
    /// Labels deleted here or on the phone: id and when.
    gone: Vec<(String, i64)>,
    /// Whether labels sync with the phone at all.
    sync: bool,
}

impl Default for Labels {
    fn default() -> Self {
        Self {
            all: Vec::new(),
            assigned: HashMap::new(),
            orphans: Vec::new(),
            gone: Vec::new(),
            // On unless the user turned it off: incoming changes are
            // idempotent and stamped, and a failed push never undoes
            // the local change.
            sync: true,
        }
    }
}

impl Labels {
    /// Reads `path`; a missing or unreadable file is no labels yet.
    /// Lines from before sync (three fields) still read.
    pub(crate) fn load(path: &Path) -> Self {
        let mut labels = Self::default();
        let Ok(text) = std::fs::read_to_string(path) else {
            return labels;
        };
        for line in text.lines() {
            let parts: Vec<&str> = line.split('\t').collect();
            match parts.as_slice() {
                ["sync", on] => labels.sync = *on != "off",
                ["label", name, color, rest @ ..] if !name.is_empty() => {
                    if !labels.all.iter().any(|label| label.name == *name) {
                        labels.all.push(Label {
                            name: (*name).to_owned(),
                            color: color_key(color),
                            remote: remote_of(rest),
                            updated_ms: number(rest.get(5)),
                        });
                    }
                }
                ["assign", chat, name, rest @ ..] => {
                    labels
                        .assigned
                        .entry(ChatId::new(chat))
                        .or_default()
                        .insert(
                            (*name).to_owned(),
                            Assign {
                                on: rest.first() != Some(&"off"),
                                updated_ms: number(rest.get(1)),
                            },
                        );
                }
                ["orphan", remote_id, chat, on, updated] => labels.orphans.push(Orphan {
                    remote_id: (*remote_id).to_owned(),
                    chat: ChatId::new(chat),
                    on: *on != "off",
                    updated_ms: number(Some(updated)),
                }),
                ["gone", remote_id, updated] => {
                    labels
                        .gone
                        .push(((*remote_id).to_owned(), number(Some(updated))));
                }
                _ => {}
            }
        }
        // Assignments to labels that no longer exist mean nothing.
        let known: Vec<&str> = labels.all.iter().map(|label| label.name.as_str()).collect();
        for names in labels.assigned.values_mut() {
            names.retain(|name, _| known.contains(&name.as_str()));
        }
        labels.assigned.retain(|_, names| !names.is_empty());
        labels
    }

    /// Writes every label, assignment and tombstone to `path`.
    /// Moves the labels put on the chats in `moves` onto the address each
    /// moved to, so a label put on a chat while it was known by its LID
    /// address stays on the chat at its phone number. Where both
    /// addresses carry the same label the later change wins, so a
    /// tombstone that came after an "on" is not undone by the merge.
    /// An association still waiting for its label moves with the chat.
    /// Returns the chats something was moved for; a second run finds
    /// nothing left to do.
    pub(crate) fn move_chats(&mut self, moves: &[(ChatId, ChatId)]) -> Vec<(ChatId, ChatId)> {
        let mut moved: Vec<(ChatId, ChatId)> = Vec::new();
        for (from, to) in moves {
            if from == to {
                continue;
            }
            let mut touched = false;
            if let Some(assigns) = self.assigned.remove(from) {
                let target = self.assigned.entry(to.clone()).or_default();
                for (label, assign) in assigns {
                    match target.get(&label) {
                        Some(kept) if kept.updated_ms >= assign.updated_ms => {}
                        _ => {
                            target.insert(label, assign);
                        }
                    }
                }
                touched = true;
            }
            for orphan in self
                .orphans
                .iter_mut()
                .filter(|orphan| orphan.chat == *from)
            {
                orphan.chat = to.clone();
                touched = true;
            }
            if touched {
                moved.push((from.clone(), to.clone()));
            }
        }
        moved
    }

    pub(crate) fn save(&self, path: &Path) {
        let mut text = format!("sync\t{}\n", if self.sync { "on" } else { "off" });
        for label in &self.all {
            let remote = label.remote.as_ref().map_or_else(
                || "-\t-\t-\t-\t-".to_owned(),
                |remote| {
                    format!(
                        "{}\t{}\t{}\t{}\t{}",
                        remote.id,
                        remote.color,
                        shown(remote.kind),
                        shown(remote.order),
                        shown(remote.predefined)
                    )
                },
            );
            let confirmed = label.remote.as_ref().is_some_and(|remote| remote.confirmed);
            text.push_str(&format!(
                "label\t{}\t{}\t{remote}\t{}\t{}\n",
                label.name,
                label.color,
                label.updated_ms,
                if confirmed { "on" } else { "off" }
            ));
        }
        let mut assigned: Vec<_> = self.assigned.iter().collect();
        assigned.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
        for (chat, names) in assigned {
            let mut names: Vec<_> = names.iter().collect();
            names.sort_by(|a, b| a.0.cmp(b.0));
            for (name, assign) in names {
                text.push_str(&format!(
                    "assign\t{}\t{name}\t{}\t{}\n",
                    chat.as_str(),
                    if assign.on { "on" } else { "off" },
                    assign.updated_ms
                ));
            }
        }
        for orphan in &self.orphans {
            text.push_str(&format!(
                "orphan\t{}\t{}\t{}\t{}\n",
                orphan.remote_id,
                orphan.chat.as_str(),
                if orphan.on { "on" } else { "off" },
                orphan.updated_ms
            ));
        }
        for (remote_id, updated_ms) in &self.gone {
            text.push_str(&format!("gone\t{remote_id}\t{updated_ms}\n"));
        }
        if let Err(error) = std::fs::write(path, text) {
            tracing::warn!(%error, path = %path.display(), "could not keep the labels");
        }
    }

    /// Whether labels sync with the phone.
    pub(crate) fn sync(&self) -> bool {
        self.sync
    }

    /// Turns sync with the phone on or off.
    pub(crate) fn set_sync(&mut self, on: bool) {
        self.sync = on;
    }

    /// How many labels the phone is known to hold. A label made here
    /// counts only once a send of it succeeded or the phone sent it
    /// back; an id given out locally is not proof.
    pub(crate) fn synced_count(&self) -> usize {
        self.all
            .iter()
            .filter(|label| label.remote.as_ref().is_some_and(|remote| remote.confirmed))
            .count()
    }

    /// Marks the label with phone id `id` as held by the phone, once
    /// sending its definition succeeded. Returns whether it changed.
    pub(crate) fn confirm_remote(&mut self, id: &str) -> bool {
        let Some(remote) = self
            .all
            .iter_mut()
            .filter_map(|label| label.remote.as_mut())
            .find(|remote| remote.id == id)
        else {
            return false;
        };
        let changed = !remote.confirmed;
        remote.confirmed = true;
        changed
    }

    /// The label called `name`, when there is one.
    pub(crate) fn get(&self, name: &str) -> Option<&Label> {
        self.all.iter().find(|label| label.name == name)
    }

    /// Whether another label may be made: the total is below
    /// [`MAX_LABELS`]. At or past the cap (an older set, or the
    /// phone's), deletions must bring it below first.
    pub(crate) fn can_add(&self) -> bool {
        self.all.len() < MAX_LABELS
    }

    /// Adds a label called `name` wearing `color`; `false` when the name
    /// is empty, holds a tab, is taken already, or the total is
    /// already at [`MAX_LABELS`].
    pub(crate) fn add(&mut self, name: &str, color: &'static str) -> bool {
        let name = name.trim();
        if name.is_empty() || name.contains('\t') || self.get(name).is_some() || !self.can_add() {
            return false;
        }
        self.all.push(Label {
            name: name.to_owned(),
            color,
            remote: None,
            updated_ms: now_ms(),
        });
        true
    }

    /// Removes the label called `name` and every assignment of it,
    /// handing back what was removed so its deletion can be sent.
    pub(crate) fn remove(&mut self, name: &str) -> Option<Label> {
        let at = self.all.iter().position(|label| label.name == name)?;
        let label = self.all.remove(at);
        for names in self.assigned.values_mut() {
            names.remove(name);
        }
        self.assigned.retain(|_, names| !names.is_empty());
        if let Some(remote) = &label.remote {
            self.remember_gone(&remote.id, now_ms());
        }
        Some(label)
    }

    /// Renames the label called `old` to `new`, wearing `color` from
    /// now on, and moves every assignment with it; `false` when `new`
    /// is empty, holds a tab, or another label has it already.
    pub(crate) fn rename(&mut self, old: &str, new: &str, color: &'static str) -> bool {
        let new = new.trim();
        if new.is_empty() || new.contains('\t') || (new != old && self.get(new).is_some()) {
            return false;
        }
        let Some(label) = self.all.iter_mut().find(|label| label.name == old) else {
            return false;
        };
        label.name = new.to_owned();
        label.color = color;
        label.updated_ms = now_ms();
        // The phone's exact color index survives an edit that keeps
        // the palette color it was shown as.
        if let Some(remote) = &mut label.remote
            && bucket(remote.color) != color
        {
            remote.color = color_index(color);
        }
        if new != old {
            for names in self.assigned.values_mut() {
                if let Some(assign) = names.remove(old) {
                    names.insert(new.to_owned(), assign);
                }
            }
        }
        true
    }

    /// Moves the label called `name` one place left (`step` -1) or
    /// right (+1) among the pills, swapping with its neighbour.
    /// The order is the order of `all`, which `save` writes and
    /// `load` reads back, so the arrangement survives a restart.
    /// Both labels are stamped and every phone-known label's order
    /// is renumbered to its place, so the phone is sent the new
    /// arrangement. Hands back the neighbour it swapped with, or
    /// `None` at the end it already sits at (or for no such label).
    pub(crate) fn move_label(&mut self, name: &str, step: isize) -> Option<String> {
        let at = self.all.iter().position(|label| label.name == name)?;
        let to = at.checked_add_signed(step)?;
        if to >= self.all.len() {
            return None;
        }
        let neighbour = self.all[to].name.clone();
        self.all.swap(at, to);
        let now = now_ms();
        for (place, label) in self.all.iter_mut().enumerate() {
            if place == at || place == to {
                label.updated_ms = now;
            }
            if let Some(remote) = &mut label.remote {
                remote.order = i32::try_from(place).ok();
            }
        }
        Some(neighbour)
    }

    /// Puts the label called `name` on `chat`.
    pub(crate) fn assign(&mut self, chat: &ChatId, name: &str) {
        self.set_assign(chat, name, true, now_ms());
    }

    /// Puts `name` on the chat `id` goes by, or takes it off every
    /// address it goes by: an assignment made under an old address
    /// (a phone number since replaced by a lid, say) still counts as
    /// carried, and taking the label off must clear that one too, or
    /// the tick would never go. Returns whether the chat carries it now.
    pub(crate) fn toggle(&mut self, addresses: &[ChatId], id: &ChatId, name: &str) -> bool {
        let now = now_ms();
        if self.carries(addresses, name) || self.carries(std::slice::from_ref(id), name) {
            for chat in addresses.iter().chain([id]) {
                if self
                    .assigned
                    .get(chat)
                    .is_some_and(|names| names.contains_key(name))
                {
                    self.set_assign(chat, name, false, now);
                }
            }
            false
        } else {
            self.set_assign(id, name, true, now);
            true
        }
    }

    /// The labels the chat `id` goes by carries, under any of its
    /// `addresses`, in the order the labels were made.
    pub(crate) fn carried(&self, addresses: &[ChatId], id: &ChatId) -> Vec<&Label> {
        self.all
            .iter()
            .filter(|label| {
                self.carries(addresses, &label.name)
                    || self.carries(std::slice::from_ref(id), &label.name)
            })
            .collect()
    }

    /// Whether any of `addresses` carries the label called `name`.
    pub(crate) fn carries(&self, addresses: &[ChatId], name: &str) -> bool {
        addresses.iter().any(|chat| {
            self.assigned
                .get(chat)
                .and_then(|names| names.get(name))
                .is_some_and(|assign| assign.on)
        })
    }

    /// Every chat assignment of the label called `name`, tombstones
    /// included, for sending the label's members to the phone.
    pub(crate) fn assignments_of(&self, name: &str) -> Vec<(ChatId, bool)> {
        self.assigned
            .iter()
            .filter_map(|(chat, names)| names.get(name).map(|assign| (chat.clone(), assign.on)))
            .collect()
    }

    /// Gives the label called `name` an id on the phone if it has
    /// none yet, and hands back its phone side. The id is a number
    /// past every id seen and past now, as the phone's own are
    /// numbers; whatsapp-rust documents no allocation rule, so this
    /// is the part a phone test has to confirm.
    pub(crate) fn ensure_remote(&mut self, name: &str) -> Option<Remote> {
        let at = self.all.iter().position(|label| label.name == name)?;
        if self.all[at].remote.is_none() {
            let highest = self
                .all
                .iter()
                .filter_map(|label| label.remote.as_ref())
                .map(|remote| remote.id.as_str())
                .chain(self.gone.iter().map(|(id, _)| id.as_str()))
                .chain(self.orphans.iter().map(|orphan| orphan.remote_id.as_str()))
                .filter_map(|id| id.parse::<i64>().ok())
                .max()
                .unwrap_or(0);
            let id = (highest + 1).max(now_ms());
            self.all[at].remote = Some(Remote {
                id: id.to_string(),
                confirmed: false,
                color: color_index(self.all[at].color),
                kind: Some(CUSTOM),
                order: i32::try_from(at).ok(),
                predefined: None,
            });
        }
        self.all[at].remote.clone()
    }

    /// The label called `name` as the phone keeps it, once it has an
    /// id there.
    pub(crate) fn phone_label(&self, name: &str) -> Option<PhoneLabel> {
        let label = self.get(name)?;
        let remote = label.remote.as_ref()?;
        Some(PhoneLabel {
            id: remote.id.clone(),
            name: label.name.clone(),
            color: remote.color,
            kind: remote.kind,
            order: remote.order,
            predefined: remote.predefined,
        })
    }

    fn set_assign(&mut self, chat: &ChatId, name: &str, on: bool, updated_ms: i64) {
        self.assigned
            .entry(chat.clone())
            .or_default()
            .insert(name.to_owned(), Assign { on, updated_ms });
    }
}

/// Now, in Unix milliseconds, for stamping a local change.
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}

/// The palette key `color` names, or the first color for anything else.
fn color_key(color: &str) -> &'static str {
    LABEL_COLORS
        .iter()
        .find(|(key, _)| *key == color)
        .map_or(LABEL_COLORS[0].0, |(key, _)| key)
}

/// WhatsApp's color index for a palette key. WhatsApp's palette is
/// wider than natizap's eight; the index is the key's place here,
/// and a phone color is shown as the key in the same place, cycling.
/// The exact index is kept on the label, so this only decides how a
/// phone color looks here and what a color picked here sends.
fn color_index(color: &str) -> i32 {
    LABEL_COLORS
        .iter()
        .position(|(key, _)| *key == color)
        .and_then(|at| i32::try_from(at).ok())
        .unwrap_or(0)
}

/// The palette key a WhatsApp color index is shown as.
pub(crate) fn bucket(color: i32) -> &'static str {
    let count = i32::try_from(LABEL_COLORS.len()).unwrap_or(1);
    let at = usize::try_from(color.rem_euclid(count)).unwrap_or(0);
    LABEL_COLORS[at].0
}

/// A number kept in the file, or 0 for `-` and anything unreadable.
fn number(text: Option<&&str>) -> i64 {
    text.and_then(|text| text.parse().ok()).unwrap_or(0)
}

/// An optional number as the file keeps it.
fn shown(number: Option<i32>) -> String {
    number.map_or_else(|| "-".to_owned(), |number| number.to_string())
}

/// The phone side kept after a label line's name and color, when the
/// line carries one (five fields, a stamp and whether the phone is
/// known to hold it; older lines have fewer).
fn remote_of(rest: &[&str]) -> Option<Remote> {
    let [id, color, kind, order, predefined, ..] = rest else {
        return None;
    };
    if *id == "-" || id.is_empty() {
        return None;
    }
    let optional = |text: &str| text.parse::<i32>().ok();
    Some(Remote {
        id: (*id).to_owned(),
        // Lines written before this was kept have no such field: not
        // confirmed until the phone replays the label or a send of it
        // succeeds, rather than claimed on the phone unproven.
        confirmed: rest.get(6) == Some(&"on"),
        color: color.parse().unwrap_or(0),
        kind: optional(kind),
        order: optional(order),
        predefined: optional(predefined),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(id: &str) -> ChatId {
        ChatId::new(id)
    }

    #[test]
    fn renaming_moves_every_assignment_and_refuses_a_taken_name() {
        let mut labels = Labels::default();
        assert!(labels.add("VIP", LABEL_COLORS[0].0));
        assert!(labels.add("Work", LABEL_COLORS[1].0));
        labels.assign(&chat("1@s.whatsapp.net"), "VIP");
        assert!(!labels.rename("VIP", "Work", LABEL_COLORS[2].0));
        assert!(!labels.rename("VIP", "  ", LABEL_COLORS[2].0));
        assert!(labels.rename("VIP", "Family", LABEL_COLORS[2].0));
        assert!(labels.carries(&[chat("1@s.whatsapp.net")], "Family"));
        assert!(!labels.carries(&[chat("1@s.whatsapp.net")], "VIP"));
        assert_eq!(labels.all[0].color, LABEL_COLORS[2].0);
        // Keeping the name while only the color changes is allowed.
        assert!(labels.rename("Family", "Family", LABEL_COLORS[3].0));
        assert_eq!(labels.all[0].color, LABEL_COLORS[3].0);
    }

    #[test]
    fn eight_labels_in_total_and_no_ninth_until_one_goes() {
        let mut labels = Labels::default();
        for at in 0..MAX_LABELS {
            assert!(labels.add(&format!("L{at}"), LABEL_COLORS[0].0));
        }
        assert!(!labels.can_add());
        assert!(!labels.add("Ninth", LABEL_COLORS[0].0));
        assert_eq!(labels.all.len(), MAX_LABELS);
        // One deleted: room again.
        assert!(labels.remove("L0").is_some());
        assert!(labels.can_add());
        assert!(labels.add("Ninth", LABEL_COLORS[0].0));
    }

    #[test]
    fn a_set_already_past_eight_is_kept_but_grows_no_more() {
        // As loaded from before the cap, or arrived from the phone:
        // nine labels, all kept.
        let mut labels = Labels::default();
        for at in 0..=MAX_LABELS {
            labels.all.push(Label {
                name: format!("L{at}"),
                color: LABEL_COLORS[0].0,
                remote: None,
                updated_ms: 0,
            });
        }
        assert_eq!(labels.all.len(), MAX_LABELS + 1);
        assert!(!labels.add("New", LABEL_COLORS[0].0));
        // Deleting down to eight is not enough; below eight is.
        assert!(labels.remove("L0").is_some());
        assert!(!labels.can_add());
        assert!(!labels.add("New", LABEL_COLORS[0].0));
        assert!(labels.remove("L1").is_some());
        assert!(labels.can_add());
        assert!(labels.add("New", LABEL_COLORS[0].0));
    }

    #[test]
    fn moving_a_label_swaps_it_and_the_order_is_kept() {
        let mut labels = Labels::default();
        for name in ["VIP", "Work", "Family"] {
            assert!(labels.add(name, LABEL_COLORS[0].0));
        }
        // The ends refuse to move further out.
        assert_eq!(labels.move_label("VIP", -1), None);
        assert_eq!(labels.move_label("Family", 1), None);
        assert_eq!(labels.move_label("Nope", 1), None);
        // Right, then left again, swapping with the neighbour named.
        assert_eq!(labels.move_label("VIP", 1).as_deref(), Some("Work"));
        let names: Vec<&str> = labels.all.iter().map(|label| label.name.as_str()).collect();
        assert_eq!(names, ["Work", "VIP", "Family"]);
        assert_eq!(labels.move_label("VIP", 1).as_deref(), Some("Family"));
        assert_eq!(labels.move_label("VIP", -1).as_deref(), Some("Family"));
        let names: Vec<&str> = labels.all.iter().map(|label| label.name.as_str()).collect();
        assert_eq!(names, ["Work", "VIP", "Family"]);
        // Saved and read back, the arrangement stands.
        let path = std::env::temp_dir().join("yayachats-labels-reorder-test.conf");
        labels.save(&path);
        let loaded = Labels::load(&path);
        let names: Vec<&str> = loaded.all.iter().map(|label| label.name.as_str()).collect();
        assert_eq!(names, ["Work", "VIP", "Family"]);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn toggling_off_clears_an_assignment_under_an_old_address() {
        let mut labels = Labels::default();
        assert!(labels.add("VIP", LABEL_COLORS[0].0));
        let (old, id) = (chat("1@s.whatsapp.net"), chat("2@lid"));
        labels.assign(&old, "VIP");
        // Carried under the old address: the toggle takes it off there
        // instead of adding it again under the id.
        assert!(!labels.toggle(std::slice::from_ref(&old), &id, "VIP"));
        assert!(labels.carried(std::slice::from_ref(&old), &id).is_empty());
        // And putting it on files it under the id.
        assert!(labels.toggle(std::slice::from_ref(&old), &id, "VIP"));
        assert!(labels.carries(std::slice::from_ref(&id), "VIP"));
    }

    #[test]
    fn a_phone_label_and_its_members_arrive_in_any_order() {
        let mut labels = Labels::default();
        // The association first: kept aside, not lost.
        assert!(matches!(
            labels.apply_phone_assign("7", &chat("1@s.whatsapp.net"), true, 100),
            PhoneAssign::Applied
        ));
        assert!(matches!(
            labels.apply_phone_edit(
                "7",
                Some("Work"),
                Some(9),
                Some(CUSTOM),
                Some(0),
                None,
                false,
                90
            ),
            PhoneEdit::Applied
        ));
        let label = labels.get("Work").expect("the phone label");
        assert_eq!(label.remote.as_ref().map(|r| r.id.as_str()), Some("7"));
        assert_eq!(label.remote.as_ref().map(|r| r.color), Some(9));
        // Color 9 shows as the second palette color, and is kept exact.
        assert_eq!(label.color, LABEL_COLORS[1].0);
        assert!(labels.carries(&[chat("1@s.whatsapp.net")], "Work"));
        // A built-in list is left alone.
        assert!(matches!(
            labels.apply_phone_edit(
                "8",
                Some("Unread"),
                Some(0),
                Some(1),
                None,
                None,
                false,
                100
            ),
            PhoneEdit::Ignored
        ));
        assert!(labels.get("Unread").is_none());
    }

    #[test]
    fn the_newer_stamp_wins_both_ways() {
        let mut labels = Labels::default();
        assert!(labels.add("VIP", LABEL_COLORS[0].0));
        labels.all[0].updated_ms = 200;
        // Same name from the phone, older: adopted, local sent back.
        assert!(matches!(
            labels.apply_phone_edit(
                "7",
                Some("VIP"),
                Some(1),
                Some(CUSTOM),
                None,
                None,
                false,
                100
            ),
            PhoneEdit::Repush(_)
        ));
        assert_eq!(labels.synced_count(), 1);
        // An older replayed rename does not undo the local name.
        labels.all[0].name = "Family".to_owned();
        assert!(matches!(
            labels.apply_phone_edit(
                "7",
                Some("VIP"),
                Some(1),
                Some(CUSTOM),
                None,
                None,
                false,
                150
            ),
            PhoneEdit::Repush(_)
        ));
        assert!(labels.get("Family").is_some());
        // A newer phone rename wins.
        assert!(matches!(
            labels.apply_phone_edit(
                "7",
                Some("Kin"),
                Some(2),
                Some(CUSTOM),
                None,
                None,
                false,
                300
            ),
            PhoneEdit::Applied
        ));
        assert!(labels.get("Kin").is_some());
        // A newer phone deletion wins, and an older replay of the
        // definition asks for the deletion to be sent again.
        assert!(matches!(
            labels.apply_phone_edit("7", None, None, Some(CUSTOM), None, None, true, 400),
            PhoneEdit::Applied
        ));
        assert!(labels.all.is_empty());
        assert!(matches!(
            labels.apply_phone_edit(
                "7",
                Some("Kin"),
                Some(2),
                Some(CUSTOM),
                None,
                None,
                false,
                300
            ),
            PhoneEdit::RepushDelete(_)
        ));
    }

    #[test]
    fn a_created_label_counts_as_synced_only_once_confirmed() {
        let mut labels = Labels::default();
        assert!(labels.add("VIP", LABEL_COLORS[0].0));
        // An id given out locally for the first send is not proof the
        // phone accepted the label.
        let remote = labels.ensure_remote("VIP").expect("a phone id");
        assert!(!remote.confirmed);
        assert_eq!(labels.synced_count(), 0);
        // A send that lands confirms it; confirming again is no change.
        assert!(labels.confirm_remote(&remote.id));
        assert!(!labels.confirm_remote(&remote.id));
        assert_eq!(labels.synced_count(), 1);
        assert!(!labels.confirm_remote("no such id"));
    }

    #[test]
    fn confirmation_survives_the_file_and_old_lines_stay_unproven() {
        let path = std::env::temp_dir().join(format!(
            "natizap-labels-confirmed-{}.conf",
            std::process::id()
        ));
        let mut labels = Labels::default();
        assert!(labels.add("VIP", LABEL_COLORS[0].0));
        assert!(labels.add("Work", LABEL_COLORS[1].0));
        let vip = labels.ensure_remote("VIP").expect("a phone id");
        labels.ensure_remote("Work");
        labels.confirm_remote(&vip.id);
        labels.save(&path);
        let read = Labels::load(&path);
        assert_eq!(read.synced_count(), 1);
        // A line from before confirmation was kept claims nothing.
        std::fs::write(&path, "sync\ton\nlabel\tOld\tred\t7\t0\t5\t-\t-\t100\n")
            .expect("write old labels");
        let read = Labels::load(&path);
        assert_eq!(read.all.len(), 1);
        assert_eq!(read.synced_count(), 0);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn an_unassignment_tombstone_beats_an_older_replay() {
        let mut labels = Labels::default();
        assert!(matches!(
            labels.apply_phone_edit(
                "7",
                Some("Work"),
                Some(0),
                Some(CUSTOM),
                None,
                None,
                false,
                100
            ),
            PhoneEdit::Applied
        ));
        let who = chat("1@s.whatsapp.net");
        labels.apply_phone_assign("7", &who, true, 100);
        labels.apply_phone_assign("7", &who, false, 200);
        // The replayed older "on" is answered with the local "off".
        assert!(matches!(
            labels.apply_phone_assign("7", &who, true, 100),
            PhoneAssign::Repush { on: false, .. }
        ));
        assert!(!labels.carries(std::slice::from_ref(&who), "Work"));
    }
}
