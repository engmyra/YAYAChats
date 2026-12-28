//! The account's groups, all at once: what each is called, and who is in
//! it, to tell which groups it shares with someone.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{App, Task};
use whatsapp_rust::prelude::Client;
use whatsapp_rust::{GroupHierarchy, GroupMetadata, GroupMetadataResult, Jid};

use crate::{ActionError, ChatId, Protocol};

/// A group the account is in, and who else is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupRoster {
    /// The group's address.
    pub id: ChatId,
    /// Its name.
    pub name: String,
    /// How many people are in it.
    pub size: usize,
    /// Every address of every member.
    pub members: Vec<ChatId>,
    /// Each member's Meta username by every address the roster
    /// gives for them, when it carries one.
    pub usernames: Vec<(ChatId, String)>,
}

impl Protocol {
    /// The groups the account is in, each with its members. One question
    /// for the groups and one for everyone in them, however many there are:
    /// a long answer, to be kept rather than asked for each time.
    pub fn group_rosters(&self, cx: &App) -> Task<Result<Vec<GroupRoster>, ActionError>> {
        self.connection.run(cx, rosters)
    }

    /// What each group the account is in is called now, by its address:
    /// one short question, however many groups there are.
    pub fn group_names(&self, cx: &App) -> Task<Result<Vec<(ChatId, String)>, ActionError>> {
        self.connection.run(cx, |client| async move {
            let groups = client
                .groups()
                .list_participating()
                .await
                .map_err(|error| ActionError::Rejected(error.to_string()))?;
            Ok(groups
                .into_iter()
                .filter_map(|group| Some((address(&group.id), group.subject?)))
                .collect())
        })
    }
}

async fn rosters(client: Arc<Client>) -> Result<Vec<GroupRoster>, ActionError> {
    let rejected = |error: &dyn std::fmt::Display| ActionError::Rejected(error.to_string());
    let groups = client.groups();
    let mut names: HashMap<Jid, String> = groups
        .list_participating()
        .await
        .map_err(|error| rejected(&error))?
        .into_iter()
        // A community itself is no chat: its groups are.
        .filter(|group| group.hierarchy != GroupHierarchy::Community)
        .map(|group| (group.id, group.subject.unwrap_or_default()))
        .collect();
    let ids: Vec<Jid> = names.keys().cloned().collect();
    let answers = groups
        .fetch_metadata_batch(&ids)
        .await
        .map_err(|error| rejected(&error))?;
    let mut rosters = Vec::with_capacity(answers.len());
    for answer in answers {
        match answer {
            GroupMetadataResult::Found(mut group) => {
                groups.resolve_participant_addresses(&mut group).await;
                let name = names.remove(&group.id).unwrap_or_default();
                rosters.push(roster(&group, name));
            }
            // Too big for the answer to hold; the client keeps the members
            // of groups it writes to, and asks only for one it does not.
            GroupMetadataResult::Truncated { id, .. } => match groups.routing_info(&id).await {
                Ok(group) => rosters.push(GroupRoster {
                    name: names.remove(&id).unwrap_or_default(),
                    size: group.participants.len(),
                    members: group.participants.iter().map(address).collect(),
                    // Routing info carries addresses only, no usernames.
                    usernames: Vec::new(),
                    id: address(&id),
                }),
                Err(error) => tracing::warn!(%error, "could not read who is in a big group"),
            },
            // Left since the list was read.
            _ => {}
        }
    }
    Ok(rosters)
}

fn roster(group: &GroupMetadata, name: String) -> GroupRoster {
    let members = group.participants.iter().flat_map(|member| {
        [
            Some(&member.jid),
            member.phone_number.as_ref(),
            member.lid.as_ref(),
        ]
    });
    let mut usernames: Vec<(ChatId, String)> = Vec::new();
    for member in &group.participants {
        if let Some(username) = member
            .username
            .as_deref()
            .map(str::trim)
            .map(|name| name.trim_start_matches('@'))
            .filter(|name| !name.is_empty())
        {
            for jid in [
                Some(&member.jid),
                member.phone_number.as_ref(),
                member.lid.as_ref(),
            ]
            .into_iter()
            .flatten()
            {
                usernames.push((address(jid), username.to_owned()));
            }
        }
    }
    usernames.sort();
    usernames.dedup();
    GroupRoster {
        id: address(&group.id),
        name,
        size: group.participants.len(),
        members: members.flatten().map(address).collect(),
        usernames,
    }
}

fn address(jid: &Jid) -> ChatId {
    ChatId::new(&jid.to_non_ad().to_string())
}
