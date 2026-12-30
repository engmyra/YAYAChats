//! How running a group looks in its profile: the rows an admin or member
//! may use, the line being written, and the menus and question over them.

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Div, KeyDownEvent, MouseButton, MouseDownEvent, Window, div, px, rgb,
    svg,
};
use natizap_protocol::{ChatId, GroupRule, MemberChange, Who};
use natizap_ui::theme::{ActiveTheme as _, Theme};
use natizap_ui::{
    AlertDialog, Button, ButtonSize, ButtonVariant, Icon, Menu, Switch, Tr as _, fill, separator,
};

use super::{GroupField, MemberMenu, MembersAddRequested};
use crate::panel::ProfilePanel;
use crate::sections::row;

impl ProfilePanel {
    /// What this account may do to the group: write its lines, change its
    /// picture, add people, share its link, set its rules, answer those
    /// asking to join, and leave. `None` until the group is read.
    pub(crate) fn group_admin(&self, cx: &mut Context<Self>) -> Option<Div> {
        let group = self.group.clone()?;
        let theme = *cx.theme();
        let mut section = div()
            .w_full()
            .flex()
            .flex_col()
            .when(self.admin.busy, |section| section.opacity(0.6))
            .child(div().w_full().py_2().child(separator(theme)))
            .children(self.editing_line(cx));
        if self.can_edit(cx) {
            section = section.children(edit_rows(theme, cx));
        }
        if group.own_admin || self.is_member(cx) {
            section = section.children(self.joining_rows(
                can_add_members(group.own_admin, group.add_members),
                theme,
                cx,
            ));
        }
        if self.is_member(cx) {
            // Always shown to a member, allowed or not: after
            // adding someone this is where the eye lands, and a
            // hidden choice reads as a missing feature.
            section = section.child(
                clickable(
                    row(Icon::Forward, cx.tr("Share recent messages"), theme),
                    "share-recent",
                    theme,
                )
                .on_click(cx.listener(|panel, _, _, cx| panel.explain_share_history(cx))),
            );
        }
        for person in self.admin.share_offer.clone() {
            // Right after adding, like the phone: send them the
            // recent messages, choosing how many, or not at all.
            let name = self
                .names
                .get(&person)
                .and_then(|name| {
                    name.saved
                        .clone()
                        .or_else(|| name.business.clone())
                        .or_else(|| name.chosen.clone())
                })
                .unwrap_or_else(|| {
                    person
                        .phone_number()
                        .unwrap_or_else(|| person.as_str().to_owned())
                });
            let mut offer = div()
                .w_full()
                .px_2()
                .py_2()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_size(px(13.5))
                        .text_color(rgb(theme.text))
                        .child(fill(
                            cx.tr("Send recent messages to {name}?"),
                            &[("name", &name)],
                        )),
                )
                .child(div().flex().flex_wrap().gap_2().children(
                    [25_usize, 50, 100].into_iter().map(|count| {
                        let person = person.clone();
                        Button::new(gpui::SharedString::from(format!(
                            "share-offer-{count}-{}",
                            person.as_str()
                        )))
                        .label(fill(
                            cx.tr("Last {count} messages"),
                            &[("count", &count.to_string())],
                        ))
                        .variant(ButtonVariant::Secondary)
                        .on_click(cx.listener(move |panel, _, _, cx| {
                            panel.request_history_share(person.clone(), count, cx);
                        }))
                    }),
                ));
            let person = person.clone();
            offer = offer.child(
                Button::new(gpui::SharedString::from(format!(
                    "share-offer-no-{}",
                    person.as_str()
                )))
                .label(cx.tr("Not now"))
                .variant(ButtonVariant::Ghost)
                .on_click(cx.listener(move |panel, _, _, cx| {
                    panel.admin.share_offer.retain(|offered| offered != &person);
                    cx.notify();
                })),
            );
            section = section.child(offer);
        }
        if !self.admin.invite_for.is_empty() {
            // Privacy refused the direct add: offer the invite
            // link instead, sent to them by direct message on
            // this press, or copied to send by hand.
            section = section.child(
                div()
                    .w_full()
                    .px_2()
                    .py_2()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new("send-invite-link")
                            .label(cx.tr("Send invite link to them"))
                            .variant(ButtonVariant::Primary)
                            .on_click(cx.listener(|panel, _, _, cx| {
                                panel.send_invite_link(cx);
                            })),
                    )
                    .child(
                        Button::new("copy-invite-link")
                            .label(cx.tr("Copy invite link"))
                            .variant(ButtonVariant::Secondary)
                            .on_click(cx.listener(|panel, _, _, cx| {
                                panel.copy_invite_link(cx);
                            })),
                    ),
            );
        }
        if group.own_admin {
            section = section.children(self.requests(theme, cx));
        }
        if self.is_member(cx) {
            section = section.child(self.permissions(theme, cx)).child(
                clickable(
                    row(Icon::Leave, cx.tr("Leave group"), theme),
                    "leave-group",
                    theme,
                )
                .text_color(rgb(theme.alert))
                .on_click(cx.listener(|panel, _, _, cx| {
                    panel.admin.confirm_leave = true;
                    cx.notify();
                })),
            );
        }
        Some(section.children(self.admin.note.clone().map(|note| {
            div()
                .w_full()
                .px_2()
                .pt_2()
                .text_size(px(12.5))
                .text_color(rgb(theme.muted))
                .child(note)
        })))
    }

    /// The collapsed Group link drop list, directly under the group
    /// name and member count, before Description: every link option
    /// inside it, nothing loose. Collapsed until pressed.
    pub(crate) fn group_link_section(&self, cx: &mut Context<Self>) -> Option<Div> {
        let group = self.group.clone()?;
        if !group.own_admin && !self.is_member(cx) {
            return None;
        }
        let theme = *cx.theme();
        let can_invite = can_share_invite(group.own_admin, group.share_invite);
        let open = self.admin.link_open;
        let mut section = div().w_full().flex().flex_col().child(
            clickable(
                row(Icon::Link, cx.tr("Group link"), theme).child(
                    div().flex_none().text_color(rgb(theme.muted)).child(
                        svg()
                            .path(if open {
                                Icon::ChevronUp.path()
                            } else {
                                Icon::ChevronDown.path()
                            })
                            .size(px(16.0)),
                    ),
                ),
                "group-link",
                theme,
            )
            .on_click(cx.listener(move |panel, _, _, cx| {
                panel.toggle_group_link(can_invite, cx);
            })),
        );
        if !open {
            return Some(section);
        }
        // Inside the drop list, indented under its title.
        let mut inside = div().w_full().flex().flex_col().pl(px(20.0));
        // The result of Copy/Share/Forward where it was pressed
        // (fix455), not only at the profile's foot.
        if let Some(note) = self.admin.link_note.clone() {
            inside = inside.child(
                div()
                    .w_full()
                    .px_2()
                    .py_2()
                    .text_size(px(13.0))
                    .text_color(rgb(theme.muted))
                    .child(note),
            );
        } else if let Some(note) = self.admin.note.clone() {
            // A fetch failure lands in the admin note; show it
            // here too while the drop list is open.
            inside = inside.child(
                div()
                    .w_full()
                    .px_2()
                    .py_2()
                    .text_size(px(13.0))
                    .text_color(rgb(theme.muted))
                    .child(note),
            );
        }
        if !can_invite {
            inside = inside.child(note_line(
                cx.tr("Only admins have access to this link here."),
                theme,
            ));
        } else if let Some(link) = self.admin.invite.clone() {
            inside = inside.child(
                div()
                    .w_full()
                    .px_2()
                    .py_2()
                    .text_size(px(13.0))
                    .text_color(rgb(theme.link))
                    .child(link.clone()),
            );
            inside = inside
                .child(link_row(
                    Icon::Copy,
                    "Copy link",
                    "group-link-copy",
                    theme,
                    cx,
                    |panel, cx| panel.copy_group_link(cx),
                ))
                .child(link_row(
                    Icon::Forward,
                    "Forward link via WhatsApp",
                    "group-link-forward",
                    theme,
                    cx,
                    |panel, cx| panel.forward_group_link(cx),
                ))
                .child(link_row(
                    Icon::Link,
                    "Share link",
                    "group-link-share",
                    theme,
                    cx,
                    |panel, cx| panel.share_group_link(cx),
                ))
                .child(link_row(
                    Icon::Camera,
                    "QR code",
                    "group-link-qr",
                    theme,
                    cx,
                    |panel, cx| {
                        panel.admin.show_link_qr = !panel.admin.show_link_qr;
                        natizap_ui::log_note(&format!(
                            "group link qr shown={}",
                            panel.admin.show_link_qr
                        ));
                        cx.notify();
                    },
                ));
            if self.admin.show_link_qr {
                inside = inside.child(qr_block(&link, theme, cx));
            }
            if group.own_admin {
                inside = inside.child(
                    clickable(
                        row(Icon::Block, cx.tr("Reset link"), theme),
                        "group-link-reset",
                        theme,
                    )
                    .text_color(rgb(theme.alert))
                    .on_click(cx.listener(|panel, _, _, cx| {
                        panel.admin.confirm_reset_link = true;
                        cx.notify();
                    })),
                );
            }
        } else if self.admin.busy {
            inside = inside.child(note_line(cx.tr("Loading link…"), theme));
        } else {
            inside = inside.child(link_row(
                Icon::Link,
                "Get link",
                "group-link-get",
                theme,
                cx,
                |panel, cx| panel.invite_link_copy(false, false, cx),
            ));
        }
        // Manage permissions, inside the same drop list.
        let approval = group.approval;
        let admins_only_link = group.share_invite != Some(Who::Everyone);
        let mut manage = div()
            .w_full()
            .px_2()
            .pt_3()
            .pb_1()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .text_size(px(14.5))
                    .text_color(rgb(theme.text))
                    .child(cx.tr("Manage permissions")),
            );
        if group.own_admin {
            manage = manage.child(
                Button::new("group-link-permissions-edit")
                    .label(cx.tr(if self.admin.link_permissions_edit {
                        "Done"
                    } else {
                        "Edit"
                    }))
                    .variant(ButtonVariant::Secondary)
                    .size(ButtonSize::Small)
                    .on_click(cx.listener(|panel, _, _, cx| {
                        panel.admin.link_permissions_edit = !panel.admin.link_permissions_edit;
                        cx.notify();
                    })),
            );
        }
        inside = inside.child(manage);
        if self.admin.link_permissions_edit && group.own_admin {
            inside =
                inside
                    .child(Self::approval_row(approval, true, cx))
                    .child(Self::permission_row(
                        GroupRule::AdminsOnlyInvite,
                        "Share group invite",
                        Icon::Link,
                        group.share_invite,
                        true,
                        cx,
                    ));
        } else {
            inside = inside
                .child(note_line(
                    cx.tr(if approval {
                        "People need admin approval to join this group."
                    } else {
                        "People do not need admin approval to join this group."
                    }),
                    theme,
                ))
                .child(note_line(
                    cx.tr(if admins_only_link {
                        "Only admins have access to this link here."
                    } else {
                        "Any member can share this link here."
                    }),
                    theme,
                ));
        }
        section = section.child(inside);
        Some(section)
    }

    /// The row bringing people in directly. The invite link lives
    /// in the collapsed Group link drop list under the group name,
    /// not as loose rows here.
    fn joining_rows(&self, can_add: bool, theme: Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        if can_add {
            rows.push(
                clickable(
                    row(Icon::Plus, cx.tr("Add members"), theme),
                    "add-members",
                    theme,
                )
                .on_click(cx.listener(|_, _, _, cx| cx.emit(MembersAddRequested)))
                .into_any_element(),
            );
        }
        rows
    }

    /// The group's permissions: who may add people, share its invite,
    /// write, share history and change its settings, and whether new
    /// members need an admin's approval. An admin's to change; everyone
    /// else reads them.
    fn permissions(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let Some(group) = self.group.as_ref() else {
            return div();
        };
        let can_change = group.own_admin;
        let open = self.admin.permissions;
        let who = |admins: bool| Some(if admins { Who::Admins } else { Who::Everyone });
        let (add, send, history, edit) = (
            group.add_members,
            who(group.admins_only),
            group.share_history,
            who(group.locked),
        );
        let mut section = div().w_full().flex().flex_col().child(
            clickable(
                row(Icon::Settings, cx.tr("Group permissions"), theme).child(
                    div().flex_none().text_color(rgb(theme.muted)).child(
                        svg()
                            .path(if open {
                                Icon::ChevronUp.path()
                            } else {
                                Icon::ChevronRight.path()
                            })
                            .size(px(16.0)),
                    ),
                ),
                "group-permissions",
                theme,
            )
            .on_click(cx.listener(|panel, _, _, cx| panel.toggle_permissions(cx))),
        );
        if !open {
            return section;
        }
        section = section
            .child(Self::heading("Joining", theme, cx))
            .child(Self::permission_row(
                GroupRule::AdminsOnlyAdd,
                "Add new members",
                Icon::Plus,
                add,
                can_change,
                cx,
            ))
            .child(Self::heading("Messaging", theme, cx))
            .child(Self::permission_row(
                GroupRule::AdminsOnlySend,
                "Send new messages",
                Icon::Chats,
                send,
                can_change,
                cx,
            ))
            .child(Self::permission_row(
                GroupRule::AdminsOnlyHistory,
                "Send message history",
                Icon::Forward,
                history,
                can_change,
                cx,
            ))
            .child(Self::heading("Managing", theme, cx))
            .child(Self::permission_row(
                GroupRule::AdminsOnlyEdit,
                "Edit group settings",
                Icon::Lock,
                edit,
                can_change,
                cx,
            ));
        if !can_change {
            section = section.child(
                div()
                    .w_full()
                    .px_2()
                    .pb_2()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("Only admins can change group permissions.")),
            );
        }
        section
    }

    /// A group of permissions: who may join, write, and run the group.
    fn heading(title: &'static str, theme: Theme, cx: &mut Context<Self>) -> Div {
        div()
            .w_full()
            .px_2()
            .pt_3()
            .pb_1()
            .text_size(px(12.0))
            .text_color(rgb(theme.muted))
            .child(cx.tr(title))
    }

    /// One permission, as the two choices WhatsApp offers for it.
    fn permission_row(
        rule: GroupRule,
        label: &'static str,
        icon: Icon,
        current: Option<Who>,
        can_change: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = *cx.theme();
        if !can_change {
            let value = match current {
                Some(Who::Admins) => "Only admins",
                Some(Who::Everyone) => "Everyone",
                None => "Not set",
            };
            return row(icon, cx.tr(label), theme).child(
                div()
                    .flex_none()
                    .text_size(px(13.0))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr(value)),
            );
        }
        let panel = cx.weak_entity();
        let mut choices = div().flex().flex_none().items_center().gap_1();
        for (index, (who, name)) in [(Who::Everyone, "Everyone"), (Who::Admins, "Only admins")]
            .into_iter()
            .enumerate()
        {
            let chosen = current == Some(who);
            let mut button = Button::new((label, index))
                .label(cx.tr(name))
                .size(ButtonSize::Small)
                .variant(if chosen {
                    ButtonVariant::Primary
                } else {
                    ButtonVariant::Ghost
                });
            if !chosen {
                let panel = panel.clone();
                button = button.on_click(move |_, _, cx| {
                    let _ = panel.update(cx, |panel, cx| {
                        panel.set_rule(rule, who == Who::Admins, cx);
                    });
                });
            }
            choices = choices.child(button);
        }
        row(icon, cx.tr(label), theme).child(choices)
    }

    /// Whether new members need an admin's approval to join.
    fn approval_row(approval: bool, can_change: bool, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        if !can_change {
            return row(Icon::Admin, cx.tr("Require admin approval"), theme).child(
                div()
                    .flex_none()
                    .text_size(px(13.0))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr(if approval { "On" } else { "Off" })),
            );
        }
        let panel = cx.weak_entity();
        row(Icon::Admin, cx.tr("Require admin approval"), theme).child(
            Switch::new("group-approval", approval).on_toggle(move |on, _, cx| {
                let _ = panel.update(cx, |panel, cx| {
                    panel.set_rule(GroupRule::AdminApproval, on, cx);
                });
            }),
        )
    }

    /// The line being written, with how much of it is left and a way to
    /// save it.
    fn editing_line(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (field, input) = self.admin.editing.clone()?;
        let theme = *cx.theme();
        let count = input.read(cx).text().trim().chars().count();
        let over = count > field.limit();
        Some(
            div()
                .w_full()
                .pb_2()
                .flex()
                .flex_col()
                .gap_2()
                .on_key_down(cx.listener(|panel, event: &KeyDownEvent, _, cx| {
                    if event.keystroke.key == "escape" {
                        panel.stop_editing(cx);
                        cx.stop_propagation();
                    }
                }))
                .child(
                    div()
                        .w_full()
                        .px_3()
                        .py_2()
                        .rounded_lg()
                        .bg(rgb(theme.raised))
                        .child(input.clone()),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(12.0))
                                .text_color(rgb(if over { theme.alert } else { theme.muted }))
                                .child(format!("{count}/{}", field.limit())),
                        )
                        .child(
                            Button::new("cancel-group-edit")
                                .label(cx.tr("Cancel"))
                                .variant(ButtonVariant::Ghost)
                                .size(ButtonSize::Small)
                                .on_click(cx.listener(|panel, _, _, cx| panel.stop_editing(cx))),
                        )
                        .child(
                            Button::new("save-group-edit")
                                .label(cx.tr("Save"))
                                .size(ButtonSize::Small)
                                .on_click(cx.listener(move |panel, _, _, cx| {
                                    let text = input.read(cx).text().to_owned();
                                    panel.save(field, &text, cx);
                                })),
                        ),
                ),
        )
    }

    /// The people asking to join, each let in or turned away.
    fn requests(&self, theme: Theme, cx: &mut Context<Self>) -> Option<Div> {
        if self.admin.requests.is_empty() {
            return None;
        }
        let rows: Vec<Div> = self
            .admin
            .requests
            .iter()
            .enumerate()
            .map(|(index, person)| {
                let reject = person.clone();
                div()
                    .w_full()
                    .px_2()
                    .py_1p5()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(14.0))
                            .child(self.person_name(person)),
                    )
                    .child(
                        Button::new(("reject-request", index))
                            .label(cx.tr("Decline"))
                            .variant(ButtonVariant::Ghost)
                            .size(ButtonSize::Small)
                            .on_click(cx.listener(move |panel, _, _, cx| {
                                panel.reject_requests(std::slice::from_ref(&reject), cx);
                            })),
                    )
                    .child(
                        Button::new(("approve-request", index))
                            .label(cx.tr("Approve"))
                            .size(ButtonSize::Small)
                            .on_click(cx.listener(move |panel, _, _, cx| {
                                panel.approve_request(cx);
                            })),
                    )
            })
            .collect();
        Some(
            div()
                .w_full()
                .pt_2()
                .flex()
                .flex_col()
                .child(
                    div()
                        .px_2()
                        .pb_1()
                        .text_size(px(13.0))
                        .text_color(rgb(theme.muted))
                        .child(natizap_ui::fill(
                            cx.tr("{count} asking to join"),
                            &[("count", &rows.len().to_string())],
                        )),
                )
                .children(rows),
        )
    }

    /// What `person` is called here: their saved or chosen name, or their
    /// number.
    pub(crate) fn person_name(&self, person: &ChatId) -> String {
        let known = self.names.get(person);
        known
            .and_then(|known| known.saved.clone())
            .or_else(|| known.and_then(|known| known.business.clone()))
            .or_else(|| {
                known.and_then(|known| known.chosen.as_ref().map(|name| format!("~ {name}")))
            })
            .or_else(|| person.phone_number())
            .unwrap_or_else(|| person.as_str().to_owned())
    }

    /// The menus and the question running the group opens over the panel.
    pub(crate) fn group_overlays(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut shown = Vec::new();
        if let Some(menu) = self.admin.member_menu.clone() {
            shown.push(self.member_menu(&menu, cx));
        }
        if let Some(menu) = self.admin.share_counts.clone() {
            shown.push(share_counts_menu(&menu, cx));
        }
        if let Some(position) = self.admin.picture_menu {
            shown.push(self.picture_menu(position, cx));
        }
        if self.admin.confirm_reset_link {
            let (stay, reset) = (cx.weak_entity(), cx.weak_entity());
            let close = move |_: &mut Window, cx: &mut App| {
                let _ = stay.update(cx, |panel, cx| {
                    panel.admin.confirm_reset_link = false;
                    cx.notify();
                });
            };
            shown.push(
                AlertDialog::new(cx.tr("Reset group link?"), close.clone())
                    .description(cx.tr(
                        "The old link will stop working. Anyone with it will no longer be able to join; the new link is copied for you.",
                    ))
                    .action(cx.tr("Cancel"), ButtonVariant::Ghost, close)
                    .action(cx.tr("Reset link"), ButtonVariant::Danger, move |_, cx| {
                        let _ = reset.update(cx, |panel, cx| {
                            panel.admin.confirm_reset_link = false;
                            panel.admin.show_link_qr = false;
                            natizap_ui::log_note("group link reset confirmed");
                            panel.invite_link(true, cx);
                        });
                    })
                    .into_any_element(),
            );
        }
        if self.admin.confirm_leave {
            let (stay, leave) = (cx.weak_entity(), cx.weak_entity());
            let close = move |_: &mut Window, cx: &mut App| {
                let _ = stay.update(cx, |panel, cx| {
                    panel.admin.confirm_leave = false;
                    cx.notify();
                });
            };
            shown.push(
                AlertDialog::new(cx.tr("Leave this group?"), close.clone())
                    .description(
                        cx.tr("You will stop getting its messages. An admin can add you again."),
                    )
                    .action(cx.tr("Cancel"), ButtonVariant::Ghost, close)
                    .action(cx.tr("Leave group"), ButtonVariant::Danger, move |_, cx| {
                        let _ = leave.update(cx, ProfilePanel::leave);
                    })
                    .into_any_element(),
            );
        }
        shown
    }

    fn picture_menu(
        &self,
        position: gpui::Point<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (upload, remove, dismiss) = (cx.weak_entity(), cx.weak_entity(), cx.weak_entity());
        let mut menu = Menu::new()
            .action(Icon::Camera, cx.tr("Upload photo"), move |_, cx| {
                let _ = upload.update(cx, ProfilePanel::upload_picture);
            })
            .on_dismiss(move |_, cx| {
                let _ = dismiss.update(cx, |panel, cx| {
                    panel.admin.picture_menu = None;
                    cx.notify();
                });
            });
        if self.picture.is_some() {
            menu = menu.danger(Icon::Trash, cx.tr("Remove photo"), move |_, cx| {
                let _ = remove.update(cx, |panel, cx| panel.send_picture(None, cx));
            });
        }
        menu.at(position).into_any_element()
    }
}

/// A muted line inside the Group link drop list.
fn note_line(text: &'static str, theme: Theme) -> Div {
    div()
        .w_full()
        .px_2()
        .py_1()
        .text_size(px(13.0))
        .text_color(rgb(theme.muted))
        .child(text)
}

/// One option row inside the Group link drop list.
fn link_row(
    icon: Icon,
    label: &'static str,
    id: &'static str,
    theme: Theme,
    cx: &mut Context<ProfilePanel>,
    action: impl Fn(&mut ProfilePanel, &mut Context<ProfilePanel>) + 'static,
) -> gpui::Stateful<Div> {
    clickable(row(icon, cx.tr(label), theme), id, theme)
        .on_click(cx.listener(move |panel, _, _, cx| action(panel, cx)))
}

/// The group link as a QR code, dark on white so phones read it.
fn qr_block(link: &str, theme: Theme, cx: &mut Context<ProfilePanel>) -> Div {
    let Ok(code) = qrcode::QrCode::new(link.as_bytes()) else {
        return note_line(cx.tr("QR code could not be made for this link."), theme);
    };
    let width = code.width();
    let dark: Vec<bool> = code
        .to_colors()
        .into_iter()
        .map(|color| color == qrcode::Color::Dark)
        .collect();
    #[expect(
        clippy::cast_precision_loss,
        reason = "QR codes are at most 177 modules wide, exactly representable in f32"
    )]
    let module = px(196.0 / width as f32);
    let ink = if theme.is_light() {
        theme.text
    } else {
        theme.deep
    };
    div().w_full().px_2().py_2().flex().justify_center().child(
        div()
            .flex_none()
            .p(px(12.0))
            .bg(rgb(0xff_ff_ff))
            .rounded_2xl()
            .children(dark.chunks(width).map(|row| {
                div().flex().children(
                    row.iter()
                        .map(|&is_dark| div().size(module).when(is_dark, |m| m.bg(rgb(ink)))),
                )
            })),
    )
}

/// Whether this account may add people, as zapfast gates it
/// (fix356): an admin always, a member only where the group
/// explicitly lets everyone add. An unreported mode reads as
/// admins only, not as everyone.
fn can_add_members(own_admin: bool, add_members: Option<Who>) -> bool {
    own_admin || add_members == Some(Who::Everyone)
}

/// Whether this account may share the invite link: an admin always, a
/// member only where the group lets everyone. A new group keeps its link
/// to admins, so no mode reads as admins here, unlike adding.
fn can_share_invite(own_admin: bool, share_invite: Option<Who>) -> bool {
    own_admin || share_invite == Some(Who::Everyone)
}

/// A row that answers the pointer.
fn clickable(row: Div, id: &'static str, theme: Theme) -> gpui::Stateful<Div> {
    row.id(id)
        .cursor_pointer()
        .hover(move |row| row.bg(rgb(theme.raised)))
}

/// The rows changing the group's name, description and picture.
fn edit_rows(theme: Theme, cx: &mut Context<ProfilePanel>) -> [gpui::Stateful<Div>; 3] {
    [
        clickable(
            row(Icon::Edit, cx.tr("Edit group name"), theme),
            "edit-name",
            theme,
        )
        .on_click(cx.listener(|panel, _, window, cx| {
            panel.start_editing(GroupField::Name, window, cx);
        })),
        clickable(
            row(Icon::Edit, cx.tr("Edit group description"), theme),
            "edit-description",
            theme,
        )
        .on_click(cx.listener(|panel, _, window, cx| {
            panel.start_editing(GroupField::Description, window, cx);
        })),
        clickable(
            row(Icon::Camera, cx.tr("Change group photo"), theme),
            "group-photo",
            theme,
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|panel, event: &MouseDownEvent, _, cx| {
                panel.admin.picture_menu = Some(event.position);
                cx.stop_propagation();
                cx.notify();
            }),
        ),
    ]
}

impl ProfilePanel {
    /// What this account may do to a member, where they clicked:
    /// running the group for an admin, and sharing its recent
    /// messages where the group's rule allows this account to.
    fn member_menu(&self, menu: &MemberMenu, cx: &mut Context<Self>) -> AnyElement {
        let dismiss = cx.weak_entity();
        let mut shown = Menu::new();
        if self.can_share_history(cx) {
            let (share, member) = (cx.weak_entity(), menu.clone());
            shown = shown.action(
                Icon::Forward,
                cx.tr("Share recent messages"),
                move |_, cx| {
                    let _ = share.update(cx, |panel, cx| {
                        panel.admin.member_menu = None;
                        panel.admin.share_counts = Some(member.clone());
                        cx.notify();
                    });
                },
            );
        } else if let Some(reason) = self.share_history_block(cx) {
            shown = shown.disabled_action(
                Icon::Forward,
                fill(
                    cx.tr("Share recent messages ({reason})"),
                    &[("reason", cx.tr(reason))],
                ),
            );
        }
        if self.own_admin() {
            let (rank, remove) = (cx.weak_entity(), cx.weak_entity());
            let (ranked, removed) = (menu.member.clone(), menu.member.clone());
            let change = if menu.admin {
                MemberChange::Demote
            } else {
                MemberChange::Promote
            };
            shown = shown
                .action(
                    Icon::Admin,
                    cx.tr(if menu.admin {
                        "Dismiss as admin"
                    } else {
                        "Make group admin"
                    }),
                    move |_, cx| {
                        let _ = rank.update(cx, |panel, cx| {
                            panel.change_members(change, std::slice::from_ref(&ranked), cx);
                        });
                    },
                )
                .danger(Icon::Trash, cx.tr("Remove from group"), move |_, cx| {
                    let _ = remove.update(cx, |panel, cx| {
                        panel.change_members(
                            MemberChange::Remove,
                            std::slice::from_ref(&removed),
                            cx,
                        );
                    });
                });
        }
        shown
            .on_dismiss(move |_, cx| {
                let _ = dismiss.update(cx, |panel, cx| {
                    panel.admin.member_menu = None;
                    cx.notify();
                });
            })
            .at(menu.at)
            .into_any_element()
    }
}

/// How many recent messages to share, where the member was clicked.
/// Only plain text goes, and WhatsApp may send fewer than asked.
fn share_counts_menu(menu: &MemberMenu, cx: &mut Context<ProfilePanel>) -> AnyElement {
    let dismiss = cx.weak_entity();
    let mut shown = Menu::new();
    for count in [25_usize, 50, 100] {
        let (share, member) = (cx.weak_entity(), menu.member.clone());
        shown = shown.action(
            Icon::Forward,
            natizap_ui::fill(
                cx.tr("Last {count} messages"),
                &[("count", &count.to_string())],
            ),
            move |_, cx| {
                let _ = share.update(cx, |panel, cx| {
                    panel.request_history_share(member.clone(), count, cx);
                });
            },
        );
    }
    shown
        .on_dismiss(move |_, cx| {
            let _ = dismiss.update(cx, |panel, cx| {
                panel.admin.share_counts = None;
                cx.notify();
            });
        })
        .at(menu.at)
        .into_any_element()
}

impl ProfilePanel {
    /// Opens `member`'s menu at `at`.
    pub(crate) fn open_member_menu(
        &mut self,
        member: ChatId,
        admin: bool,
        at: gpui::Point<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.admin.member_menu = Some(MemberMenu { at, member, admin });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Who, can_add_members, can_share_invite};

    #[test]
    fn admins_always_add_and_share() {
        assert!(can_add_members(true, Some(Who::Admins)));
        assert!(can_share_invite(true, Some(Who::Admins)));
        assert!(can_add_members(true, None));
        assert!(can_share_invite(true, None));
    }

    #[test]
    fn members_follow_the_group_permissions() {
        assert!(can_add_members(false, Some(Who::Everyone)));
        assert!(!can_add_members(false, Some(Who::Admins)));
        assert!(can_share_invite(false, Some(Who::Everyone)));
        assert!(!can_share_invite(false, Some(Who::Admins)));
    }

    #[test]
    fn an_unreported_mode_reads_as_admins_only() {
        // zapfast's gate: no explicit everyone mode, no add row
        // for a plain member; its link is admins' to share too.
        assert!(!can_add_members(false, None));
        assert!(!can_share_invite(false, None));
    }
}
