//! What a conversation needs to know about a group: who runs it, and who
//! may write.

use std::sync::Arc;

use whatsapp_rust::Jid;
use whatsapp_rust::prelude::Client;
use whatsapp_rust::wacore::iq::groups::{
    JoinGroupResult, MemberAddMode, MemberLinkMode, MemberShareHistoryMode, ParticipantType,
};

use crate::actions;
use crate::group_notice::{GroupNotice, NoticeKind, NoticePerson};
use crate::{ActionError, ChatId};

/// A group as its conversation shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is a separate setting or fact WhatsApp reports about the group"
)]
pub struct GroupInfo {
    /// Every address of every admin: a person may write under their LID or
    /// their phone number.
    pub admins: Vec<ChatId>,
    /// Only admins may send messages.
    pub admins_only: bool,
    /// Only admins may change the group's name, picture and description.
    pub locked: bool,
    /// New members wait for an admin to let them in.
    pub approval: bool,
    /// Who may add new members, as the group reports it.
    pub add_members: Option<Who>,
    /// Who may share the group's invite link.
    pub share_invite: Option<Who>,
    /// Who may share message history with new members.
    pub share_history: Option<Who>,
    /// The announcements group of a community, where community admins post
    /// to every member.
    pub community_announcements: bool,
    /// This account is among the admins.
    pub own_admin: bool,
    /// Each member's phone-number address by their other address, so a
    /// member writing under a LID still shows a number.
    pub phones: Vec<(ChatId, ChatId)>,
    /// Each member's Meta username by every address the roster gives
    /// for them. The roster carries it even when WhatsApp will not
    /// disclose the phone number behind a LID (plan B for the
    /// undisclosed pairing asks): the sender then reads `@username`
    /// instead of the raw `@lid`.
    pub usernames: Vec<(ChatId, String)>,
    /// The group's name.
    pub subject: String,
    /// What the group says about itself.
    pub description: Option<String>,
    /// Everyone in the group.
    pub members: Vec<Member>,
    /// Who created it, by phone number when known.
    pub creator: Option<ChatId>,
    /// When it was created, in Unix seconds.
    pub created_at: Option<i64>,
    /// The community it belongs to.
    pub community: Option<ChatId>,
}

/// Someone in a group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    /// Their address in the group.
    pub address: ChatId,
    /// Their phone-number address, when the group shares it.
    pub phone: Option<ChatId>,
    /// Their Meta username, without the `@`, when the roster
    /// carries one: shown when no name or number is disclosed.
    pub username: Option<String>,
    /// What they may do there.
    pub role: Role,
}

/// Who in a group may do something, as WhatsApp reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Who {
    /// Everyone in the group.
    Everyone,
    /// Only its admins.
    Admins,
}

/// What a member may do in a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    /// Created the group: an admin who cannot be removed.
    Owner,
    /// Runs the group.
    Admin,
    /// Writes and reads.
    Member,
}

pub(crate) async fn info(client: Arc<Client>, group: Jid) -> Result<GroupInfo, ActionError> {
    // Warm the routing cache the send path reads, beside the
    // metadata fetch: fetch_metadata does not populate it, so the
    // first send after opening a group paid the routing IQ (and
    // the device lookups behind it) inside the send, while the
    // bubble sat sending. Cache-preferred: a warm group is free.
    {
        let client = Arc::clone(&client);
        let group = group.clone();
        tokio::spawn(async move {
            let _ = client.groups().routing_info(&group).await;
        });
    }
    let groups = client.groups();
    let mut metadata = groups
        .fetch_metadata(&group)
        .await
        .map_err(|error| ActionError::Rejected(error.to_string()))?;
    // Members' phone numbers, which the server leaves out in groups that go
    // by LID.
    groups.resolve_participant_addresses(&mut metadata).await;
    let admins: Vec<ChatId> = metadata
        .participants
        .iter()
        .filter(|participant| {
            matches!(
                participant.participant_type,
                ParticipantType::Admin | ParticipantType::SuperAdmin
            )
        })
        .flat_map(|participant| {
            [
                Some(&participant.jid),
                participant.phone_number.as_ref(),
                participant.lid.as_ref(),
            ]
        })
        .flatten()
        .map(|jid| ChatId::new(&jid.to_string()))
        .collect();
    let phones = metadata
        .participants
        .iter()
        .filter_map(|participant| {
            let phone = ChatId::new(&participant.phone_number.as_ref()?.to_string());
            Some(
                [Some(&participant.jid), participant.lid.as_ref()]
                    .into_iter()
                    .flatten()
                    .map(move |address| (ChatId::new(&address.to_string()), phone.clone())),
            )
        })
        .flatten()
        .collect();
    let own = actions::own_addresses(&client);
    let address = |jid: &Jid| ChatId::new(&jid.to_string());
    let mut usernames: Vec<(ChatId, String)> = Vec::new();
    for participant in &metadata.participants {
        if let Some(username) = participant
            .username
            .as_deref()
            .map(str::trim)
            .map(|name| name.trim_start_matches('@'))
            .filter(|name| !name.is_empty())
        {
            for jid in [
                Some(&participant.jid),
                participant.phone_number.as_ref(),
                participant.lid.as_ref(),
            ]
            .into_iter()
            .flatten()
            {
                usernames.push((address(jid), username.to_owned()));
            }
        }
    }
    // The creator may have left: their username still names the
    // origin line and any history they sent here.
    if let (Some(username), Some(creator)) = (
        metadata
            .creator_username
            .as_deref()
            .map(str::trim)
            .map(|name| name.trim_start_matches('@'))
            .filter(|name| !name.is_empty()),
        metadata.creator_pn.as_ref().or(metadata.creator.as_ref()),
    ) {
        usernames.push((address(creator), username.to_owned()));
    }
    usernames.sort();
    usernames.dedup();
    let members = metadata
        .participants
        .iter()
        .map(|participant| Member {
            address: address(&participant.jid),
            phone: participant.phone_number.as_ref().map(address),
            username: participant
                .username
                .as_deref()
                .map(str::trim)
                .map(|name| name.trim_start_matches('@'))
                .filter(|name| !name.is_empty())
                .map(str::to_owned),
            role: match participant.participant_type {
                ParticipantType::SuperAdmin => Role::Owner,
                ParticipantType::Admin => Role::Admin,
                ParticipantType::Member => Role::Member,
            },
        })
        .collect();
    Ok(GroupInfo {
        own_admin: own.iter().any(|own| admins.contains(own)),
        admins,
        admins_only: metadata.is_announcement,
        locked: metadata.is_locked,
        approval: metadata.membership_approval,
        add_members: metadata.member_add_mode.map(|mode| match mode {
            MemberAddMode::AdminAdd => Who::Admins,
            MemberAddMode::AllMemberAdd => Who::Everyone,
        }),
        share_invite: metadata.member_link_mode.map(|mode| match mode {
            MemberLinkMode::AdminLink => Who::Admins,
            MemberLinkMode::AllMemberLink => Who::Everyone,
        }),
        share_history: metadata.member_share_history_mode.map(|mode| match mode {
            MemberShareHistoryMode::AdminShare => Who::Admins,
            MemberShareHistoryMode::AllMemberShare => Who::Everyone,
        }),
        community_announcements: metadata.is_default_sub_group,
        phones,
        usernames,
        subject: metadata.subject.unwrap_or_default(),
        description: metadata
            .description
            .filter(|description| !description.trim().is_empty()),
        members,
        creator: metadata
            .creator_pn
            .as_ref()
            .or(metadata.creator.as_ref())
            .map(address),
        created_at: metadata
            .creation_time
            .and_then(|seconds| i64::try_from(seconds).ok()),
        community: metadata.parent_group_jid.as_ref().map(address),
    })
}

/// How joining a group from an invitation ended (fix445).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JoinOutcome {
    /// In the group now.
    Joined(ChatId),
    /// Waiting for an admin to let this account in: the group asks first.
    Pending(ChatId),
}

pub(crate) async fn join_by_invite(
    client: Arc<Client>,
    group: Option<Jid>,
    code: String,
    expiration: Option<i64>,
    inviter: Jid,
) -> Result<JoinOutcome, ActionError> {
    let groups = client.groups();
    let joined = match group {
        // A private invitation names the group and the admin who sent
        // it: WhatsApp's V4 invite joins with both, and refuses a code
        // that ran out on the way here rather than asking the server.
        Some(group) => {
            groups
                .join_with_invite_v4(group, &code, expiration.unwrap_or(0), inviter)
                .await
        }
        // An invitation that names no group is joined by its code.
        None => groups.join_with_invite_code(&code).await,
    };
    match joined {
        Ok(JoinGroupResult::Joined(group)) => {
            Ok(JoinOutcome::Joined(ChatId::new(&group.to_string())))
        }
        Ok(JoinGroupResult::PendingApproval(group)) => {
            Ok(JoinOutcome::Pending(ChatId::new(&group.to_string())))
        }
        Err(error) => Err(ActionError::refused(&error)),
    }
}

impl GroupInfo {
    /// Applies one change WhatsApp reported to this group, so the roster
    /// and the settings read as the phone reads them while the group is
    /// on screen: a member added, removed or let in from the phone shows
    /// in the header, the member list and the mention list at once,
    /// without the chat or its profile being closed and opened again
    /// (fix449). `is_own` says whether an address is this account's.
    /// Returns whether anything changed.
    #[must_use]
    pub fn apply(&mut self, notice: &GroupNotice, is_own: &dyn Fn(&ChatId) -> bool) -> bool {
        let before = self.clone();
        match notice.kind {
            NoticeKind::Add | NoticeKind::Join => {
                for person in &notice.people {
                    self.add_member(person);
                }
            }
            NoticeKind::Remove | NoticeKind::Leave => {
                for person in &notice.people {
                    self.forget_member(person);
                }
            }
            NoticeKind::Promote => {
                for person in &notice.people {
                    self.set_role(person, Role::Admin);
                }
            }
            NoticeKind::Demote => {
                for person in &notice.people {
                    self.set_role(person, Role::Member);
                }
            }
            NoticeKind::Subject => {
                if let Some(name) = notice
                    .new
                    .as_deref()
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                {
                    self.subject = name.to_owned();
                }
            }
            NoticeKind::Description => {
                self.description = notice
                    .new
                    .clone()
                    .filter(|description| !description.trim().is_empty());
            }
            NoticeKind::Settings => self.apply_setting(notice.setting),
            NoticeKind::Deleted => {
                self.members.clear();
                self.admins.clear();
                self.phones.clear();
                self.usernames.clear();
                self.own_admin = false;
            }
            NoticeKind::Created => {}
        }
        // Only a change of roles can move the admin mark: a roster read
        // that never named the admins must not lose it to an add. Being
        // removed or leaving takes it away with the membership, though
        // (fix449b): the header must not keep offering admin tools to
        // an account no longer in the group.
        if matches!(notice.kind, NoticeKind::Promote | NoticeKind::Demote) {
            self.own_admin = self.admins.iter().any(|admin| is_own(admin));
        }
        if matches!(notice.kind, NoticeKind::Remove | NoticeKind::Leave)
            && notice.people.iter().any(|person| {
                is_own(&person.address) || person.phone.as_ref().is_some_and(|phone| is_own(phone))
            })
        {
            self.own_admin = false;
        }
        *self != before
    }

    /// Whether `address` is one of the addresses `person` goes by.
    fn names(person: &NoticePerson, address: &ChatId) -> bool {
        *address == person.address || person.phone.as_ref().is_some_and(|phone| phone == address)
    }

    /// Whether `member` is `person`, whichever of their addresses each
    /// side was written under: the roster may list the number where
    /// the notification names the LID, or the other way round
    /// (fix449b).
    fn same_member(member: &Member, person: &NoticePerson) -> bool {
        Self::names(person, &member.address)
            || member
                .phone
                .as_ref()
                .is_some_and(|phone| Self::names(person, phone))
    }

    /// Whether `person` is listed, by either address they go by.
    fn listed(&self, person: &NoticePerson) -> bool {
        self.members
            .iter()
            .any(|member| Self::same_member(member, person))
    }

    /// Lists `person` as a member, once.
    fn add_member(&mut self, person: &NoticePerson) {
        if self.listed(person) {
            return;
        }
        self.members.push(Member {
            address: person.address.clone(),
            phone: person.phone.clone(),
            username: None,
            role: Role::Member,
        });
        if let Some(phone) = &person.phone {
            self.phones.push((person.address.clone(), phone.clone()));
        }
    }

    /// Drops `person` from the roster and from the admins.
    fn forget_member(&mut self, person: &NoticePerson) {
        self.members
            .retain(|member| !Self::same_member(member, person));
        self.admins.retain(|admin| !Self::names(person, admin));
        self.phones.retain(|(address, listed)| {
            !Self::names(person, address) && !Self::names(person, listed)
        });
        self.usernames
            .retain(|(address, _)| !Self::names(person, address));
    }

    /// Gives `person` `role`, listing them first when they were not.
    fn set_role(&mut self, person: &NoticePerson, role: Role) {
        self.add_member(person);
        let phone = person.phone.as_ref();
        for member in &mut self.members {
            if Self::same_member(member, person) {
                member.role = role;
            }
        }
        let addresses = [Some(&person.address), phone];
        match role {
            Role::Member => self.admins.retain(|admin| !Self::names(person, admin)),
            Role::Admin | Role::Owner => {
                for address in addresses.into_iter().flatten() {
                    if !self.admins.contains(address) {
                        self.admins.push(address.clone());
                    }
                }
            }
        }
    }

    /// Follows one setting the notification named, by the words
    /// [`crate::group_notice`] writes for it.
    fn apply_setting(&mut self, setting: Option<&str>) {
        match setting {
            Some("locked") => self.locked = true,
            Some("unlocked") => self.locked = false,
            Some("announce") => self.admins_only = true,
            Some("not_announce") => self.admins_only = false,
            Some("approval_on") => self.approval = true,
            Some("approval_off") => self.approval = false,
            Some("add_admins") => self.add_members = Some(Who::Admins),
            Some("add_everyone") => self.add_members = Some(Who::Everyone),
            Some("history_admins") => self.share_history = Some(Who::Admins),
            Some("history_everyone") => self.share_history = Some(Who::Everyone),
            Some("invite_admins") => self.share_invite = Some(Who::Admins),
            Some("invite_everyone") => self.share_invite = Some(Who::Everyone),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(address: &str) -> NoticePerson {
        NoticePerson {
            address: ChatId::new(address),
            phone: None,
            name: None,
        }
    }

    fn change(kind: NoticeKind, people: Vec<NoticePerson>) -> GroupNotice {
        GroupNotice {
            chat: ChatId::new("120363000000000000@g.us"),
            id: "notice-1".to_owned(),
            at: 0,
            kind,
            actor: None,
            actor_name: None,
            people,
            old: None,
            new: None,
            setting: None,
        }
    }

    #[test]
    fn a_member_added_on_the_phone_joins_the_roster_once() {
        let mut group = GroupInfo::default();
        let added = change(NoticeKind::Add, vec![person("5511@s.whatsapp.net")]);
        assert!(group.apply(&added, &|_| false));
        assert_eq!(group.members.len(), 1);
        assert_eq!(group.members[0].role, Role::Member);
        // WhatsApp reports the same add twice often enough: once listed.
        assert!(!group.apply(&added, &|_| false));
        assert_eq!(group.members.len(), 1);
    }

    #[test]
    fn a_member_removed_on_the_phone_leaves_the_roster_and_the_admins() {
        let admin = person("5511@s.whatsapp.net");
        let mut group = GroupInfo {
            members: vec![Member {
                address: admin.address.clone(),
                phone: None,
                username: None,
                role: Role::Admin,
            }],
            admins: vec![admin.address.clone()],
            own_admin: true,
            ..GroupInfo::default()
        };
        assert!(group.apply(
            &change(NoticeKind::Remove, vec![admin.clone()]),
            &|address| *address == admin.address
        ));
        assert!(group.members.is_empty());
        assert!(group.admins.is_empty());
        // It was this account removed: the admin mark goes with it.
        assert!(!group.own_admin);
    }

    #[test]
    fn a_member_listed_by_number_is_not_added_again_by_lid() {
        let mut group = GroupInfo {
            members: vec![Member {
                address: ChatId::new("5511@s.whatsapp.net"),
                phone: None,
                username: None,
                role: Role::Member,
            }],
            ..GroupInfo::default()
        };
        let added = NoticePerson {
            address: ChatId::new("123456@lid"),
            phone: Some(ChatId::new("5511@s.whatsapp.net")),
            name: None,
        };
        assert!(!group.apply(&change(NoticeKind::Add, vec![added]), &|_| false));
        assert_eq!(group.members.len(), 1);
    }

    #[test]
    fn a_deleted_group_keeps_no_roster_or_admin_mark() {
        let mut group = GroupInfo {
            members: vec![Member {
                address: ChatId::new("5511@s.whatsapp.net"),
                phone: None,
                username: None,
                role: Role::Admin,
            }],
            admins: vec![ChatId::new("5511@s.whatsapp.net")],
            own_admin: true,
            phones: vec![(
                ChatId::new("123456@lid"),
                ChatId::new("5511@s.whatsapp.net"),
            )],
            usernames: vec![(ChatId::new("123456@lid"), "someone".to_owned())],
            ..GroupInfo::default()
        };
        assert!(group.apply(&change(NoticeKind::Deleted, Vec::new()), &|_| true));
        assert!(group.members.is_empty());
        assert!(group.admins.is_empty());
        assert!(group.phones.is_empty());
        assert!(group.usernames.is_empty());
        assert!(!group.own_admin);
    }

    #[test]
    fn an_admin_promoted_on_the_phone_becomes_admin() {
        let mut group = GroupInfo {
            members: vec![Member {
                address: ChatId::new("5511@s.whatsapp.net"),
                phone: None,
                username: None,
                role: Role::Member,
            }],
            ..GroupInfo::default()
        };
        assert!(group.apply(
            &change(NoticeKind::Promote, vec![person("5511@s.whatsapp.net")]),
            &|_| false
        ));
        assert_eq!(group.members[0].role, Role::Admin);
        assert_eq!(group.admins, [ChatId::new("5511@s.whatsapp.net")]);
        assert!(!group.own_admin);
    }

    #[test]
    fn a_setting_changed_on_the_phone_reads_as_the_phone_sets_it() {
        let mut group = GroupInfo::default();
        let mut locked = change(NoticeKind::Settings, Vec::new());
        locked.setting = Some("locked");
        assert!(group.apply(&locked, &|_| false));
        assert!(group.locked);
        let mut announcement = change(NoticeKind::Settings, Vec::new());
        announcement.setting = Some("announce");
        assert!(group.apply(&announcement, &|_| false));
        assert!(group.admins_only);
    }
}
