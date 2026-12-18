//! Making groups and running them: their name, description and picture,
//! who is in them and who runs them, what members may do, the invite link,
//! and leaving one.

use std::sync::Arc;

use gpui::{App, Task};
use whatsapp_rust::Jid;
use whatsapp_rust::PreviousDescription;
use whatsapp_rust::prelude::Client;
use whatsapp_rust::wacore::iq::groups::{
    GROUP_DESCRIPTION_MAX_LENGTH, GROUP_SUBJECT_MAX_LENGTH, GroupCreateOptions, GroupDescription,
    GroupParticipantOptions, GroupSubject, MemberAddMode, MemberLinkMode, MemberShareHistoryMode,
    MembershipApprovalMode, ParticipantChangeResponse,
};

use crate::actions::jid;
use crate::{ActionError, ChatId, Protocol};

/// The most characters a group's name may hold.
pub const GROUP_NAME_LIMIT: usize = GROUP_SUBJECT_MAX_LENGTH;

/// The most characters a group's description may hold.
pub const GROUP_DESCRIPTION_LIMIT: usize = GROUP_DESCRIPTION_MAX_LENGTH;

/// A change to who runs a group or who is in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberChange {
    /// Brings people into the group.
    Add,
    /// Takes people out of it.
    Remove,
    /// Makes members admins.
    Promote,
    /// Makes admins plain members again.
    Demote,
}

/// A rule an admin sets for a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupRule {
    /// Only admins may send messages.
    AdminsOnlySend,
    /// Only admins may change the group's name, picture and description.
    AdminsOnlyEdit,
    /// Only admins may add new members.
    AdminsOnlyAdd,
    /// Only admins may share the group's invite link.
    AdminsOnlyInvite,
    /// Only admins may share message history with new members.
    AdminsOnlyHistory,
    /// New members need an admin's approval to join.
    AdminApproval,
}

fn rejected(error: &dyn std::fmt::Display) -> ActionError {
    ActionError::Rejected(error.to_string())
}

/// The people a change could not reach, by address.
fn refused(responses: &[ParticipantChangeResponse]) -> Vec<ChatId> {
    responses
        .iter()
        .filter(|response| !response.is_ok())
        .map(|response| ChatId::new(&response.jid.to_string()))
        .collect()
}

fn jids(people: &[ChatId]) -> Result<Vec<Jid>, ActionError> {
    people.iter().map(jid).collect()
}

impl Protocol {
    /// Runs `action` on group `chat` once its address reads.
    fn on_group<R, F>(
        &self,
        chat: &ChatId,
        cx: &App,
        action: impl FnOnce(Arc<Client>, Jid) -> F,
    ) -> Task<Result<R, ActionError>>
    where
        F: Future<Output = Result<R, ActionError>> + Send + 'static,
        R: Send + 'static,
    {
        match jid(chat) {
            Ok(group) => self.connection.run(cx, |client| action(client, group)),
            Err(error) => Task::ready(Err(error)),
        }
    }

    /// Makes a group named `name` with `members` in it, and this account
    /// as its admin; gives back its address.
    pub fn create_group(
        &self,
        name: String,
        members: &[ChatId],
        cx: &App,
    ) -> Task<Result<ChatId, ActionError>> {
        let people = match jids(members) {
            Ok(people) => people,
            Err(error) => return Task::ready(Err(error)),
        };
        self.connection.run(cx, move |client| async move {
            let subject = GroupSubject::new(name).map_err(|error| rejected(&error))?;
            let mut options = GroupCreateOptions::new(subject.into_string());
            options.participants = people
                .into_iter()
                .map(GroupParticipantOptions::new)
                .collect();
            let created = client
                .groups()
                .create_group(options)
                .await
                .map_err(|error| rejected(&error))?;
            Ok(ChatId::new(&created.metadata.id.to_string()))
        })
    }

    /// Renames group `chat`.
    pub fn set_group_name(
        &self,
        chat: &ChatId,
        name: String,
        cx: &App,
    ) -> Task<Result<(), ActionError>> {
        self.on_group(chat, cx, |client, group| async move {
            let subject = GroupSubject::new(name).map_err(|error| rejected(&error))?;
            client
                .groups()
                .set_subject(group, subject)
                .await
                .map_err(|error| rejected(&error))
        })
    }

    /// Sets what group `chat` says about itself, or clears it when
    /// `description` is empty.
    pub fn set_group_description(
        &self,
        chat: &ChatId,
        description: String,
        cx: &App,
    ) -> Task<Result<(), ActionError>> {
        self.on_group(chat, cx, |client, group| async move {
            let description = if description.trim().is_empty() {
                None
            } else {
                Some(GroupDescription::new(description).map_err(|error| rejected(&error))?)
            };
            client
                .groups()
                .set_description(group, description, PreviousDescription::Resolve)
                .await
                .map_err(|error| rejected(&error))
        })
    }

    /// Makes `jpeg`, already cut square, group `chat`'s picture, or
    /// removes its picture when `None`.
    pub fn set_group_picture(
        &self,
        chat: &ChatId,
        jpeg: Option<Vec<u8>>,
        cx: &App,
    ) -> Task<Result<(), ActionError>> {
        self.on_group(chat, cx, |client, group| async move {
            let groups = client.groups();
            match jpeg {
                Some(jpeg) => groups.set_profile_picture(group, jpeg).await,
                None => groups.remove_profile_picture(group).await,
            }
            .map(|_| ())
            .map_err(|error| rejected(&error))
        })
    }

    /// Makes `change` to `people` in group `chat`; gives back those it
    /// could not reach, such as people whose privacy keeps them from being
    /// added.
    pub fn change_group_members(
        &self,
        chat: &ChatId,
        change: MemberChange,
        people: &[ChatId],
        cx: &App,
    ) -> Task<Result<Vec<ChatId>, ActionError>> {
        let people = match jids(people) {
            Ok(people) => people,
            Err(error) => return Task::ready(Err(error)),
        };
        self.on_group(chat, cx, move |client, group| async move {
            let groups = client.groups();
            let responses = match change {
                MemberChange::Add => groups.add_participants(group, &people).await,
                MemberChange::Remove => groups.remove_participants(group, &people).await,
                MemberChange::Promote => groups.promote_participants(group, &people).await,
                MemberChange::Demote => groups.demote_participants(group, &people).await,
            }
            .map_err(|error| rejected(&error))?;
            Ok(refused(&responses))
        })
    }

    /// Turns `rule` on or off in group `chat`.
    pub fn set_group_rule(
        &self,
        chat: &ChatId,
        rule: GroupRule,
        on: bool,
        cx: &App,
    ) -> Task<Result<(), ActionError>> {
        self.on_group(chat, cx, move |client, group| async move {
            let groups = client.groups();
            match rule {
                GroupRule::AdminsOnlySend => groups.set_announce(group, on).await,
                GroupRule::AdminsOnlyEdit => groups.set_locked(group, on).await,
                GroupRule::AdminsOnlyAdd => {
                    let mode = if on {
                        MemberAddMode::AdminAdd
                    } else {
                        MemberAddMode::AllMemberAdd
                    };
                    groups.set_member_add_mode(group, mode).await
                }
                GroupRule::AdminsOnlyInvite => {
                    let mode = if on {
                        MemberLinkMode::AdminLink
                    } else {
                        MemberLinkMode::AllMemberLink
                    };
                    groups.set_member_link_mode(&group, mode).await
                }
                GroupRule::AdminsOnlyHistory => {
                    let mode = if on {
                        MemberShareHistoryMode::AdminShare
                    } else {
                        MemberShareHistoryMode::AllMemberShare
                    };
                    groups.set_member_share_history_mode(&group, mode).await
                }
                GroupRule::AdminApproval => {
                    let mode = if on {
                        MembershipApprovalMode::On
                    } else {
                        MembershipApprovalMode::Off
                    };
                    groups.set_membership_approval(group, mode).await
                }
            }
            .map_err(|error| rejected(&error))
        })
    }

    /// The link that invites people into group `chat`; a new one, which
    /// stops the old from working, when `reset`.
    pub fn group_invite_link(
        &self,
        chat: &ChatId,
        reset: bool,
        cx: &App,
    ) -> Task<Result<String, ActionError>> {
        self.on_group(chat, cx, move |client, group| async move {
            client
                .groups()
                .get_invite_link(group, reset)
                .await
                .map_err(|error| rejected(&error))
        })
    }

    /// The people asking to join group `chat`, waiting for an admin.
    pub fn group_requests(
        &self,
        chat: &ChatId,
        cx: &App,
    ) -> Task<Result<Vec<ChatId>, ActionError>> {
        self.on_group(chat, cx, |client, group| async move {
            let requests = client
                .groups()
                .get_membership_requests(group)
                .await
                .map_err(|error| rejected(&error))?;
            Ok(requests
                .iter()
                .map(|request| ChatId::new(&request.jid.to_string()))
                .collect())
        })
    }

    /// Lets `people` into group `chat` when `approve`, or turns them away.
    pub fn answer_group_requests(
        &self,
        chat: &ChatId,
        people: &[ChatId],
        approve: bool,
        cx: &App,
    ) -> Task<Result<(), ActionError>> {
        let people = match jids(people) {
            Ok(people) => people,
            Err(error) => return Task::ready(Err(error)),
        };
        self.on_group(chat, cx, move |client, group| async move {
            let groups = client.groups();
            if approve {
                groups.approve_membership_requests(group, &people).await
            } else {
                groups.reject_membership_requests(group, &people).await
            }
            .map(|_| ())
            .map_err(|error| rejected(&error))
        })
    }

    /// Leaves group `chat`.
    pub fn leave_group(&self, chat: &ChatId, cx: &App) -> Task<Result<(), ActionError>> {
        self.on_group(chat, cx, |client, group| async move {
            client
                .groups()
                .leave(group)
                .await
                .map_err(|error| rejected(&error))
        })
    }
}
