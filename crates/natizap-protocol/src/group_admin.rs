//! Making groups and running them: their name, description and picture,
//! who is in them and who runs them, what members may do, the invite link,
//! and leaving one.

use std::sync::Arc;

use gpui::{App, Task};
use whatsapp_rust::Jid;
use whatsapp_rust::PreviousDescription;
use whatsapp_rust::prelude::{Client, MessageField, wa};
use whatsapp_rust::wacore::iq::groups::{
    AddressingMode, GROUP_DESCRIPTION_MAX_LENGTH, GROUP_SUBJECT_MAX_LENGTH, GroupCreateOptions,
    GroupDescription, GroupSubject, MemberAddMode, MemberLinkMode,
    MemberShareHistoryMode, MembershipApprovalMode, ParticipantChangeResponse,
};
use whatsapp_rust::{GroupHistoryShareOutcome, GroupHistorySkipReason};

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

/// One plain-text group message as history sharing needs it: what
/// WhatsApp called it, who wrote it, when, and its words. Only
/// acknowledged text can be shared; the caller reads these from the
/// history on this computer, newest last.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryText {
    /// WhatsApp's id for the message.
    pub id: String,
    /// This account wrote it.
    pub from_me: bool,
    /// Who wrote it, in the group; `None` for this account's own.
    pub sender: Option<ChatId>,
    /// When it was sent, in Unix seconds.
    pub sent_at: i64,
    /// Its words.
    pub text: String,
}

/// How sharing recent messages with a member who joined lately ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistoryShareResult {
    /// WhatsApp accepted the bundle and its notice; this many
    /// messages went, after WhatsApp's own count and age limits.
    Shared(usize),
    /// Nothing was sent, for the reason named: the member joined too
    /// long ago or was already sent history, this account may not
    /// share, sharing is off for the account or group, or no message
    /// here could be shared.
    Skipped(String),
    /// Sharing was tried and did not land; the words say why, as far
    /// as WhatsApp told us. Trying again from the member's menu is
    /// safe: WhatsApp refuses a second history for the same member.
    Failed(String),
}

/// Why WhatsApp would not share, in words for the person who asked.
fn skip_reason(reason: GroupHistorySkipReason) -> &'static str {
    match reason {
        GroupHistorySkipReason::NoOptedInSuccessfulRecipients => {
            "they are no longer in the group, or joined too long ago to receive recent messages"
        }
        GroupHistorySkipReason::SenderNotAuthorized => {
            "this account is not allowed to share message history in this group"
        }
        GroupHistorySkipReason::UnsupportedGroup => {
            "recent messages cannot be shared in this kind of group"
        }
        GroupHistorySkipReason::AccountPropsUnavailable
        | GroupHistorySkipReason::GroupMetadataUnavailable
        | GroupHistorySkipReason::GroupPropsUnavailable => {
            "WhatsApp did not answer with this group's sharing settings; try again in a moment"
        }
        GroupHistorySkipReason::InvalidProperties => {
            "WhatsApp sent sharing limits YAYAChats cannot use"
        }
        GroupHistorySkipReason::SharingDisabled => {
            "sharing recent messages is turned off for this account or group"
        }
        GroupHistorySkipReason::NoEligibleMessages => "no recent text messages here can be shared",
        _ => "WhatsApp would not share recent messages with them",
    }
}

/// `outcome` as the person who asked should hear it. Retry tokens
/// WhatsApp hands back are dropped on purpose: they live only in
/// memory, and asking again from the member's menu re-checks who may
/// receive history before anything is sent.
fn share_result(outcome: GroupHistoryShareOutcome) -> HistoryShareResult {
    match outcome {
        GroupHistoryShareOutcome::Shared {
            message_count: 0, ..
        } => HistoryShareResult::Skipped("no recent text messages here can be shared".into()),
        GroupHistoryShareOutcome::Shared { message_count, .. } => {
            HistoryShareResult::Shared(message_count)
        }
        GroupHistoryShareOutcome::NotRequested => {
            HistoryShareResult::Skipped("nobody was chosen to receive recent messages".into())
        }
        GroupHistoryShareOutcome::Skipped(reason) => {
            HistoryShareResult::Skipped(skip_reason(reason).into())
        }
        GroupHistoryShareOutcome::PreparationFailed { error }
        | GroupHistoryShareOutcome::UploadFailed { error, .. }
        | GroupHistoryShareOutcome::BundleNotSent { error, .. }
        | GroupHistoryShareOutcome::NoticeNotSent { error, .. }
        | GroupHistoryShareOutcome::RetryRecordsNotStored { error, .. } => {
            HistoryShareResult::Failed(error)
        }
        GroupHistoryShareOutcome::BundleRejected { error, code, .. }
        | GroupHistoryShareOutcome::NoticeRejected { error, code, .. } => {
            HistoryShareResult::Failed(match (error, code) {
                (Some(error), _) => error,
                (None, Some(code)) => format!("WhatsApp refused it (code {code})"),
                (None, None) => "WhatsApp refused it".into(),
            })
        }
        GroupHistoryShareOutcome::BundleRetryableRejection { error, .. }
        | GroupHistoryShareOutcome::NoticeRetryableRejection { error, .. } => {
            HistoryShareResult::Failed(
                error.unwrap_or_else(|| "WhatsApp asked to try again later".into()),
            )
        }
        GroupHistoryShareOutcome::BundleIndeterminate { .. }
        | GroupHistoryShareOutcome::NoticeIndeterminate { .. } => HistoryShareResult::Failed(
            "WhatsApp did not confirm it; it may still have arrived".into(),
        ),
        GroupHistoryShareOutcome::BundlePartialFanout {
            encrypted_devices,
            addressed_devices,
            ..
        } => HistoryShareResult::Failed(format!(
            "it reached only {encrypted_devices} of {addressed_devices} devices"
        )),
        _ => HistoryShareResult::Failed("WhatsApp did not confirm it".into()),
    }
}

/// `messages` as the records WhatsApp's history bundle carries:
/// plain text only, each naming the group, its author and its time,
/// marked accepted — the caller only hands over messages WhatsApp
/// already accepted, never ones still sending or failed. A message
/// from someone else with no author named is left out rather than
/// attributed to the wrong person.
fn history_records(group: &Jid, messages: &[HistoryText]) -> Vec<wa::WebMessageInfo> {
    messages
        .iter()
        .filter(|message| {
            !message.id.is_empty()
                && !message.text.is_empty()
                && message.sent_at > 0
                && (message.from_me || message.sender.is_some())
        })
        .map(|message| {
            let participant = message
                .sender
                .as_ref()
                .map(|sender| sender.as_str().to_owned());
            let mut key = wa::MessageKey::default();
            key.remote_jid = Some(group.to_string());
            key.from_me = Some(message.from_me);
            key.id = Some(message.id.clone());
            key.participant.clone_from(&participant);
            let mut content = wa::Message::default();
            content.conversation = Some(message.text.clone());
            let mut info = wa::WebMessageInfo::default();
            info.key = MessageField::some(key);
            info.message = MessageField::some(content);
            info.message_timestamp = u64::try_from(message.sent_at).ok();
            info.status = Some(wa::web_message_info::Status::SERVER_ACK);
            info.participant = participant;
            info
        })
        .collect()
}

fn rejected(error: &dyn std::fmt::Display) -> ActionError {
    ActionError::Rejected(error.to_string())
}

/// The people a change could not reach, by address.
fn refused(responses: &[ParticipantChangeResponse]) -> Vec<ChatId> {
    responses
        .iter()
        .filter(|response| !response.is_ok())
        .map(|response| {
            ChatId::new(
                &response
                    .phone_number
                    .as_ref()
                    .unwrap_or(&response.jid)
                    .to_string(),
            )
        })
        .collect()
}

fn jids(people: &[ChatId]) -> Result<Vec<Jid>, ActionError> {
    people.iter().map(jid).collect()
}

/// `person` under the address a LID group keeps: their LID when the
/// pairing is known, read from the mappings the library keeps and then
/// from one batched contacts query. `None` when WhatsApp has not
/// disclosed it, so the caller can refuse the add instead of putting a
/// phone number into a group that goes by LID, which WhatsApp Web
/// never sends.
async fn under_lid(client: &Client, person: Jid) -> Option<Jid> {
    if person.is_lid() {
        return Some(person);
    }
    let bare = person.to_non_ad();
    if let Ok(Some(mapping)) = client.get_lid_pn_entry(&bare).await {
        return Some(Jid::lid(&*mapping.lid));
    }
    let info = client
        .contacts()
        .get_user_info(std::slice::from_ref(&bare))
        .await
        .ok()?;
    info.values().find_map(|entry| entry.lid.clone())
}

/// `person` under the address a phone-number group keeps, the
/// mirror of [`under_lid`]: a LID participant there is the same
/// namespace mismatch the other way round.
async fn under_pn(client: &Client, person: Jid) -> Option<Jid> {
    if !person.is_lid() {
        return Some(person);
    }
    let bare = person.to_non_ad();
    if let Ok(Some(mapping)) = client.get_lid_pn_entry(&bare).await {
        return Some(Jid::pn(&*mapping.phone_number));
    }
    let info = client
        .contacts()
        .get_user_info(std::slice::from_ref(&bare))
        .await
        .ok()?;
    info.values().find_map(|entry| entry.pn_jid.clone())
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
            // No participants at create either (fix343): adding
            // people is what removes this device; the group is
            // made empty and people join by invite link/phone.
            let _ = people;
            options.participants = Vec::new();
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
    ) -> Task<Result<(Vec<ChatId>, String), ActionError>> {
        let people = match jids(people) {
            Ok(people) => people,
            Err(error) => return Task::ready(Err(error)),
        };
        // Direct adds are disabled (fix343): on this session every
        // add stanza, PN or converted LID, is answered by WhatsApp
        // removing the device (401 device_removed) before any
        // participant answer, so no namespace shape is safe to
        // send. Refuse locally; callers offer the invite link or
        // adding from the phone. Remove/promote/demote unchanged.
        if change == MemberChange::Add {
            let refused: Vec<ChatId> = people
                .iter()
                .map(|person| ChatId::new(&person.to_string()))
                .collect();
            return Task::ready(Ok((
                refused,
                "codes=- namespace=disabled mode=disabled resolved=0".to_owned(),
            )));
        }
        self.on_group(chat, cx, move |client, group| async move {
            let groups = client.groups();
            // A LID-addressed group keeps its participants by LID, and an
            // add naming a phone number there is a shape WhatsApp Web
            // never sends: the add is refused 403 with no participant
            // accepted, and the session is watched for it. Resolve each
            // person to the group's own namespace first, and refuse the
            // ones WhatsApp has not disclosed a LID for instead of
            // sending a stanza it is known to refuse (fix336).
            let mut unresolved: Vec<ChatId> = Vec::new();
            let mut namespace = String::from("mode=unknown");
            let people = if change == MemberChange::Add {
                match groups
                    .routing_info(&group)
                    .await
                    .map(|routing| routing.addressing_mode)
                    .ok()
                {
                    Some(AddressingMode::Lid) => {
                        let mut resolved: Vec<Jid> = Vec::with_capacity(people.len());
                        for person in &people {
                            match under_lid(&client, person.clone()).await {
                                Some(lid) => resolved.push(lid),
                                None => unresolved.push(ChatId::new(&person.to_string())),
                            }
                        }
                        namespace = format!(
                            "mode=lid resolved={} unresolved={}",
                            resolved.len(),
                            unresolved.len()
                        );
                        resolved
                    }
                    Some(AddressingMode::Pn) => {
                        let mut resolved: Vec<Jid> = Vec::with_capacity(people.len());
                        for person in &people {
                            match under_pn(&client, person.clone()).await {
                                Some(pn) => resolved.push(pn),
                                None => unresolved.push(ChatId::new(&person.to_string())),
                            }
                        }
                        namespace = format!(
                            "mode=pn resolved={} unresolved={}",
                            resolved.len(),
                            unresolved.len()
                        );
                        resolved
                    }
                    // The group's namespace could not be read:
                    // sending anyway is the unsafe shape this
                    // fix exists to stop, so refuse locally and
                    // send nothing (fix336).
                    None => {
                        unresolved = people
                            .iter()
                            .map(|person| ChatId::new(&person.to_string()))
                            .collect();
                        namespace =
                            format!("mode=unknown resolved=0 unresolved={}", unresolved.len());
                        Vec::new()
                    }
                }
            } else {
                people
            };
            if people.is_empty() {
                tracing::info!(namespace = %namespace, "group member change not sent");
                return Ok((unresolved, format!("codes=- namespace={namespace}")));
            }
            let responses = match change {
                MemberChange::Add => groups.add_participants(group, &people).await,
                MemberChange::Remove => groups.remove_participants(group, &people).await,
                MemberChange::Promote => groups.promote_participants(group, &people).await,
                MemberChange::Demote => groups.demote_participants(group, &people).await,
            }
            .map_err(|error| rejected(&error))?;
            let mut refused = refused(&responses);
            refused.extend(unresolved);
            // Per-participant codes, no addresses: 403 privacy
            // reads differently from 401/409/429 when a device
            // unlink follows an add (fix325).
            let mut codes: Vec<String> = responses
                .iter()
                .map(|response| {
                    format!(
                        "{}/{}",
                        response.status.as_deref().unwrap_or("-"),
                        response.error.as_deref().unwrap_or("-")
                    )
                })
                .collect();
            codes.sort();
            // Codes ride back to the caller for yayachats.log:
            // tracing alone is lost on a Windows GUI, and
            // 403/409/429 read differently when an unlink
            // follows an add. No addresses, no token values.
            let detail = format!(
                "codes={} add_request={} namespace={} {}",
                codes.join(","),
                responses
                    .iter()
                    .any(|response| response.add_request.is_some()),
                if people
                    .iter()
                    .any(|person| person.to_string().ends_with("@lid"))
                {
                    "lid"
                } else {
                    "pn"
                },
                namespace
            );
            tracing::info!(
                ?change,
                asked = people.len(),
                refused = refused.len(),
                detail,
                "group member change answered"
            );
            Ok((refused, detail))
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
        // Approving is adding too (fix343): refuse locally,
        // approve from the phone. Rejecting stays allowed.
        if approve {
            return Task::ready(Err(ActionError::Rejected(
                "approving is turned off here because WhatsApp removes this device when members are added; approve from the phone".to_owned(),
            )));
        }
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

    /// Shares `messages`, the recent text of group `chat` read from
    /// this computer, with `member`, who joined lately. WhatsApp
    /// decides who may receive it — joined recently, not already
    /// sent history, and this account allowed to share by the
    /// group's rule — and how many of the messages fit its count and
    /// age limits; the result says what it did. Only plain text
    /// goes, as WhatsApp's own sharing sends.
    pub fn share_recent_history(
        &self,
        chat: &ChatId,
        member: &ChatId,
        messages: Vec<HistoryText>,
        cx: &App,
    ) -> Task<Result<HistoryShareResult, ActionError>> {
        let member = match jid(member) {
            Ok(member) => member,
            Err(error) => return Task::ready(Err(error)),
        };
        self.on_group(chat, cx, move |client, group| async move {
            let records = history_records(&group, &messages);
            if records.is_empty() {
                // Nothing shareable here: say so, never a success
                // with nothing sent.
                return Ok(HistoryShareResult::Skipped(
                    "no recent text messages here can be shared".into(),
                ));
            }
            let offered = records.len();
            let outcome = client
                .groups()
                .share_group_history_with_members(group, &[member], &records)
                .await
                .map_err(|error| rejected(&error))?;
            let result = share_result(outcome);
            // Counts and the outcome only: no words, no addresses.
            match &result {
                HistoryShareResult::Shared(count) => {
                    tracing::info!(offered, shared = count, "recent group messages shared");
                }
                HistoryShareResult::Skipped(reason) => {
                    tracing::info!(offered, %reason, "recent group messages not shared");
                }
                HistoryShareResult::Failed(reason) => {
                    tracing::warn!(offered, %reason, "sharing recent group messages failed");
                }
            }
            Ok(result)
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

#[cfg(test)]
mod tests {
    use super::{HistoryShareResult, HistoryText, history_records, share_result};
    use crate::ChatId;
    use whatsapp_rust::{GroupHistoryShareOutcome, GroupHistorySkipReason, Jid};

    fn text(id: &str, from_me: bool, sender: Option<&str>) -> HistoryText {
        HistoryText {
            id: id.into(),
            from_me,
            sender: sender.map(ChatId::new),
            sent_at: 1_700_000_000,
            text: "hello".into(),
        }
    }

    #[test]
    fn records_name_the_group_author_and_time() {
        let group: Jid = "120363000000000001@g.us".parse().expect("group address");
        let records = history_records(
            &group,
            &[
                text("A", false, Some("5511@s.whatsapp.net")),
                text("B", true, None),
                // No author named: left out, never misattributed.
                text("C", false, None),
            ],
        );
        assert_eq!(records.len(), 2);
        let key = records[0].key.as_option().expect("key");
        assert_eq!(key.remote_jid.as_deref(), Some("120363000000000001@g.us"));
        assert_eq!(key.participant.as_deref(), Some("5511@s.whatsapp.net"));
        assert_eq!(key.from_me, Some(false));
        assert_eq!(
            records[0]
                .message
                .as_option()
                .and_then(|message| message.conversation.as_deref()),
            Some("hello")
        );
        assert_eq!(records[0].message_timestamp, Some(1_700_000_000));
        assert_eq!(
            records[1].key.as_option().and_then(|key| key.from_me),
            Some(true)
        );
    }

    #[test]
    fn outcomes_say_what_happened() {
        assert_eq!(
            share_result(GroupHistoryShareOutcome::Shared {
                bundle_message_id: "bundle".into(),
                notice_message_id: "notice".into(),
                message_count: 25,
            }),
            HistoryShareResult::Shared(25)
        );
        assert!(matches!(
            share_result(GroupHistoryShareOutcome::Skipped(
                GroupHistorySkipReason::SharingDisabled
            )),
            HistoryShareResult::Skipped(_)
        ));
        assert!(matches!(
            share_result(GroupHistoryShareOutcome::BundleRejected {
                bundle_message_id: "bundle".into(),
                error: None,
                code: Some("403".into()),
            }),
            HistoryShareResult::Failed(reason) if reason.contains("403")
        ));
    }
}
