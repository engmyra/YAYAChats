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
    MemberChange, Who,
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
    /// People asking to join, waiting for an admin.
    pub(crate) requests: Vec<ChatId>,
    /// Leaving is being confirmed.
    pub(crate) confirm_leave: bool,
    /// The group's permissions are open in its profile.
    pub(crate) permissions: bool,
}

impl EventEmitter<MembersAddRequested> for ProfilePanel {}
impl EventEmitter<HistoryShareRequested> for ProfilePanel {}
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

    /// Asks the app to share the last `count` text messages with
    /// `member`, saying so while it runs.
    pub(crate) fn request_history_share(
        &mut self,
        member: ChatId,
        count: usize,
        cx: &mut Context<Self>,
    ) {
        self.admin.member_menu = None;
        self.admin.share_counts = None;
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
            Ok(HistoryShareResult::Shared(count)) => fill(
                cx.tr("Shared {count} recent messages with them."),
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
        self.reload_group(cx);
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
        self.admin.busy = true;
        self.admin.note = None;
        cx.spawn(async move |this, cx| {
            let result = change.await;
            let _ = this.update(cx, |panel, cx| {
                panel.admin.busy = false;
                match result {
                    Ok(value) => done(panel, value, cx),
                    Err(error) => {
                        tracing::warn!(%error, "could not change a group");
                        panel.admin.note =
                            Some(fill(cx.tr(failed), &[("error", &error.to_string())]).into());
                    }
                }
                panel.reload_group(cx);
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
        if people.is_empty() {
            return;
        }
        // In a group where new members need an admin's approval, a plain
        // member's additions wait for that approval instead of landing;
        // saying so beats blaming their privacy settings.
        let needs_approval = change == MemberChange::Add
            && self
                .group
                .as_ref()
                .is_some_and(|group| group.approval && !group.own_admin);
        let changing = self
            .protocol
            .read(cx)
            .change_group_members(&self.chat, change, people, cx);
        self.run_change(
            changing,
            "Could not change the group's members: {error}",
            move |panel, refused: Vec<ChatId>, cx| {
                if !refused.is_empty() {
                    let note = if needs_approval {
                        "{count} not added yet: an admin must approve them first"
                    } else {
                        "{count} could not be added or changed: their privacy settings may not allow it"
                    };
                    panel.admin.note = Some(
                        fill(cx.tr(note), &[("count", &refused.len().to_string())]).into(),
                    );
                }
            },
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
        let asking = self
            .protocol
            .read(cx)
            .group_invite_link(&self.chat, reset, cx);
        self.run_change(
            asking,
            "Could not get the invite link: {error}",
            |panel, link: String, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(link.clone()));
                panel.admin.invite = Some(link);
                panel.admin.note = Some(cx.tr("Link copied").into());
            },
            cx,
        );
    }

    pub(crate) fn answer_requests(
        &mut self,
        people: &[ChatId],
        approve: bool,
        cx: &mut Context<Self>,
    ) {
        self.admin
            .requests
            .retain(|request| !people.contains(request));
        let answering = self
            .protocol
            .read(cx)
            .answer_group_requests(&self.chat, people, approve, cx);
        self.run_change(
            answering,
            "Could not answer the request: {error}",
            |_, (), _| {},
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
