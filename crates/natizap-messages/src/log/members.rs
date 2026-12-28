//! The open group's members, named as the header lists them and as the
//! composer offers them to mention.

use gpui::App;
use natizap_protocol::{ChatId, PersonName};
use natizap_ui::{Tr as _, fill};

use super::MessageLog;
use super::Pane;

/// A member of the open group who can be mentioned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Mentionable {
    /// Their address in the group, which the mention names.
    pub(crate) address: ChatId,
    /// The address book's name, else the one they chose after a `~`, else
    /// their number.
    pub(crate) name: String,
    /// Their number, beside a name that is not it.
    pub(crate) phone: Option<String>,
    /// The whole group at once: WhatsApp's `@all`, offered first.
    pub(crate) all: bool,
}

impl MessageLog {
    /// The open group's members as its header lists them, counted
    /// first: names saved in
    /// the address book, then names people chose after a `~`, then
    /// numbers, each in order, and this account last.
    pub(crate) fn members_line(&self, pane: Pane, cx: &App) -> Option<String> {
        let (members, own) = self.members(pane, cx)?;
        let count = members.len() + usize::from(own);
        if count == 0 {
            return None;
        }
        let mut line: Vec<String> = members.into_iter().map(|member| member.name).collect();
        if own {
            line.push(cx.tr("You").to_owned());
        }
        let counted = fill(
            cx.tr(if count == 1 {
                "{count} participant"
            } else {
                "{count} participants"
            }),
            &[("count", &count.to_string())],
        );
        Some(format!("{counted} · {}", line.join(", ")))
    }

    /// Whom the open group lets this account mention: `@all` first when
    /// WhatsApp allows it here, then everyone else in the header's
    /// order. Empty outside groups.
    pub(crate) fn mentionable(&self, pane: Pane, cx: &App) -> Vec<Mentionable> {
        let mut members = self
            .members(pane, cx)
            .map_or_else(Vec::new, |(members, _)| members);
        if self.mention_all_allowed(pane) == Some(true) {
            members.insert(
                0,
                Mentionable {
                    address: ChatId::new("all"),
                    name: "@all".to_owned(),
                    phone: Some(cx.tr("Notify everyone").to_owned()),
                    all: true,
                },
            );
        }
        members
    }

    /// Whether WhatsApp lets this account mention the whole open group
    /// with `@all`: anyone in a group of 32 or fewer, admins only in a
    /// larger one. `None` outside a group.
    pub(crate) fn mention_all_allowed(&self, pane: Pane) -> Option<bool> {
        let group = self.group(pane)?;
        Some(group.members.len() <= 32 || group.own_admin)
    }

    /// The open group's other members, in order, and whether this account
    /// is among them.
    fn members(&self, pane: Pane, cx: &App) -> Option<(Vec<Mentionable>, bool)> {
        let group = self.group(pane)?;
        let protocol = self.protocol.read(cx);
        let mut own = false;
        let mut listed: Vec<(u8, Mentionable)> = Vec::new();
        for member in &group.members {
            let addresses = [Some(&member.address), member.phone.as_ref()];
            let addresses = || addresses.iter().flatten();
            if addresses().any(|address| protocol.is_own(address)) {
                own = true;
                continue;
            }
            let mut known = PersonName::among(&self.names, addresses().copied());
            if known.username.is_none() {
                known.username.clone_from(&member.username);
            }
            let phone = addresses().find_map(|address| address.phone_number());
            let beside = match (&known.username, &phone) {
                (Some(username), Some(phone)) => Some(format!("@{username} · {phone}")),
                (Some(username), None) => Some(format!("@{username}")),
                (None, phone) => phone.clone(),
            };
            let (rank, name, phone) = match (known.saved, known.business, known.chosen) {
                (Some(saved), _, _) => (0, saved, phone),
                (None, Some(business), _) => (1, business, beside),
                (None, None, Some(chosen)) => (1, format!("~ {chosen}"), beside),
                (None, None, None) if known.username.is_some() => (
                    1,
                    format!("@{}", known.username.as_deref().unwrap_or_default()),
                    phone,
                ),
                (None, None, None) => (
                    2,
                    phone
                        .clone()
                        .unwrap_or_else(|| member.address.as_str().to_owned()),
                    None,
                ),
            };
            listed.push((
                rank,
                Mentionable {
                    address: member.address.clone(),
                    name,
                    phone,
                    all: false,
                },
            ));
        }
        listed.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| a.1.name.to_lowercase().cmp(&b.1.name.to_lowercase()))
        });
        Some((listed.into_iter().map(|(_, member)| member).collect(), own))
    }
}
