//! The groups this account shares with the person whose profile shows.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{Context, Div, Entity, FontWeight, Stateful, Task, div, px, rgb};
use natizap_protocol::whatsapp_rust::prelude::EventKind;
use natizap_protocol::{ChatId, GroupRoster, Protocol};
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{Tr as _, avatar, fill, separator};

use crate::panel::{ChatWanted, ProfilePanel};

/// Groups listed before "View all".
const FIRST_GROUPS: usize = 5;
const GROUP_PICTURE: f32 = 40.0;
/// How long to wait before asking again: groups change in bursts, and
/// each answer holds the members of all of them. Minutes, not
/// seconds: one refresh asks for every group's members, and a
/// burst of those beside an add-member is exactly the load that
/// can tip a session WhatsApp is already watching into unlinking
/// this device (fix325).
const REST: Duration = Duration::from_secs(300);

/// A group shared with someone.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Group {
    id: ChatId,
    name: String,
    size: usize,
}

/// Every group, by name, and which of them each person is in.
#[derive(Debug, Default)]
struct Index {
    groups: Vec<Group>,
    /// Places in `groups`, by each address of each person.
    of: HashMap<ChatId, Vec<usize>>,
}

impl Index {
    fn new(mut rosters: Vec<GroupRoster>) -> Self {
        rosters.sort_by_cached_key(|roster| roster.name.to_lowercase());
        let mut index = Self::default();
        for (place, roster) in rosters.into_iter().enumerate() {
            for member in roster.members {
                index.of.entry(member).or_default().push(place);
            }
            index.groups.push(Group {
                id: roster.id,
                name: roster.name,
                size: roster.size,
            });
        }
        index
    }

    /// The groups someone going by any of `addresses` is in, by name.
    fn shared_with(&self, addresses: &HashSet<ChatId>) -> Vec<&Group> {
        let mut places: Vec<usize> = addresses
            .iter()
            .filter_map(|address| self.of.get(address))
            .flatten()
            .copied()
            .collect();
        places.sort_unstable();
        places.dedup();
        places
            .into_iter()
            .filter_map(|place| self.groups.get(place))
            .collect()
    }
}

/// Who is in each of the account's groups: asked of WhatsApp when a
/// profile first needs it, and again once a group changed.
#[derive(Debug)]
pub struct GroupsInCommon {
    protocol: Entity<Protocol>,
    index: Arc<Index>,
    /// Something changed since `index` was asked for.
    stale: bool,
    /// Asking, or resting after having asked.
    busy: bool,
    _follow: Task<()>,
}

impl GroupsInCommon {
    /// Follows the groups of `protocol`'s account; nothing is asked until
    /// a profile shows.
    pub fn new(protocol: &Entity<Protocol>, cx: &mut Context<Self>) -> Self {
        let changes = protocol
            .read(cx)
            .subscribe(&[EventKind::GroupUpdate, EventKind::Connected]);
        let follow = cx.spawn(async move |this, cx| {
            while changes.recv().await.is_ok() {
                let marked = this.update(cx, |groups, cx| {
                    if !groups.stale {
                        groups.stale = true;
                        cx.notify();
                    }
                });
                if marked.is_err() {
                    break;
                }
            }
        });
        Self {
            protocol: protocol.clone(),
            index: Arc::default(),
            stale: true,
            busy: false,
            _follow: follow,
        }
    }

    /// Asks who is in the groups again, if any changed. One that fails is
    /// tried again by the next profile or connection.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.busy || !self.stale {
            return;
        }
        (self.busy, self.stale) = (true, false);
        let asking = self.protocol.read(cx).group_rosters(cx);
        cx.spawn(async move |this, cx| {
            let index = match asking.await {
                Ok(rosters) => {
                    cx.background_spawn(async move { Index::new(rosters) })
                        .await
                }
                Err(error) => {
                    // Back off on failure too: retrying at once on
                    // every profile notify is a burst of its own.
                    tracing::debug!(%error, "could not read who is in the groups");
                    cx.background_executor().timer(REST).await;
                    let _ =
                        this.update(cx, |groups, _| (groups.busy, groups.stale) = (false, true));
                    return;
                }
            };
            let shown = this.update(cx, |groups, cx| {
                groups.index = Arc::new(index);
                cx.notify();
            });
            if shown.is_err() {
                return;
            }
            cx.background_executor().timer(REST).await;
            let _ = this.update(cx, |groups, cx| {
                groups.busy = false;
                if groups.stale {
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

/// What a profile shows of the groups in common.
#[derive(Debug, Default)]
pub(crate) struct Shared {
    groups: Option<Entity<GroupsInCommon>>,
    /// Every address the person goes by.
    addresses: HashSet<ChatId>,
    /// Groups never listed, such as those behind the app lock.
    hidden: HashSet<ChatId>,
    /// Every group is listed, not only the first.
    all: bool,
}

impl ProfilePanel {
    /// Lists the `groups` the person, going by any of `addresses`, shares
    /// with this account, leaving out the `hidden` ones.
    pub fn list_groups_in_common(
        &mut self,
        groups: &Entity<GroupsInCommon>,
        addresses: HashSet<ChatId>,
        hidden: HashSet<ChatId>,
        cx: &mut Context<Self>,
    ) {
        // Every group is shared with yourself.
        if self.chat().is_group() || self.own {
            return;
        }
        cx.observe(groups, |_, groups, cx| {
            groups.update(cx, GroupsInCommon::refresh);
            cx.notify();
        })
        .detach();
        groups.update(cx, GroupsInCommon::refresh);
        self.shared = Shared {
            groups: Some(groups.clone()),
            addresses,
            hidden,
            all: false,
        };
    }

    /// The "groups in common" section, when there are any.
    pub(crate) fn groups_in_common(&self, cx: &mut Context<Self>) -> Option<Div> {
        let theme = *cx.theme();
        let index = Arc::clone(&self.shared.groups.as_ref()?.read(cx).index);
        let mut groups = index.shared_with(&self.shared.addresses);
        groups.retain(|group| !self.shared.hidden.contains(&group.id));
        let total = groups.len();
        if total == 0 {
            return None;
        }
        let shown = if self.shared.all {
            total
        } else {
            total.min(FIRST_GROUPS)
        };
        let heading = if total == 1 {
            cx.tr("1 group in common").to_owned()
        } else {
            fill(
                cx.tr("{count} groups in common"),
                &[("count", &total.to_string())],
            )
        };
        let rows: Vec<Stateful<Div>> = groups
            .into_iter()
            .take(shown)
            .enumerate()
            .map(|(place, group)| self.group_row(place, group, cx))
            .collect();
        Some(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().w_full().py_3().child(separator(theme)))
                .child(
                    div()
                        .pb_2()
                        .text_size(px(13.5))
                        .text_color(rgb(theme.muted))
                        .child(heading),
                )
                .children(rows)
                .when(shown < total, |list| {
                    list.child(
                        div()
                            .id("all-groups")
                            .px_2()
                            .py_2()
                            .rounded_lg()
                            .cursor_pointer()
                            .hover(|row| row.bg(rgb(theme.raised)))
                            .text_size(px(14.5))
                            .child(fill(
                                cx.tr("View all ({count} more)"),
                                &[("count", &(total - shown).to_string())],
                            ))
                            .on_click(cx.listener(|panel, _, _, cx| {
                                panel.shared.all = true;
                                cx.notify();
                            })),
                    )
                }),
        )
    }

    /// A group, which opens its chat.
    fn group_row(&self, place: usize, group: &Group, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = *cx.theme();
        let picture = self
            .pictures
            .update(cx, |pictures, cx| pictures.picture(&group.id, cx));
        let wanted = ChatWanted {
            chat: group.id.clone(),
            title: group.name.clone().into(),
        };
        div()
            .id(("group-in-common", place))
            .px_2()
            .py_1p5()
            .flex()
            .items_center()
            .gap_3()
            .rounded_lg()
            .cursor_pointer()
            .hover(|row| row.bg(rgb(theme.raised)))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(wanted.clone())))
            .child(avatar(
                group.id.as_str(),
                &group.name,
                picture,
                px(GROUP_PICTURE),
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_weight(FontWeight::NORMAL)
                    .child(
                        div()
                            .truncate()
                            .text_size(px(14.5))
                            .child(group.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(theme.muted))
                            .child(fill(
                                cx.tr("{count} members"),
                                &[("count", &group.size.to_string())],
                            )),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roster(id: &str, name: &str, members: &[&str]) -> GroupRoster {
        GroupRoster {
            id: ChatId::new(id),
            name: name.into(),
            size: members.len(),
            members: members.iter().map(|member| ChatId::new(member)).collect(),
            usernames: Vec::new(),
        }
    }

    #[test]
    fn lists_each_shared_group_once_by_name() {
        let index = Index::new(vec![
            roster("1@g.us", "Volei", &["5@lid", "5511@s.whatsapp.net"]),
            roster("2@g.us", "Trabalho", &["7@lid"]),
            roster("3@g.us", "família", &["5511@s.whatsapp.net", "7@lid"]),
        ]);
        let ana = HashSet::from([ChatId::new("5@lid"), ChatId::new("5511@s.whatsapp.net")]);
        let names: Vec<&str> = index
            .shared_with(&ana)
            .into_iter()
            .map(|group| group.name.as_str())
            .collect();
        assert_eq!(names, ["família", "Volei"]);
        let stranger = HashSet::from([ChatId::new("9@lid")]);
        assert_eq!(index.shared_with(&stranger), Vec::<&Group>::new());
    }
}
