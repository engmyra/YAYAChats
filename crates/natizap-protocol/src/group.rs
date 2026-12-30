//! What a conversation needs to know about a group: who runs it, and who
//! may write.

use std::sync::Arc;

use whatsapp_rust::Jid;
use whatsapp_rust::prelude::Client;
use whatsapp_rust::wacore::iq::groups::{
    JoinGroupResult, MemberAddMode, MemberLinkMode, MemberShareHistoryMode, ParticipantType,
};

use crate::actions;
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
