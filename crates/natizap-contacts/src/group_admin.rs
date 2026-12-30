//! Running a group from its profile: its name, description and picture,
//! who is in it and who runs it, its rules, its invite link and the
//! people asking to join; leaving it.

mod view;

use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{
    App, ClipboardItem, Context, Entity, EventEmitter, Focusable as _, PathPromptOptions, Pixels,
    Point, SharedString, Task, Window,
};
use natizap_protocol::{
    ActionError, ChatId, GROUP_DESCRIPTION_LIMIT, GROUP_NAME_LIMIT, GroupRule, HistoryShareResult,
    MemberChange, RefusedMember, Who,
};
use natizap_ui::{Submitted, TextInput, Tr as _, fill};

use crate::panel::{ProfilePanel, image};

/// The user wants to add people to the group whose profile shows: the app
/// asks who, and hands them to [`ProfilePanel::add_members`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MembersAddRequested;

/// The user wants the group's recent messages shared with a member
/// who joined lately: the app reads them from its history and hands
/// them to WhatsApp, then answers with
/// [`ProfilePanel::history_share_done`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryShareRequested {
    /// The member to receive them.
    pub member: ChatId,
    /// How many of the newest text messages to offer: 25, 50 or 100.
    /// WhatsApp's own count and age limits may send fewer.
    pub count: usize,
}

/// The user wants the invite link direct-messaged to people
/// privacy would not let be added: the app sends it through the
/// message log, so it is filed and shown in each person's chat
/// like any sent message, then answers with
/// [`ProfilePanel::invite_link_done`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InviteLinkSendRequested {
    /// The people to receive it, by phone address.
    pub people: Vec<ChatId>,
    /// The message carrying the link.
    pub text: String,
}

/// The user wants the group link forwarded through the chat picker:
/// the app asks which chats, sends `text` to each, then answers with
/// [`ProfilePanel::group_link_forward_done`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupLinkForwardRequested {
    /// The message carrying the link.
    pub text: String,
}

/// The group was renamed here and WhatsApp took it: the chat list, the
/// header and every tab showing the group have to say the new name
/// without being reopened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupRenamed {
    /// The group.
    pub chat: ChatId,
    /// Its name now.
    pub name: String,
}

/// A line of the group that can be written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GroupField {
    Name,
    Description,
}

impl GroupField {
    fn limit(self) -> usize {
        match self {
            Self::Name => GROUP_NAME_LIMIT,
            Self::Description => GROUP_DESCRIPTION_LIMIT,
        }
    }
}

/// A member whose menu is open, and where.
#[derive(Debug, Clone)]
pub(crate) struct MemberMenu {
    pub(crate) at: Point<Pixels>,
    pub(crate) member: ChatId,
    pub(crate) admin: bool,
}

/// What running the group from its profile has under way.
#[derive(Debug, Default)]
pub(crate) struct Admin {
    /// A line being written, and the field it is written in.
    pub(crate) editing: Option<(GroupField, Entity<TextInput>)>,
    /// A change waiting for WhatsApp.
    pub(crate) busy: bool,
    /// Why the last change failed, or who could not be added.
    pub(crate) note: Option<SharedString>,
    pub(crate) member_menu: Option<MemberMenu>,
    /// The member whose share-recent-messages counts are open, and
    /// where: the second menu the first one leads to.
    pub(crate) share_counts: Option<MemberMenu>,
    /// Where the picture's menu is open.
    pub(crate) picture_menu: Option<Point<Pixels>>,
    /// The invite link, once asked for.
    pub(crate) invite: Option<String>,
    /// People privacy would not let be added directly, waiting
    /// for the invite link to be sent to them instead.
    pub(crate) invite_for: Vec<ChatId>,
    /// People just added, offered recent messages in the profile
    /// as the phone offers them right after adding.
    pub(crate) share_offer: Vec<ChatId>,
    /// People asking to join, waiting for an admin.
    pub(crate) requests: Vec<ChatId>,
    /// Leaving is being confirmed.
    pub(crate) confirm_leave: bool,
    /// The group's permissions are open in its profile.
    pub(crate) permissions: bool,
    /// The collapsed Group link drop list under the group name is open.
    pub(crate) link_open: bool,
    /// Manage permissions inside Group link is being edited.
    pub(crate) link_permissions_edit: bool,
    /// Resetting the group link is being confirmed.
    pub(crate) confirm_reset_link: bool,
    /// The group link QR code is shown inside Group link.
    pub(crate) show_link_qr: bool,
    /// Result of the last Group link action, shown inside the
    /// drop list where it was pressed (fix455): the admin note
    /// at the profile's foot was out of sight, so Share read
    /// as doing nothing.
    pub(crate) link_note: Option<SharedString>,
}

impl EventEmitter<MembersAddRequested> for ProfilePanel {}
impl EventEmitter<HistoryShareRequested> for ProfilePanel {}
impl EventEmitter<InviteLinkSendRequested> for ProfilePanel {}
impl EventEmitter<GroupLinkForwardRequested> for ProfilePanel {}
impl EventEmitter<GroupRenamed> for ProfilePanel {}

impl ProfilePanel {
    /// Whether this account may change the group's name, picture and
    /// description: an admin, or any member while the group allows it.
    pub(crate) fn can_edit(&self, cx: &App) -> bool {
        self.group
            .as_ref()
            .is_some_and(|group| group.own_admin || (!group.locked && self.is_member(cx)))
    }

    /// Whether this account runs the group.
    pub(crate) fn own_admin(&self) -> bool {
        self.group.as_ref().is_some_and(|group| group.own_admin)
    }

    /// Whether this account is in the group.
    pub(crate) fn is_member(&self, cx: &App) -> bool {
        let protocol = self.protocol.read(cx);
        self.group.as_ref().is_some_and(|group| {
            group.members.iter().any(|member| {
                protocol.is_own(&member.address)
                    || member
                        .phone
                        .as_ref()
                        .is_some_and(|phone| protocol.is_own(phone))
            })
        })
    }

    /// Whether this account may share the group's recent messages
    /// with a member who joined lately: an admin always, a member
    /// only where the group lets everyone — WhatsApp leaves the mode
    /// out when it was never changed, and then only admins share.
    /// While messages disappear in this group the choice stays
    /// hidden: the history here does not say which messages were
    /// set to disappear, and those must never be shared.
    pub(crate) fn can_share_history(&self, cx: &App) -> bool {
        let disappearing = self
            .settings
            .as_ref()
            .is_some_and(|settings| settings.disappearing.is_some());
        !disappearing
            && self.is_member(cx)
            && self
                .group
                .as_ref()
                .is_some_and(|group| group.own_admin || group.share_history == Some(Who::Everyone))
    }

    /// Why sharing recent messages is not this account's to do
    /// here, when it is not: said beside the choice instead of
    /// the choice vanishing, so adding a member and finding no
    /// option still answers why.
    pub(crate) fn share_history_block(&self, cx: &App) -> Option<&'static str> {
        if self
            .settings
            .as_ref()
            .is_some_and(|settings| settings.disappearing.is_some())
        {
            Some("disappearing messages are on")
        } else if !self.is_member(cx) {
            Some("members only")
        } else if !self
            .group
            .as_ref()
            .is_some_and(|group| group.own_admin || group.share_history == Some(Who::Everyone))
        {
            Some("admins only")
        } else {
            None
        }
    }

    /// The profile's Share recent messages row, pressed: sharing
    /// is per member, so it says where the choice lives and
    /// shows every member to pick the new one from; where the
    /// group's rule forbids it, it says that instead.
    pub(crate) fn explain_share_history(&mut self, cx: &mut Context<Self>) {
        // Direct action, not a signpost: pressing the row offers
        // the members here, each with the count choice, the same
        // offer shown right after adding. Just-added members
        // already offered stay first.
        if let Some(reason) = self.share_history_block(cx) {
            self.admin.note = Some(
                fill(
                    cx.tr("Recent messages cannot be shared here: {reason}."),
                    &[("reason", cx.tr(reason))],
                )
                .into(),
            );
            cx.notify();
            return;
        }
        let protocol = self.protocol.read(cx);
        if let Some(group) = &self.group {
            for member in &group.members {
                if self.admin.share_offer.len() >= 10 {
                    break;
                }
                let own = protocol.is_own(&member.address)
                    || member
                        .phone
                        .as_ref()
                        .is_some_and(|phone| protocol.is_own(phone));
                let person = member
                    .phone
                    .clone()
                    .unwrap_or_else(|| member.address.clone());
                if !own && !self.admin.share_offer.contains(&person) {
                    self.admin.share_offer.push(person);
                }
            }
        }
        self.admin.note = Some(
            cx.tr("Choose the new member below, then how many recent messages to send them.")
                .into(),
        );
        cx.notify();
    }

    /// Asks the app to share the last `count` text messages with
    /// `member`, saying so while it runs.
    pub(crate) fn request_history_share(
        &mut self,
        member: ChatId,
        count: usize,
        cx: &mut Context<Self>,
    ) {
        if self.admin.busy {
            return;
        }
        self.admin.member_menu = None;
        self.admin.share_counts = None;
        self.admin.share_offer.retain(|offered| offered != &member);
        self.admin.busy = true;
        self.admin.note = Some(cx.tr("Sharing recent messages…").into());
        cx.emit(HistoryShareRequested { member, count });
        cx.notify();
    }

    /// Sharing recent messages ended: say what WhatsApp did.
    pub fn history_share_done(
        &mut self,
        result: Result<HistoryShareResult, ActionError>,
        cx: &mut Context<Self>,
    ) {
        self.admin.busy = false;
        self.admin.note = Some(match result {
            Ok(HistoryShareResult::Shared(0)) => cx
                .tr("Recent messages were not shared: no recent text messages here can be shared.")
                .into(),
            Ok(HistoryShareResult::Shared(count)) => fill(
                cx.tr(
                    "WhatsApp accepted {count} recent messages for them. If they see nothing, ask them to open the group, then share again from their menu.",
                ),
                &[("count", &count.to_string())],
            )
            .into(),
            Ok(HistoryShareResult::Skipped(reason)) => fill(
                cx.tr("Recent messages were not shared: {reason}."),
                &[("reason", &reason)],
            )
            .into(),
            Ok(HistoryShareResult::Failed(reason)) => fill(
                cx.tr("Sharing recent messages failed: {reason}"),
                &[("reason", &reason)],
            )
            .into(),
            Err(error) => fill(
                cx.tr("Sharing recent messages failed: {error}"),
                &[("error", &error.to_string())],
            )
            .into(),
        });
        cx.notify();
    }

    /// Asks WhatsApp again what the group is, after a change.
    pub(crate) fn reload_group(&mut self, cx: &mut Context<Self>) {
        let reading = self.protocol.read(cx).group_info(&self.chat, cx);
        cx.spawn(async move |this, cx| match reading.await {
            Ok(group) => {
                let _ = this.update(cx, |panel, cx| {
                    let admin = group.own_admin;
                    panel.group = Some(group);
                    if admin {
                        panel.load_requests(cx);
                    }
                    cx.notify();
                });
            }
            Err(error) => tracing::debug!(%error, "group details unavailable"),
        })
        .detach();
    }

    /// Reads who is asking to join, for an admin.
    pub(crate) fn load_requests(&self, cx: &mut Context<Self>) {
        let reading = self.protocol.read(cx).group_requests(&self.chat, cx);
        cx.spawn(async move |this, cx| match reading.await {
            Ok(requests) => {
                let _ = this.update(cx, |panel, cx| {
                    panel.admin.requests = requests;
                    cx.notify();
                });
            }
            Err(error) => tracing::debug!(%error, "join requests unavailable"),
        })
        .detach();
    }

    /// Runs `change`, then shows the group as it is now, or why it failed
    /// in the words `failed` gives.
    fn run_change<T: 'static>(
        &mut self,
        change: Task<Result<T, ActionError>>,
        failed: &'static str,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.run_change_reload(change, failed, done, true, cx);
    }

    /// `reload` false for add/invite/approve: a privacy refusal
    /// is Ok(refused), and reloading then fired routing + full
    /// metadata + join-request IQs seconds after a 403 -- the
    /// burst around a watched add that can tip the server into
    /// unlinking this device. The group update notice refreshes
    /// the list; an explicit profile open reloads.
    fn run_change_reload<T: 'static>(
        &mut self,
        change: Task<Result<T, ActionError>>,
        failed: &'static str,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        reload: bool,
        cx: &mut Context<Self>,
    ) {
        self.admin.busy = true;
        self.admin.note = None;
        cx.spawn(async move |this, cx| {
            let result = change.await;
            let _ = this.update(cx, |panel, cx| {
                panel.admin.busy = false;
                match result {
                    Ok(value) => {
                        done(panel, value, cx);
                        if reload {
                            panel.reload_group(cx);
                        }
                    }
                    Err(error) => {
                        tracing::warn!(%error, "could not change a group");
                        natizap_ui::log_note(&format!("group change failed error={error}"));
                        panel.admin.note =
                            Some(fill(cx.tr(failed), &[("error", &error.to_string())]).into());
                        // No reload burst after failure/refusal (fix328).
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn start_editing(
        &mut self,
        field: GroupField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = match field {
            GroupField::Name => self.title.to_string(),
            GroupField::Description => self
                .group
                .as_ref()
                .and_then(|group| group.description.clone())
                .unwrap_or_default(),
        };
        let input = cx.new(|cx| {
            let input = TextInput::new(
                match field {
                    GroupField::Name => "Group name",
                    GroupField::Description => "Group description",
                },
                cx,
            );
            match field {
                GroupField::Name => input,
                GroupField::Description => input.wrapping(),
            }
        });
        input.update(cx, |input, cx| input.insert(&text, window, cx));
        cx.subscribe(&input, move |panel, _, Submitted(text), cx| {
            panel.save(field, text, cx);
        })
        .detach();
        cx.observe(&input, |_, _, cx| cx.notify()).detach();
        window.focus(&input.focus_handle(cx), cx);
        self.admin.editing = Some((field, input));
        self.admin.note = None;
        cx.notify();
    }

    pub(crate) fn stop_editing(&mut self, cx: &mut Context<Self>) {
        if self.admin.editing.take().is_some() {
            cx.notify();
        }
    }

    fn save(&mut self, field: GroupField, text: &str, cx: &mut Context<Self>) {
        let text = text.trim().to_owned();
        if (field == GroupField::Name && text.is_empty()) || text.chars().count() > field.limit() {
            return;
        }
        self.admin.editing = None;
        let protocol = self.protocol.read(cx);
        match field {
            GroupField::Name => {
                let saving = protocol.set_group_name(&self.chat, text.clone(), cx);
                let chat = self.chat.clone();
                self.run_change(
                    saving,
                    "Could not rename the group: {error}",
                    move |panel, (), cx| {
                        panel.title = text.clone().into();
                        // The list, the header and the tabs follow here,
                        // without waiting for the phone to echo it back.
                        cx.emit(GroupRenamed {
                            chat: chat.clone(),
                            name: text.clone(),
                        });
                    },
                    cx,
                );
            }
            GroupField::Description => {
                let saving = protocol.set_group_description(&self.chat, text, cx);
                self.run_change(
                    saving,
                    "Could not change the description: {error}",
                    |_, (), _| {},
                    cx,
                );
            }
        }
    }

    /// Adds `people` to the group, saying who could not be added.
    pub fn add_members(&mut self, people: &[ChatId], cx: &mut Context<Self>) {
        self.change_members(MemberChange::Add, people, cx);
    }

    pub(crate) fn change_members(
        &mut self,
        change: MemberChange,
        people: &[ChatId],
        cx: &mut Context<Self>,
    ) {
        self.admin.member_menu = None;
        self.admin.share_counts = None;
        // One change at a time: a double press must not send the
        // same add twice concurrently.
        if people.is_empty() || self.admin.busy {
            return;
        }
        // zapfast's filter (fix356): drop this account, anyone
        // already in the group, and duplicates, then everyone
        // left goes in the one add. No invite-only guard, no
        // cooldown and no one-person cap stand in front of it.
        let protocol = self.protocol.read(cx);
        let mut deduped: Vec<ChatId> = Vec::new();
        for person in people {
            let already = change == MemberChange::Add
                && (protocol.is_own(person)
                    || self.group.as_ref().is_some_and(|group| {
                        group.members.iter().any(|member| {
                            &member.address == person || member.phone.as_ref() == Some(person)
                        })
                    }));
            if already {
                self.admin.invite_for.retain(|kept| kept != person);
            } else if !deduped.contains(person) {
                deduped.push(person.clone());
            }
        }
        if deduped.is_empty() {
            self.admin.note = Some(cx.tr("They are already in the group.").into());
            cx.notify();
            return;
        }
        let people = &deduped[..];
        // In a group where new members need an admin's approval, a plain
        // member's additions wait for that approval instead of landing;
        // saying so beats blaming their privacy settings.
        let needs_approval = change == MemberChange::Add
            && self
                .group
                .as_ref()
                .is_some_and(|group| group.approval && !group.own_admin);
        let added_people = people.to_vec();
        let added = added_people.len();
        // Pre-send line, local file only: if WhatsApp cuts the
        // session before answering, the log still proves a
        // stanza was on its way and in which shape.
        natizap_ui::log_note(&format!(
            "group member change sending change={change:?} asked={added} namespace={}",
            if change == MemberChange::Add {
                "zapfast"
            } else if added_people
                .iter()
                .any(|person| person.as_str().ends_with("@lid"))
            {
                "lid"
            } else {
                "pn"
            }
        ));
        let changing = self
            .protocol
            .read(cx)
            .change_group_members(&self.chat, change, people, cx);
        self.run_change_reload(
            changing,
            "Could not change the group's members: {error}",
            move |panel, (refused, detail): (Vec<RefusedMember>, String), cx| {
                natizap_ui::log_note(&format!(
                    "group member change answered asked={added} refused={} {detail}",
                    refused.len()
                ));
                let refused_people: Vec<ChatId> =
                    refused.iter().map(|refused| refused.person.clone()).collect();
                if change == MemberChange::Add && refused.len() < added {
                    // Say where sharing recent messages lives, now
                    // there is a new member to share with, instead
                    // of leaving it to be found in their menu.
                    panel.all_members = true;
                    if panel.can_share_history(cx) {
                        // Like the phone: right after adding, offer
                        // to send them the recent messages, here in
                        // the profile, not buried in their menu.
                        panel.admin.share_offer = added_people
                            .iter()
                            .filter(|person| !refused_people.contains(person))
                            .cloned()
                            .collect();
                    }
                    panel.admin.note = Some(match panel.share_history_block(cx) {
                        Some(reason) => fill(
                            cx.tr(
                                "Member added. Recent messages cannot be shared here: {reason}.",
                            ),
                            &[("reason", cx.tr(reason))],
                        )
                        .into(),
                        None => cx
                            .tr(
                                "Member added. Press the menu beside them, then Share recent messages.",
                            )
                            .into(),
                    });
                }
                if !refused.is_empty() {
                    if change == MemberChange::Add && !needs_approval {
                        panel.note_refused_adds(refused, cx);
                    } else {
                        let note = if needs_approval {
                            "{count} not added yet: an admin must approve them first"
                        } else {
                            "{count} could not be added or changed: their privacy settings may not allow it"
                        };
                        panel.admin.note = Some(
                            fill(cx.tr(note), &[("count", &refused.len().to_string())]).into(),
                        );
                    }
                }
            },
            false,
            cx,
        );
    }

    /// Opens or closes the group's permissions in its profile.
    pub(crate) fn toggle_permissions(&mut self, cx: &mut Context<Self>) {
        self.admin.permissions = !self.admin.permissions;
        cx.notify();
    }

    pub(crate) fn set_rule(&mut self, rule: GroupRule, on: bool, cx: &mut Context<Self>) {
        if let Some(group) = &mut self.group {
            let who = Some(if on { Who::Admins } else { Who::Everyone });
            match rule {
                GroupRule::AdminsOnlySend => group.admins_only = on,
                GroupRule::AdminsOnlyEdit => group.locked = on,
                GroupRule::AdminsOnlyAdd => group.add_members = who,
                GroupRule::AdminsOnlyInvite => group.share_invite = who,
                GroupRule::AdminsOnlyHistory => group.share_history = who,
                GroupRule::AdminApproval => group.approval = on,
            }
        }
        let setting = self
            .protocol
            .read(cx)
            .set_group_rule(&self.chat, rule, on, cx);
        self.run_change(
            setting,
            "Could not change the group's settings: {error}",
            |_, (), _| {},
            cx,
        );
    }

    /// Shows the invite link, a new one when `reset`, and copies it.
    pub(crate) fn invite_link(&mut self, reset: bool, cx: &mut Context<Self>) {
        self.invite_link_copy(reset, true, cx);
    }

    /// Fetches the invite link, copying it only when `copy` asks:
    /// opening the Group link drop list shows it without touching
    /// the clipboard. The link itself is never logged.
    pub(crate) fn invite_link_copy(&mut self, reset: bool, copy: bool, cx: &mut Context<Self>) {
        natizap_ui::log_note(&format!("group link fetch reset={reset} copy={copy}"));
        let asking = self
            .protocol
            .read(cx)
            .group_invite_link(&self.chat, reset, cx);
        self.run_change_reload(
            asking,
            "Could not get the invite link: {error}",
            move |panel, link: String, cx| {
                natizap_ui::log_note(&format!("group link fetched reset={reset}"));
                if copy {
                    cx.write_to_clipboard(ClipboardItem::new_string(link.clone()));
                    panel.admin.note = Some(cx.tr("Link copied").into());
                    panel.admin.link_note =
                        Some(cx.tr("Link copied — paste it anywhere to share").into());
                    natizap_ui::log_note("group link copied");
                }
                panel.admin.invite = Some(link);
            },
            false,
            cx,
        );
    }

    /// Opens or closes the Group link drop list under the group
    /// name, fetching the link the first time it opens where this
    /// account may see it.
    pub(crate) fn toggle_group_link(&mut self, can_invite: bool, cx: &mut Context<Self>) {
        self.admin.link_open = !self.admin.link_open;
        natizap_ui::log_note(&format!(
            "group link section open={} can_invite={can_invite}",
            self.admin.link_open
        ));
        if self.admin.link_open && can_invite && self.admin.invite.is_none() && !self.admin.busy {
            self.invite_link_copy(false, false, cx);
        }
        cx.notify();
    }

    /// Copies the group link, fetching it first when not held yet.
    pub(crate) fn copy_group_link(&mut self, cx: &mut Context<Self>) {
        natizap_ui::log_note("group link copy pressed");
        self.copy_invite_link(cx);
    }

    /// Share link on this computer copies it, ready to paste
    /// anywhere; there is no system share sheet to hand it to.
    pub(crate) fn share_group_link(&mut self, cx: &mut Context<Self>) {
        natizap_ui::log_note("group link share pressed");
        if let Some(link) = self.admin.invite.clone() {
            cx.write_to_clipboard(ClipboardItem::new_string(link));
            self.admin.note = Some(cx.tr("Link copied — paste it anywhere to share").into());
            self.admin.link_note = self.admin.note.clone();
            natizap_ui::log_note("group link share copied");
            cx.notify();
        } else {
            self.admin.link_note = Some(cx.tr("Loading link…").into());
            cx.notify();
            self.invite_link(false, cx);
        }
    }

    /// Forwards the group link through the chat picker.
    pub(crate) fn forward_group_link(&mut self, cx: &mut Context<Self>) {
        let Some(link) = self.admin.invite.clone() else {
            self.invite_link_copy(false, false, cx);
            return;
        };
        natizap_ui::log_note("group link forward picker requested");
        let text = format!("Join {}: {link}", self.title);
        cx.emit(GroupLinkForwardRequested { text });
    }

    /// Forwarding the group link ended: say how many chats got it.
    pub fn group_link_forward_done(&mut self, sent: usize, failed: usize, cx: &mut Context<Self>) {
        natizap_ui::log_note(&format!(
            "group link forward done sent={sent} failed={failed}"
        ));
        self.admin.link_note = None;
        self.admin.note = Some(if failed == 0 {
            fill(
                cx.tr("Group link sent to {count} chats."),
                &[("count", &sent.to_string())],
            )
            .into()
        } else {
            fill(
                cx.tr("Group link sent to {sent}; {failed} could not be reached."),
                &[("sent", &sent.to_string()), ("failed", &failed.to_string())],
            )
            .into()
        });
        self.admin.link_note = self.admin.note.clone();
        cx.notify();
    }

    /// Who could not be added, by name and reason, as zapfast
    /// reports them (fix356): `403` privacy, `408` recently
    /// left, `500` group full. The invite link is only
    /// suggested for the privacy refusals, and fetched or sent
    /// only when its button below is pressed: no metadata
    /// reload, invite fetch or DM chaining follows a refusal
    /// by itself.
    fn note_refused_adds(&mut self, refused: Vec<RefusedMember>, cx: &mut Context<Self>) {
        self.admin.invite_for = refused
            .iter()
            .filter(|refused| refused.code.as_deref() == Some("403"))
            .map(|refused| refused.person.clone())
            .collect();
        let lines: Vec<String> = refused
            .iter()
            .map(|refused| {
                let reason = match refused.code.as_deref() {
                    Some("403") => cx.tr(
                        "their privacy settings do not allow being added; send them the invite link below",
                    ),
                    Some("408") => cx.tr("they left this group recently and cannot rejoin yet"),
                    Some("500") => cx.tr("the group is full"),
                    _ => cx.tr("WhatsApp would not add them"),
                };
                fill(
                    cx.tr("{name} could not be added: {reason}."),
                    &[
                        ("name", &self.person_name(&refused.person)),
                        ("reason", reason),
                    ],
                )
            })
            .collect();
        let note = lines.join(" ");
        self.admin.note = Some(match self.admin.note.take() {
            Some(added) => format!("{added} {note}").into(),
            None => note.into(),
        });
        cx.notify();
    }

    /// Sends the invite link by direct message to everyone
    /// privacy would not let be added, as the button beside the
    /// refusal asks: they receive the link and join by tapping
    /// it. The note says who it reached and who it did not.
    pub(crate) fn send_invite_link(&mut self, cx: &mut Context<Self>) {
        // The invite is the way in when privacy refuses a direct add,
        // sent only when this button is pressed (fix356).
        let people = std::mem::take(&mut self.admin.invite_for);
        if people.is_empty() || self.admin.busy {
            self.admin.invite_for = people;
            return;
        }
        self.admin.busy = true;
        self.admin.note = Some(cx.tr("Sending the invite link\u{2026}").into());
        cx.notify();
        let (protocol, chat, title) =
            (self.protocol.clone(), self.chat.clone(), self.title.clone());
        cx.spawn(async move |this, cx| {
            // The link first, unless the refusal already fetched it.
            let held = this
                .update(cx, |panel, _| panel.admin.invite.clone())
                .ok()
                .flatten();
            let link = match held {
                Some(link) => Ok(link),
                None => {
                    let asking =
                        cx.update(|cx| protocol.read(cx).group_invite_link(&chat, false, cx));
                    asking.await.map_err(|error| error.to_string())
                }
            };
            match link {
                Ok(link) => {
                    let text = format!("Join {title}: {link}");
                    let _ = this.update(cx, |panel, cx| {
                        panel.admin.invite = Some(link);
                        cx.emit(InviteLinkSendRequested { people, text });
                    });
                }
                Err(_) => {
                    let _ = this.update(cx, |panel, cx| {
                        panel.invite_link_done(Vec::new(), people, cx);
                    });
                }
            }
        })
        .detach();
    }

    /// Sending the invite link ended: say who it reached. The
    /// message itself stands in each reached person's chat.
    pub fn invite_link_done(
        &mut self,
        sent: Vec<ChatId>,
        failed: Vec<ChatId>,
        cx: &mut Context<Self>,
    ) {
        self.admin.busy = false;
        self.admin.invite_for = failed.clone();
        self.admin.note = Some(if failed.is_empty() {
            fill(
                cx.tr(
                    "Invite link sent to {count}. They join by tapping it; share recent messages only after they join. If WhatsApp says they cannot join because they were removed, the link cannot bring them back: an admin must add them from the phone.",
                ),
                &[("count", &sent.len().to_string())],
            )
            .into()
        } else if sent.is_empty() {
            cx.tr(
                "The invite link could not be sent. Copy it from Group link and send it to them yourself.",
            )
            .into()
        } else {
            fill(
                cx.tr(
                    "Invite link sent to {sent}; {failed} could not be reached. Copy it from Group link for them.",
                ),
                &[
                    ("sent", &sent.len().to_string()),
                    ("failed", &failed.len().to_string()),
                ],
            )
            .into()
        });
        cx.notify();
    }

    /// Copies the invite link for the refused people, as the
    /// button beside the refusal asks.
    pub(crate) fn copy_invite_link(&mut self, cx: &mut Context<Self>) {
        if let Some(link) = self.admin.invite.clone() {
            cx.write_to_clipboard(ClipboardItem::new_string(link));
            self.admin.note = Some(cx.tr("Link copied").into());
            self.admin.link_note = self.admin.note.clone();
            natizap_ui::log_note("group link copied");
            cx.notify();
        } else {
            self.admin.link_note = Some(cx.tr("Loading link…").into());
            cx.notify();
            self.invite_link(false, cx);
        }
    }

    /// Approving is adding (fix343): refused here, nothing sent,
    /// and the request stays listed for the phone to answer.
    pub(crate) fn approve_request(&mut self, cx: &mut Context<Self>) {
        self.admin.note = Some(
            cx.tr("Approving is turned off here because WhatsApp removes this device when members are added; approve from the phone")
                .into(),
        );
        cx.notify();
    }

    pub(crate) fn reject_requests(&mut self, people: &[ChatId], cx: &mut Context<Self>) {
        if self.admin.busy {
            return;
        }
        self.admin
            .requests
            .retain(|request| !people.contains(request));
        let answering = self
            .protocol
            .read(cx)
            .reject_group_requests(&self.chat, people, cx);
        self.run_change_reload(
            answering,
            "Could not answer the request: {error}",
            |_, (), _| {},
            false,
            cx,
        );
    }

    pub(crate) fn leave(&mut self, cx: &mut Context<Self>) {
        self.admin.confirm_leave = false;
        let leaving = self.protocol.read(cx).leave_group(&self.chat, cx);
        self.run_change(
            leaving,
            "Could not leave the group: {error}",
            |_, (), _| {},
            cx,
        );
    }

    /// Asks for a photo and makes it the group's picture, cut square.
    pub(crate) fn upload_picture(&mut self, cx: &mut Context<Self>) {
        self.admin.picture_menu = None;
        let picking = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(cx.tr("Choose").into()),
        });
        cx.spawn(async move |this, cx| {
            let path: PathBuf = match picking.await {
                Ok(Ok(Some(mut paths))) if !paths.is_empty() => paths.swap_remove(0),
                Ok(Ok(_)) | Err(_) => return,
                Ok(Err(error)) => {
                    tracing::warn!(%error, "could not ask for a photo");
                    return;
                }
            };
            let made = cx
                .background_spawn(async move {
                    let bytes = std::fs::read(&path).map_err(|error| error.to_string())?;
                    natizap_profiles::square_jpeg(&bytes).map_err(|error| error.to_string())
                })
                .await;
            let _ = this.update(cx, |panel, cx| match made {
                Ok(jpeg) => panel.send_picture(Some(jpeg), cx),
                Err(error) => {
                    tracing::warn!(%error, "could not read the chosen photo");
                    panel.admin.note =
                        Some(cx.tr("That file is not a photo YAYAChats can read").into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Makes `jpeg` the group's picture, or removes it when `None`.
    pub(crate) fn send_picture(&mut self, jpeg: Option<Vec<u8>>, cx: &mut Context<Self>) {
        self.admin.picture_menu = None;
        let sending = self
            .protocol
            .read(cx)
            .set_group_picture(&self.chat, jpeg.clone(), cx);
        self.run_change(
            sending,
            "Could not change the picture: {error}",
            move |panel, (), cx| {
                panel.picture = jpeg.map(image);
                let chat = panel.chat.clone();
                panel
                    .pictures
                    .update(cx, |pictures, cx| pictures.refresh(&chat, cx));
            },
            cx,
        );
    }
}
