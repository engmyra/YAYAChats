//! Group changes as the timeline keeps them: WhatsApp's group
//! notifications, turned into one fact each, with the names and the
//! words left to the interface that draws them.

use whatsapp_rust::prelude::{Event, EventKind};
use whatsapp_rust::wacore::stanza::groups::{GroupNotificationAction, GroupParticipantInfo};

use crate::ChatId;

/// The events group changes are followed through.
pub const EVENTS: &[EventKind] = &[EventKind::GroupUpdate];

/// What a change did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    /// The group was renamed; the new name is in the notice.
    Subject,
    /// Its description was set, changed, or cleared.
    Description,
    /// A setting changed: who may edit, who may write, disappearing
    /// messages.
    Settings,
    /// People were added.
    Add,
    /// People were removed by someone else.
    Remove,
    /// People left of their own accord.
    Leave,
    /// People became admins.
    Promote,
    /// People stopped being admins.
    Demote,
    /// Someone joined through an invite link.
    Join,
    /// The group was made.
    Created,
    /// The group was deleted.
    Deleted,
}

/// Someone a change names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoticePerson {
    /// Their address in the group.
    pub address: ChatId,
    /// Their phone-number address, when the notification shares it:
    /// groups that go by LID name people by an address no contact
    /// is saved under, so the number is what finds their name.
    pub phone: Option<ChatId>,
    /// The name WhatsApp sent for them, when it sent one.
    pub name: Option<String>,
}

/// One change to a group, as it is written down and shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupNotice {
    /// The group it happened to.
    pub chat: ChatId,
    /// WhatsApp's id for the notification, so it is written once.
    pub id: String,
    /// When it happened, in Unix seconds.
    pub at: i64,
    /// What happened.
    pub kind: NoticeKind,
    /// Who did it, when the notification names them.
    pub actor: Option<ChatId>,
    /// The name the notification carried for them, when it carried one.
    pub actor_name: Option<String>,
    /// Who it happened to.
    pub people: Vec<NoticePerson>,
    /// What it replaced: the group's name before a rename, the
    /// description before it was rewritten. Filled in by whoever knows
    /// it; a notification never carries the old value.
    pub old: Option<String>,
    /// What it set: the new name, the new description.
    pub new: Option<String>,
    /// Which setting changed, for [`NoticeKind::Settings`]: `locked`,
    /// `unlocked`, `announce`, `not_announce`, `ephemeral`,
    /// `not_ephemeral`, `approval_on`, `approval_off`, `add_admins`,
    /// `add_everyone`, `history_admins`, `history_everyone`,
    /// `invite_admins`, `invite_everyone`, or the unresolved
    /// `history_unknown` / `invite_unknown`, whose direction the
    /// notification tag alone does not carry and whoever hears it
    /// settles from the group's live settings.
    pub setting: Option<&'static str>,
}

impl GroupNotice {
    /// Whether the notice changes the group's name.
    #[must_use]
    pub fn renames(&self) -> Option<&str> {
        (self.kind == NoticeKind::Subject)
            .then_some(self.new.as_deref())
            .flatten()
            .filter(|name| !name.trim().is_empty())
    }
}

/// The change `event` reports, when it is one the timeline keeps.
#[must_use]
pub fn notice(event: &Event) -> Option<GroupNotice> {
    let Event::GroupUpdate(update) = event else {
        return None;
    };
    let chat = ChatId::new(&update.group_jid.to_non_ad().to_string());
    // The phone number first: a LID is saved under no contact, so
    // naming the actor from it alone leaves the raw address.
    let actor = update
        .participant_pn
        .as_ref()
        .or(update.participant.as_ref())
        .map(|jid| ChatId::new(&jid.to_non_ad().to_string()));
    let actor_name = update.notify.clone().filter(|name| !name.trim().is_empty());
    let at = update.timestamp.as_secs();
    let (kind, people, new, setting) = match update.action.as_ref() {
        GroupNotificationAction::Subject { subject, .. } => {
            (NoticeKind::Subject, Vec::new(), Some(subject.clone()), None)
        }
        GroupNotificationAction::Description { description, .. } => (
            NoticeKind::Description,
            Vec::new(),
            description.clone(),
            None,
        ),
        GroupNotificationAction::Add { participants, .. } => {
            (NoticeKind::Add, people(participants), None, None)
        }
        GroupNotificationAction::Remove { participants, .. } => {
            // Someone who removes themselves is leaving, not removed.
            let leaving = actor.as_ref().is_some_and(|actor| {
                participants
                    .iter()
                    .any(|participant| same_person(participant, actor))
            });
            (
                if leaving {
                    NoticeKind::Leave
                } else {
                    NoticeKind::Remove
                },
                people(participants),
                None,
                None,
            )
        }
        GroupNotificationAction::Promote { participants, .. } => {
            (NoticeKind::Promote, people(participants), None, None)
        }
        GroupNotificationAction::Demote { participants, .. } => {
            (NoticeKind::Demote, people(participants), None, None)
        }
        GroupNotificationAction::Invite { .. } => {
            // The one joining is the notification's own participant.
            let people = actor
                .clone()
                .map(|address| {
                    vec![NoticePerson {
                        phone: address.phone_number().is_some().then(|| address.clone()),
                        address,
                        name: actor_name.clone(),
                    }]
                })
                .unwrap_or_default();
            (NoticeKind::Join, people, None, None)
        }
        GroupNotificationAction::Create { .. } => (NoticeKind::Created, Vec::new(), None, None),
        GroupNotificationAction::Delete { .. } => (NoticeKind::Deleted, Vec::new(), None, None),
        GroupNotificationAction::Locked { .. } => {
            (NoticeKind::Settings, Vec::new(), None, Some("locked"))
        }
        GroupNotificationAction::Unlocked => {
            (NoticeKind::Settings, Vec::new(), None, Some("unlocked"))
        }
        GroupNotificationAction::Announce => {
            (NoticeKind::Settings, Vec::new(), None, Some("announce"))
        }
        GroupNotificationAction::NotAnnounce => {
            (NoticeKind::Settings, Vec::new(), None, Some("not_announce"))
        }
        GroupNotificationAction::MembershipApprovalMode { enabled, .. } => (
            NoticeKind::Settings,
            Vec::new(),
            None,
            Some(if *enabled {
                "approval_on"
            } else {
                "approval_off"
            }),
        ),
        GroupNotificationAction::MemberAddMode { mode, .. } => (
            NoticeKind::Settings,
            Vec::new(),
            None,
            Some(if mode == "admin_add" {
                "add_admins"
            } else {
                "add_everyone"
            }),
        ),
        // These two arrive as a tag whose text (`admin_share` /
        // `all_member_share`, `admin_link` / `all_member_link`) the
        // parser drops, keeping only the tag: the direction is
        // settled from the group's live settings by whoever hears it.
        GroupNotificationAction::Unknown { tag, .. }
            if tag == "member_share_group_history_mode" =>
        {
            (NoticeKind::Settings, Vec::new(), None, Some("history_unknown"))
        }
        GroupNotificationAction::Unknown { tag, .. } if tag == "member_link_mode" => {
            (NoticeKind::Settings, Vec::new(), None, Some("invite_unknown"))
        }
        // `<not_ephemeral/>` arrives as an expiration of zero.
        GroupNotificationAction::Ephemeral { expiration, .. } => (
            NoticeKind::Settings,
            Vec::new(),
            None,
            Some(if *expiration == 0 {
                "not_ephemeral"
            } else {
                "ephemeral"
            }),
        ),
        // A kind this timeline does not write down: nothing to show.
        _ => return None,
    };
    let id = update.notification_id.clone().unwrap_or_else(|| {
        format!(
            "{at}-{}-{}",
            update.action_index,
            setting.unwrap_or("notice")
        )
    });
    Some(GroupNotice {
        chat,
        id,
        at,
        kind,
        actor,
        actor_name,
        people,
        old: None,
        new,
        setting,
    })
}

/// The people a notification names, with the names it sent for them.
fn people(participants: &[GroupParticipantInfo]) -> Vec<NoticePerson> {
    participants
        .iter()
        .map(|participant| NoticePerson {
            address: ChatId::new(&participant.jid.to_non_ad().to_string()),
            phone: participant
                .phone_number
                .as_ref()
                .map(|jid| ChatId::new(&jid.to_non_ad().to_string()))
                .filter(|phone| phone.phone_number().is_some()),
            name: participant
                .display_name
                .clone()
                .filter(|name| !name.trim().is_empty()),
        })
        .collect()
}

/// Whether `participant` is `person`, under the address the group
/// carries or the phone number it shares.
fn same_person(participant: &GroupParticipantInfo, person: &ChatId) -> bool {
    [Some(&participant.jid), participant.phone_number.as_ref()]
        .into_iter()
        .flatten()
        .any(|jid| ChatId::new(&jid.to_non_ad().to_string()) == *person)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rename(new: Option<&str>) -> GroupNotice {
        GroupNotice {
            chat: ChatId::new("120363000000000000@g.us"),
            id: "notif-1".to_owned(),
            at: 1_700_000_000,
            kind: NoticeKind::Subject,
            actor: Some(ChatId::new("5511999@s.whatsapp.net")),
            actor_name: None,
            people: Vec::new(),
            old: Some("MTN Relocations - Fuel Requests".to_owned()),
            new: new.map(str::to_owned),
            setting: None,
        }
    }

    #[test]
    fn a_rename_names_the_new_subject() {
        let noticed = rename(Some("Fuel -MTN 3 Towers Relocations"));
        assert_eq!(noticed.renames(), Some("Fuel -MTN 3 Towers Relocations"));
        assert_eq!(noticed.chat.as_str(), "120363000000000000@g.us");
        assert_eq!(noticed.at, 1_700_000_000);
        assert_eq!(noticed.id, "notif-1");
    }

    #[test]
    fn a_rename_to_nothing_renames_nothing() {
        assert_eq!(rename(None).renames(), None);
        assert_eq!(rename(Some("   ")).renames(), None);
    }

    #[test]
    fn a_change_that_is_not_a_rename_renames_nothing() {
        let mut notice = rename(Some("Fuel"));
        notice.kind = NoticeKind::Add;
        assert_eq!(notice.renames(), None);
    }
}
