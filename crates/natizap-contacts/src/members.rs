//! A group's profile: its members, who runs it, and where it came from.

use std::cmp::Ordering;
use std::collections::HashMap;

use chrono::{Local, TimeZone as _};
use gpui::prelude::*;
use gpui::{
    App, Context, Div, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, SharedString,
    Stateful, div, px, rgb, svg,
};
use natizap_protocol::{ChatId, GroupInfo, Member, PersonName, Role};
use natizap_ui::theme::{ActiveTheme as _, Theme};
use natizap_ui::{BadgeTone, Icon, Tooltip, Tr as _, avatar, badge, fill, separator};

use crate::panel::ProfilePanel;

/// The user picked someone in a group to see their profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonOpened {
    /// Their address.
    pub chat: ChatId,
    /// The address their small picture is kept under.
    pub seen_as: ChatId,
    /// Their name as listed.
    pub title: SharedString,
}

/// Members listed before "View all".
const FIRST_MEMBERS: usize = 10;
/// Matches drawn before "View all" while searching, so typing in a
/// large group never draws its whole roster.
const FIRST_MATCHES: usize = 50;
const MEMBER_PICTURE: f32 = 40.0;

/// How a member is listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Listed {
    pub(crate) address: ChatId,
    /// Where their profile is asked for: their phone-number address when
    /// known, as a LID tells less.
    pub(crate) profile: ChatId,
    /// Their saved name, "~ chosen", "You", or their number.
    pub(crate) name: String,
    /// Their number, beside a name that is not saved.
    pub(crate) phone: Option<String>,
    /// Their number as `+` and digits with country code, when the
    /// group shares it: kept for every member, saved or not, unlike
    /// `phone`, which the list only shows beside an unsaved name.
    pub(crate) number: Option<String>,
    /// Their name is saved in the address book.
    pub(crate) saved: bool,
    pub(crate) role: Role,
    pub(crate) own: bool,
    /// Everything the member search matches, lowercased: saved,
    /// business and chosen names, `@username`, the number as shown
    /// and as bare digits, and the role's words.
    pub(crate) search: String,
}

/// `members` as the phone lists them: this account first, then admins,
/// then names saved in the address book, then the rest, each by name.
pub(crate) fn listed(
    members: &[Member],
    names: &HashMap<ChatId, PersonName>,
    is_own: impl Fn(&ChatId) -> bool,
) -> Vec<Listed> {
    let mut listed: Vec<(bool, Listed)> = members
        .iter()
        .map(|member| {
            let own = is_own(&member.address) || member.phone.as_ref().is_some_and(&is_own);
            let mut known =
                PersonName::among(names, std::iter::once(&member.address).chain(&member.phone));
            if known.username.is_none() {
                known.username.clone_from(&member.username);
            }
            let phone = member
                .phone
                .as_ref()
                .or(Some(&member.address))
                .and_then(ChatId::phone_number);
            let saved = known.saved;
            let beside = match (&known.username, &phone) {
                (Some(username), Some(phone)) => Some(format!("@{username} · {phone}")),
                (Some(username), None) => Some(format!("@{username}")),
                (None, phone) => phone.clone(),
            };
            let (name, phone) = if own {
                ("You".to_owned(), None)
            } else if let Some(saved) = &saved {
                (saved.clone(), None)
            } else if let Some(business) = known.business.as_ref() {
                (business.clone(), beside.clone())
            } else if let Some(chosen) = known.chosen.as_ref() {
                (format!("~ {chosen}"), beside.clone())
            } else if let Some(username) = known.username.as_ref() {
                (format!("@{username}"), phone.clone())
            } else {
                (
                    phone
                        .clone()
                        .unwrap_or_else(|| "Unknown contact".to_owned()),
                    None,
                )
            };
            let number = member
                .phone
                .as_ref()
                .or(Some(&member.address))
                .and_then(|address| {
                    let user = address.as_str().strip_suffix("@s.whatsapp.net")?;
                    user.chars()
                        .all(|c| c.is_ascii_digit())
                        .then(|| format!("+{user}"))
                });
            let mut search = vec![name.clone()];
            for part in [
                saved.clone(),
                known.business.clone(),
                known.chosen.clone(),
                known.chosen.as_ref().map(|chosen| format!("~ {chosen}")),
                known.username.clone(),
                known
                    .username
                    .as_ref()
                    .map(|username| format!("@{username}")),
                phone.clone(),
                number.clone(),
                beside.clone(),
            ]
            .into_iter()
            .flatten()
            {
                search.push(part);
            }
            if let Some(number) = &number {
                search.push(number.chars().filter(char::is_ascii_digit).collect());
            }
            match member.role {
                Role::Owner => search.push("admin owner group admin".to_owned()),
                Role::Admin => search.push("admin group admin".to_owned()),
                Role::Member => {}
            }
            if own {
                search.push("you".to_owned());
            }
            let entry = Listed {
                address: member.address.clone(),
                profile: member
                    .phone
                    .clone()
                    .unwrap_or_else(|| member.address.clone()),
                name,
                phone,
                number,
                saved: saved.is_some(),
                role: member.role,
                own,
                search: search.join(" ").to_lowercase(),
            };
            (saved.is_some(), entry)
        })
        .collect();
    listed.sort_by(|(a_saved, a), (b_saved, b)| {
        let admin = |listed: &Listed| listed.role != Role::Member;
        b.own
            .cmp(&a.own)
            .then(admin(b).cmp(&admin(a)))
            .then(b_saved.cmp(a_saved))
            .then_with(|| compare_names(&a.name, &b.name))
    });
    listed.into_iter().map(|(_, entry)| entry).collect()
}

fn compare_names(a: &str, b: &str) -> Ordering {
    a.trim_start_matches("~ ")
        .to_lowercase()
        .cmp(&b.trim_start_matches("~ ").to_lowercase())
}

/// Whether `member` matches every word of `query` (already
/// lowercased): a word of digits also matches the number however
/// it is spaced or dashed, so `91111-1111` finds `+55 11 91111-1111`.
fn matches(member: &Listed, words: &[&str]) -> bool {
    words.iter().all(|word| {
        if member.search.contains(word) {
            return true;
        }
        let digits: String = word.chars().filter(char::is_ascii_digit).collect();
        !digits.is_empty() && member.search.contains(&digits)
    })
}

impl ProfilePanel {
    /// The group's member count heading, its members and how it began.
    pub(crate) fn members(&self, group: &GroupInfo, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        let listed = listed(&group.members, &self.names, |address| {
            self.protocol.read(cx).is_own(address)
        });
        let total = listed.len();
        let query = self.member_search.read(cx).text().trim().to_lowercase();
        let searching = !query.is_empty();
        let words: Vec<&str> = query.split_whitespace().collect();
        let found: Vec<&Listed> = listed
            .iter()
            .filter(|member| !searching || matches(member, &words))
            .collect();
        let matched = found.len();
        let shown = if self.all_members {
            matched
        } else if searching {
            matched.min(FIRST_MATCHES)
        } else {
            matched.min(FIRST_MEMBERS)
        };
        // Enter in the search field opens the first match that is
        // not this account, as pressing its row would.
        let first = found
            .iter()
            .take(shown)
            .find(|member| !member.own)
            .map(|member| PersonOpened {
                chat: member.profile.clone(),
                seen_as: member.address.clone(),
                title: member.name.trim_start_matches("~ ").to_owned().into(),
            });
        // The menu on a member: running the group for an admin, and
        // sharing recent messages where the group's rule allows.
        // Every member gets the menu: sharing recent messages is
        // in it, disabled with its reason where the rule forbids
        // it, instead of the whole menu vanishing.
        let menu = self.is_member(cx);
        let rows: Vec<Stateful<Div>> = found
            .iter()
            .copied()
            .take(shown)
            .enumerate()
            .map(|(index, member)| {
                let picture = self
                    .pictures
                    .update(cx, |pictures, cx| pictures.picture(&member.address, cx));
                let row = member_row(member, picture, theme, cx).id(("member", index));
                if member.own {
                    return row;
                }
                let opened = PersonOpened {
                    chat: member.profile.clone(),
                    seen_as: member.address.clone(),
                    title: member.name.trim_start_matches("~ ").to_owned().into(),
                };
                let row = row
                    .cursor_pointer()
                    .hover(|row| row.bg(rgb(theme.raised)))
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(opened.clone())));
                if menu {
                    Self::member_controls(row, member, index, theme, cx)
                } else {
                    row
                }
            })
            .collect();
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
                    .child(if searching {
                        fill(
                            cx.tr("{count} of {total} members"),
                            &[
                                ("count", &matched.to_string()),
                                ("total", &total.to_string()),
                            ],
                        )
                    } else {
                        fill(cx.tr("{count} members"), &[("count", &total.to_string())])
                    }),
            )
            .child(self.member_search_field(searching, first, theme, cx))
            .when(searching && matched == 0, |list| {
                list.child(
                    div()
                        .px_2()
                        .py_2()
                        .text_size(px(13.5))
                        .text_color(rgb(theme.muted))
                        .child(cx.tr("No members match")),
                )
            })
            .children(rows)
            .when(shown < matched, |list| {
                list.child(
                    div()
                        .id("all-members")
                        .px_2()
                        .py_2()
                        .rounded_lg()
                        .cursor_pointer()
                        .hover(|row| row.bg(rgb(theme.raised)))
                        .text_size(px(14.5))
                        .child(fill(
                            cx.tr("View all ({count} more)"),
                            &[("count", &(matched - shown).to_string())],
                        ))
                        .on_click(cx.listener(|panel, _, _, cx| {
                            panel.all_members = true;
                            cx.notify();
                        })),
                )
            })
            .children(origin(group, &self.names, cx).map(|origin| {
                div()
                    .pt_4()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(origin)
            }))
    }
}

impl ProfilePanel {
    /// The rounded search field under the member count: typing
    /// filters the list at once, the cross or Escape clears it,
    /// and Enter opens the first match.
    fn member_search_field(
        &self,
        searching: bool,
        first: Option<PersonOpened>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .pb_2()
            .on_key_down(cx.listener(move |panel, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "escape" if searching => {
                        panel
                            .member_search
                            .update(cx, |input, cx| input.clear(window, cx));
                        cx.stop_propagation();
                    }
                    "enter" => {
                        if let Some(opened) = &first {
                            cx.emit(opened.clone());
                            cx.stop_propagation();
                        }
                    }
                    _ => {}
                }
            }))
            .child(
                div()
                    .px_3()
                    .h(px(36.0))
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded_full()
                    .bg(rgb(theme.raised))
                    .text_size(px(14.0))
                    .child(
                        svg()
                            .path(Icon::Search.path())
                            .size(px(15.0))
                            .flex_none()
                            .text_color(rgb(theme.muted)),
                    )
                    .child(div().flex_1().min_w_0().child(self.member_search.clone()))
                    .when(searching, |field| {
                        field.child(
                            div()
                                .id("member-search-clear")
                                .flex_none()
                                .size(px(20.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .cursor_pointer()
                                .hover(|clear| clear.bg(rgb(theme.line)))
                                .tooltip(Tooltip::text(cx.tr("Clear search").to_owned()))
                                .on_click(cx.listener(|panel, _, window, cx| {
                                    panel
                                        .member_search
                                        .update(cx, |input, cx| input.clear(window, cx));
                                    cx.notify();
                                }))
                                .child(
                                    svg()
                                        .path(Icon::Close.path())
                                        .size(px(12.0))
                                        .text_color(rgb(theme.muted)),
                                ),
                        )
                    }),
            )
    }

    /// `row` with the menu for `member`: a right click, or the
    /// button at its end.
    fn member_controls(
        row: Stateful<Div>,
        member: &Listed,
        index: usize,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        // Each member's menu opens from a right click or the
        // button at the row's end.
        let (address, ranked) = (member.address.clone(), member.role != Role::Member);
        let pressed = address.clone();
        row.on_mouse_down(
            MouseButton::Right,
            cx.listener(move |panel, event: &MouseDownEvent, _, cx| {
                panel.open_member_menu(address.clone(), ranked, event.position, cx);
            }),
        )
        .child(
            div()
                .id(("member-more", index))
                .p_1()
                .rounded_md()
                .hover(|button| button.bg(rgb(theme.line)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |panel, event: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        panel.open_member_menu(pressed.clone(), ranked, event.position, cx);
                    }),
                )
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    svg()
                        .path(Icon::More.path())
                        .size(px(16.0))
                        .text_color(rgb(theme.muted)),
                ),
        )
    }
}

fn member_row(member: &Listed, picture: Option<std::path::PathBuf>, theme: Theme, cx: &App) -> Div {
    div()
        .px_2()
        .py_1p5()
        .flex()
        .items_center()
        .gap_3()
        .rounded_lg()
        .child(avatar(
            member.address.as_str(),
            member.name.trim_start_matches("~ "),
            picture,
            px(MEMBER_PICTURE),
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(14.5))
                .text_color(rgb(theme.text))
                .child(if member.own {
                    cx.tr("You").to_owned()
                } else {
                    member.name.clone()
                }),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .items_end()
                .gap_0p5()
                .when(member.role != Role::Member, |side| {
                    side.child(badge(
                        SharedString::from(cx.tr("Group admin")),
                        BadgeTone::Muted,
                        theme,
                    ))
                })
                .children(member.phone.clone().map(|phone| {
                    div()
                        .text_size(px(12.0))
                        .text_color(rgb(theme.muted))
                        .child(phone)
                })),
        )
        .font_weight(FontWeight::NORMAL)
}

/// "Created by Ana on 05/02/2025 at 06:27", as far as the group says.
fn origin(group: &GroupInfo, names: &HashMap<ChatId, PersonName>, cx: &App) -> Option<String> {
    let created = group
        .created_at
        .and_then(|seconds| Local.timestamp_opt(seconds, 0).single())
        .map(|at| {
            (
                at.format("%d/%m/%Y").to_string(),
                at.format("%H:%M").to_string(),
            )
        });
    let creator = group.creator.as_ref().map(|creator| {
        let known = names.get(creator);
        known
            .and_then(|known| known.saved.clone())
            .or_else(|| known.and_then(|known| known.business.clone()))
            .or_else(|| {
                known.and_then(|known| known.chosen.as_ref().map(|name| format!("~ {name}")))
            })
            .or_else(|| creator.phone_number())
            .unwrap_or_else(|| "Unknown contact".to_owned())
    });
    match (creator, created) {
        (Some(creator), Some((date, time))) => Some(fill(
            cx.tr("Created by {creator} on {date} at {time}"),
            &[("creator", &creator), ("date", &date), ("time", &time)],
        )),
        (Some(creator), None) => Some(fill(
            cx.tr("Created by {creator}"),
            &[("creator", &creator)],
        )),
        (None, Some((date, time))) => Some(fill(
            cx.tr("Created on {date} at {time}"),
            &[("date", &date), ("time", &time)],
        )),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(address: &str, phone: Option<&str>, role: Role) -> Member {
        Member {
            address: ChatId::new(address),
            phone: phone.map(ChatId::new),
            username: None,
            role,
        }
    }

    #[test]
    fn lists_you_then_admins_then_saved_names() {
        let members = [
            member("1@lid", Some("5511911111111@s.whatsapp.net"), Role::Member),
            member("2@lid", Some("5511922222222@s.whatsapp.net"), Role::Member),
            member("3@lid", None, Role::Admin),
            member("4@lid", None, Role::Member),
        ];
        let names = HashMap::from([
            (
                ChatId::new("5511922222222@s.whatsapp.net"),
                PersonName {
                    saved: Some("Bia".into()),
                    chosen: None,
                    business: None,
                    username: None,
                },
            ),
            (
                ChatId::new("1@lid"),
                PersonName {
                    saved: None,
                    chosen: Some("Caio".into()),
                    business: None,
                    username: None,
                },
            ),
        ]);
        let listed = listed(&members, &names, |address| address.as_str() == "4@lid");
        let shown: Vec<(&str, Option<&str>)> = listed
            .iter()
            .map(|member| (member.name.as_str(), member.phone.as_deref()))
            .collect();
        assert_eq!(
            shown,
            [
                ("You", None),
                ("Unknown contact", None),
                ("Bia", None),
                ("~ Caio", Some("+55 11 91111-1111")),
            ]
        );
        // Plan B: a member whose number is undisclosed but whose
        // roster entry carries a username lists as `@username`,
        // never "Unknown contact" or the raw LID.
        let mut hidden = member("9@lid", None, Role::Member);
        hidden.username = Some("hidden.one".into());
        let hidden_listed = super::listed(&[hidden], &HashMap::new(), |_| false);
        assert_eq!(hidden_listed[0].name, "@hidden.one");
        assert_eq!(hidden_listed[0].phone, None);
        // The search matches every name a member goes by, the
        // number however it is typed, and the admin role.
        let find = |query: &str| {
            let words: Vec<&str> = query.split_whitespace().collect();
            listed
                .iter()
                .filter(|member| matches(member, &words))
                .map(|member| member.name.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(find("bia"), ["Bia"]);
        assert_eq!(find("caio"), ["~ Caio"]);
        assert_eq!(find("~ caio"), ["~ Caio"]);
        assert_eq!(find("91111-1111"), ["~ Caio"]);
        assert_eq!(find("+5511922222222"), ["Bia"]);
        assert_eq!(find("admin"), ["Unknown contact"]);
        assert_eq!(find("you"), ["You"]);
        assert!(find("nobody").is_empty());
        // The number itself is kept for saved contacts too, as
        // `+` and digits, for the group tools' export.
        let numbers: Vec<(Option<&str>, bool)> = listed
            .iter()
            .map(|member| (member.number.as_deref(), member.saved))
            .collect();
        assert_eq!(
            numbers,
            [
                (None, false),
                (None, false),
                (Some("+5511922222222"), true),
                (Some("+5511911111111"), false),
            ]
        );
    }
}
