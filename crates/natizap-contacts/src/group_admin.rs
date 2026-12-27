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
    /// After a refused add, adds and invite sends rest until
    /// this moment: refusal -> invite fetch -> DM chaining is
    /// the pattern that tips a watched session into unlinking.
    pub(crate) add_cooldown_until: Option<std::time::Instant>,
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
}

/// People whose privacy already refused a direct add to a group,
/// kept outside the profile panel and on disk beside the log
/// (`invite-only.txt`, one `group person refused-at zapfast` line
/// each; lines without the marker were recorded under the old
/// add shapes and are dropped on load, so each person gets
/// exactly one trial of the zapfast shape fix349 sends, and a
/// refusal of that shape is recorded with the marker and guards
/// again):
/// closing and reopening the profile, or restarting the app, must
/// not forget and send the same refused add to WhatsApp again —
/// repeated refusals are what got this device removed (fix340).
/// An entry rests 30 days, long enough to stop refusal chains,
/// short enough that a person who later opens their privacy can
/// be added directly again. Joining the group clears it at once.
pub(crate) mod invite_only {
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};

    use natizap_protocol::ChatId;

    const REST_SECS: i64 = 30 * 24 * 60 * 60;

    static KEPT: Mutex<Option<HashMap<(String, String), i64>>> = Mutex::new(None);

    /// Whether the missing-file warning below has been noted:
    /// once per run is evidence enough, every add is noise.
    static FILE_WARNED: AtomicBool = AtomicBool::new(false);

    fn now() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| i64::try_from(since.as_secs()).unwrap_or(0))
    }

    fn file() -> Option<PathBuf> {
        let path = natizap_ui::log_path()
            .as_deref()
            .and_then(std::path::Path::parent)
            .map(|dir| dir.join("invite-only.txt"));
        if path.is_none() && !FILE_WARNED.swap(true, Ordering::Relaxed) {
            // Without the file the guard is memory-only for this
            // run and a restart forgets it: say so once, or the
            // protection silently is not the one fix340 promised.
            natizap_ui::log_note(
                "invite-only guard: no data folder beside the log, guard is not persisted",
            );
        }
        path
    }

    fn load() -> HashMap<(String, String), i64> {
        let mut kept = HashMap::new();
        if let Some(text) = file().and_then(|path| std::fs::read_to_string(path).ok()) {
            for line in text.lines() {
                let mut parts = line.split_whitespace();
                if let (Some(group), Some(person), Some(at), Some(shape)) =
                    (parts.next(), parts.next(), parts.next(), parts.next())
                    && shape == "zapfast"
                    && let Ok(at) = at.parse::<i64>()
                    && now() - at < REST_SECS
                {
                    kept.insert((group.to_owned(), person.to_owned()), at);
                }
            }
        }
        kept
    }

    fn save(kept: &HashMap<(String, String), i64>) {
        if let Some(path) = file() {
            let mut lines: Vec<String> = kept
                .iter()
                .map(|((group, person), at)| format!("{group} {person} {at} zapfast"))
                .collect();
            lines.sort();
            let tmp = path.with_extension("txt.tmp");
            if std::fs::write(&tmp, lines.join("\n")).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
        }
    }

    fn with<R>(act: impl FnOnce(&mut HashMap<(String, String), i64>) -> R) -> R {
        let mut held = KEPT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let kept = held.get_or_insert_with(load);
        act(kept)
    }

    pub(crate) fn contains(group: &ChatId, person: &ChatId) -> bool {
        with(|kept| {
            kept.get(&(group.as_str().to_owned(), person.as_str().to_owned()))
                .is_some_and(|at| now() - at < REST_SECS)
        })
    }

    pub(crate) fn add(group: &ChatId, person: &ChatId) {
        with(|kept| {
            kept.insert(
                (group.as_str().to_owned(), person.as_str().to_owned()),
                now(),
            );
            save(kept);
        });
    }

    pub(crate) fn remove(group: &ChatId, person: &ChatId) {
        with(|kept| {
            if kept
                .remove(&(group.as_str().to_owned(), person.as_str().to_owned()))
                .is_some()
            {
                save(kept);
            }
        });
    }
}

impl EventEmitter<MembersAddRequested> for ProfilePanel {}
impl EventEmitter<HistoryShareRequested> for ProfilePanel {}
impl EventEmitter<InviteLinkSendRequested> for ProfilePanel {}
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

    /// Minutes of add cooldown left, where one stands.
    pub(crate) fn add_cooldown_minutes(&self) -> Option<u64> {
        let until = self.admin.add_cooldown_until?;
        let left = until.checked_duration_since(std::time::Instant::now())?;
        Some((left.as_secs() / 60).max(1))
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
        // Dedupe, and for an add drop anyone already in the
        // group: duplicate or already-member participants are
        // needless signal in the one question WhatsApp watches.
        // Someone who joined through the invite link is in the
        // group now, so their invite-only guard is spent (fix339).
        let mut deduped: Vec<ChatId> = Vec::new();
        for person in people {
            let already = change == MemberChange::Add
                && self.group.as_ref().is_some_and(|group| {
                    group.members.iter().any(|member| {
                        &member.address == person || member.phone.as_ref() == Some(person)
                    })
                });
            if already {
                invite_only::remove(&self.chat, person);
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
        // Privacy refused a direct add for someone here already: the
        // invite is the only way in, and a second add is one more
        // refusal on a session that is watched for them. Checked
        // against the kept invite-only guard, not `invite_for`, because sending the
        // link empties the latter (fix339).
        if change == MemberChange::Add
            && deduped
                .iter()
                .any(|person| invite_only::contains(&self.chat, person))
        {
            // The refusal never reaches WhatsApp, so no answered
            // line follows: this is the log's only trace that
            // the guard, not a dead button, stopped the add.
            natizap_ui::log_note("add refused locally: privacy already refused");
            self.admin.note = Some(
                cx.tr(
                    "Their privacy does not allow a direct add. Send them the invite link below.",
                )
                .into(),
            );
            cx.notify();
            return;
        }
        // The cooldown rests adds in general, checked after the
        // already-in-group and invite-only answers above so those
        // plainer truths are what the note says (fix339).
        if change == MemberChange::Add
            && let Some(minutes) = self.add_cooldown_minutes()
        {
            self.admin.note = Some(
                fill(
                    cx.tr("Adding is resting after a refused add. Wait {minutes} minutes, or add from the phone."),
                    &[("minutes", &minutes.to_string())],
                )
                .into(),
            );
            cx.notify();
            return;
        }
        // One person per add until a controlled test passes:
        // multi-person adds in one IQ are needless signal while
        // adds are provoking server unlinks.
        let capped = if change == MemberChange::Add && deduped.len() > 1 {
            deduped.len() - 1
        } else {
            0
        };
        let deduped: Vec<ChatId> = if capped > 0 {
            deduped.into_iter().take(1).collect()
        } else {
            deduped
        };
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
        // Pre-send line (fix350, Instinct's 349): if WhatsApp
        // cuts the session before answering, the log still
        // proves a stanza was on its way and in which shape.
        // An add always goes as canonical PN (fix349).
        natizap_ui::log_note(&format!(
            "group member change sending change={change:?} asked={added} namespace={} capped={capped}",
            if change == MemberChange::Add
                || !added_people
                    .iter()
                    .any(|person| person.as_str().ends_with("@lid"))
            {
                "pn"
            } else {
                "lid"
            }
        ));
        let changing = self
            .protocol
            .read(cx)
            .change_group_members(&self.chat, change, people, cx);
        {
            // Which namespace the roster stands in vs the one
            // being added: a PN-only participant into a
            // LID-addressed group is the mismatch WA Web never
            // sends, and the log must prove it either way.
            let (mut lid, mut pn) = (0usize, 0usize);
            if let Some(group) = &self.group {
                for member in &group.members {
                    if member.address.as_str().ends_with("@lid") {
                        lid += 1;
                    } else {
                        pn += 1;
                    }
                }
            }
            let asked_lid = added_people
                .iter()
                .filter(|person| person.as_str().ends_with("@lid"))
                .count();
            natizap_ui::log_note(&format!(
                "group member change asked change={change:?} count={added} roster_lid={lid} roster_pn={pn} asked_lid={asked_lid}"
            ));
        }
        self.run_change_reload(
            changing,
            "Could not change the group's members: {error}",
            move |panel, (refused, detail): (Vec<ChatId>, String), cx| {
                natizap_ui::log_note(&format!(
                    "group member change answered asked={added} refused={} {detail}",
                    refused.len()
                ));
                // An add WhatsApp never received, because the
                // person's phone number is not disclosed for
                // their LID, is not a privacy refusal: there is
                // no invite to fall back to, and resting adds
                // would only hide the real reason. Say what to
                // do instead (fix349).
                if change == MemberChange::Add
                    && detail.contains("unresolved=")
                    && !detail.contains("unresolved=0")
                {
                    panel.admin.note = Some(
                        cx.tr(
                            "Not added: WhatsApp has not disclosed this contact's phone number yet. Add them once from the phone, then this works here.",
                        )
                        .into(),
                    );
                    return;
                }
                if change == MemberChange::Add && !refused.is_empty() {
                    panel.admin.add_cooldown_until = Some(
                        std::time::Instant::now()
                            + std::time::Duration::from_secs(600),
                    );
                    natizap_ui::log_note(
                        "add cooldown started after refused add (600s)",
                    );
                }
                if change == MemberChange::Add && refused.len() < added {
                    // Anyone who did get in no longer needs the
                    // invite route, so the next add for them is
                    // asked as usual (fix339).
                    for person in &added_people {
                        if !refused.contains(person) {
                            invite_only::remove(&panel.chat, person);
                        }
                    }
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
                            .filter(|person| !refused.contains(person))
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
                if capped > 0 && refused.is_empty() {
                    // Held back by the one-person cap, not refused
                    // by WhatsApp and not undisclosed (fix350).
                    let held = fill(
                        cx.tr(
                            "One person per add for now: {count} more were not sent. Add them one at a time.",
                        ),
                        &[("count", &capped.to_string())],
                    );
                    panel.admin.note = Some(match panel.admin.note.take() {
                        Some(note) => format!("{note} {held}").into(),
                        None => held.into(),
                    });
                }
                if !refused.is_empty() {
                    if change == MemberChange::Add && !needs_approval {
                        // Privacy refused a direct add: they are
                        // NOT in the group and received nothing.
                        // Fall back to the invite link, copied, so
                        // it can be sent to them to join by tapping
                        // it; recent messages can be shared only
                        // after they have joined.
                        panel.invite_link_for_refused(refused.clone(), cx);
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
        let asking = self
            .protocol
            .read(cx)
            .group_invite_link(&self.chat, reset, cx);
        self.run_change_reload(
            asking,
            "Could not get the invite link: {error}",
            |panel, link: String, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(link.clone()));
                panel.admin.invite = Some(link);
                panel.admin.note = Some(cx.tr("Link copied").into());
            },
            false,
            cx,
        );
    }

    /// The invite link as the fallback for people privacy would
    /// not let be added directly: fetched and copied, with the
    /// note saying they are not in the group yet and must join
    /// through the link before anything can be shared with them.
    fn invite_link_for_refused(&mut self, people: Vec<ChatId>, cx: &mut Context<Self>) {
        // No automatic invite-link fetch on refusal: the buttons
        // beside the note fetch it only when pressed. A burst of
        // group questions right after a refused add is exactly
        // the pattern that can tip a watched session into
        // unlinking this device (fix325).
        let count = people.len();
        for person in &people {
            invite_only::add(&self.chat, person);
        }
        self.admin.invite_for = people;
        self.admin.note = Some(
            fill(
                cx.tr(
                    "{count} could not be added: their privacy settings do not allow being added. They are not in the group and received nothing. Send them the invite link below, and share recent messages only after they join.",
                ),
                &[("count", &count.to_string())],
            )
            .into(),
        );
        cx.notify();
    }

    /// Sends the invite link by direct message to everyone
    /// privacy would not let be added, as the button beside the
    /// refusal asks: they receive the link and join by tapping
    /// it. The note says who it reached and who it did not.
    pub(crate) fn send_invite_link(&mut self, cx: &mut Context<Self>) {
        // The invite is the way in when privacy refuses a direct add, not
        // a repeat of the refused action: resting it after the refusal
        // only pushed the link back to the phone for ten minutes. The
        // cooldown still holds for adds themselves (fix336).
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
                "The invite link could not be sent. Copy it from Invite via link and send it to them yourself.",
            )
            .into()
        } else {
            fill(
                cx.tr(
                    "Invite link sent to {sent}; {failed} could not be reached. Copy it from Invite via link for them.",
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
            cx.notify();
        } else {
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
