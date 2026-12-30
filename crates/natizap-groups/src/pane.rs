//! The Communities place: each community with its groups, the
//! announcements group first; a group the account is in opens its chat,
//! the others can be joined. A community can be pinned above the
//! rest, moved up or down among its neighbours and folded shut;
//! that arrangement is kept locally (see `store`).

use gpui::prelude::*;
use gpui::{
    Context, Entity, EventEmitter, FontWeight, SharedString, Stateful, Transformation, Window, div,
    px, rgb, svg,
};
use natizap_protocol::{ChatId, Community, CommunityGroup};
use natizap_ui::theme::{ActiveTheme as _, DISPLAY_FONT, Theme};
use natizap_ui::{Button, ButtonSize, ButtonVariant, Icon, Tooltip, Tr as _, avatar, fill};

use crate::book::CommunityBook;

/// The user picked a group they are in: the app opens its chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommunityGroupOpened {
    /// The group's address.
    pub group: ChatId,
    /// Its name, until the chat has messages to name it.
    pub name: SharedString,
}

/// The communities, in place of the chat list.
pub struct CommunitiesPane {
    book: Entity<CommunityBook>,
}

impl std::fmt::Debug for CommunitiesPane {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CommunitiesPane").finish_non_exhaustive()
    }
}

impl EventEmitter<CommunityGroupOpened> for CommunitiesPane {}

impl CommunitiesPane {
    /// Shows `book`'s communities.
    pub fn new(book: Entity<CommunityBook>, cx: &mut Context<Self>) -> Self {
        cx.observe(&book, |_, _, cx| cx.notify()).detach();
        book.update(cx, CommunityBook::refresh);
        Self { book }
    }

    fn community(&self, community: &Community, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = *cx.theme();
        let book = self.book.read(cx);
        let pref = book.pref(&community.id);
        let (can_up, can_down) = (
            book.can_move(&community.id, true),
            book.can_move(&community.id, false),
        );
        let groups: Vec<_> = if pref.collapsed {
            Vec::new()
        } else {
            community
                .groups
                .iter()
                .map(|group| self.group(community, group, cx).into_any_element())
                .collect()
        };
        let id = community.id.clone();
        let folded = if community.groups.len() == 1 {
            cx.tr("1 group").to_owned()
        } else {
            fill(
                cx.tr("{count} groups"),
                &[("count", &community.groups.len().to_string())],
            )
        };
        div()
            .flex()
            .flex_col()
            .pb_2()
            .child(
                div()
                    .px_3()
                    .pt_3()
                    .pb_1()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        control(
                            format!("community-collapse-{}", id.as_str()),
                            if pref.collapsed {
                                Icon::ChevronRight
                            } else {
                                Icon::ChevronDown
                            },
                            cx.tr(if pref.collapsed {
                                "Expand community"
                            } else {
                                "Collapse community"
                            }),
                            false,
                            true,
                            false,
                            theme,
                        )
                        .on_click(cx.listener({
                            let id = id.clone();
                            move |pane, _, _, cx| {
                                pane.book
                                    .update(cx, |book, cx| book.toggle_collapsed(&id, cx));
                            }
                        })),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "community-head-{}",
                                id.as_str()
                            )))
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_3()
                            .cursor_pointer()
                            .on_click(cx.listener({
                                let id = id.clone();
                                move |pane, _, _, cx| {
                                    pane.book
                                        .update(cx, |book, cx| book.toggle_collapsed(&id, cx));
                                }
                            }))
                            .child(avatar(
                                community.id.as_str(),
                                &community.name,
                                None,
                                px(40.0),
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .truncate()
                                            .font_family(DISPLAY_FONT)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_size(px(15.0))
                                            .child(community.name.clone()),
                                    )
                                    .when(pref.collapsed, |head| {
                                        head.child(
                                            div()
                                                .truncate()
                                                .text_size(px(12.0))
                                                .text_color(rgb(theme.muted))
                                                .child(folded),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        control(
                            format!("community-pin-{}", id.as_str()),
                            Icon::Pin,
                            cx.tr(if pref.pinned {
                                "Unpin community"
                            } else {
                                "Pin community"
                            }),
                            pref.pinned,
                            true,
                            false,
                            theme,
                        )
                        .on_click(cx.listener({
                            let id = id.clone();
                            move |pane, _, _, cx| {
                                pane.book.update(cx, |book, cx| book.toggle_pinned(&id, cx));
                            }
                        })),
                    )
                    .child(
                        control(
                            format!("community-up-{}", id.as_str()),
                            Icon::ArrowDown,
                            cx.tr("Move up"),
                            false,
                            can_up,
                            true,
                            theme,
                        )
                        .when(can_up, |button| {
                            button.on_click(cx.listener({
                                let id = id.clone();
                                move |pane, _, _, cx| {
                                    pane.book
                                        .update(cx, |book, cx| book.move_community(&id, true, cx));
                                }
                            }))
                        }),
                    )
                    .child(
                        control(
                            format!("community-down-{}", id.as_str()),
                            Icon::ArrowDown,
                            cx.tr("Move down"),
                            false,
                            can_down,
                            false,
                            theme,
                        )
                        .when(can_down, |button| {
                            button.on_click(cx.listener({
                                let id = id.clone();
                                move |pane, _, _, cx| {
                                    pane.book
                                        .update(cx, |book, cx| book.move_community(&id, false, cx));
                                }
                            }))
                        }),
                    ),
            )
            .children(groups)
            .child(div().mx_5().mt_1().h(px(1.0)).bg(rgb(theme.line)))
    }

    fn group(
        &self,
        community: &Community,
        group: &CommunityGroup,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = *cx.theme();
        let book = self.book.read(cx);
        let member = book.is_member(&group.id);
        let joining = book.is_joining(&group.id);
        let opened = CommunityGroupOpened {
            group: group.id.clone(),
            name: SharedString::from(group.name.clone()),
        };
        let (community_id, group_id) = (community.id.clone(), group.id.clone());
        let line = match (group.announcements, group.members) {
            (true, _) => cx.tr("Announcements").to_owned(),
            (false, Some(members)) => {
                fill(cx.tr("{count} members"), &[("count", &members.to_string())])
            }
            (false, None) => String::new(),
        };
        div()
            .id(SharedString::from(format!(
                "community-group-{}",
                group.id.as_str()
            )))
            .mx_2()
            .ml(px(36.0))
            .px_3()
            .py_1p5()
            .flex()
            .items_center()
            .gap_3()
            .rounded_lg()
            .when(member, |row| {
                row.cursor_pointer()
                    .hover(|row| row.bg(theme.hover))
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(opened.clone())))
            })
            .child(
                svg()
                    .path(
                        if group.announcements {
                            Icon::Channel
                        } else {
                            Icon::Chats
                        }
                        .path(),
                    )
                    .size(px(16.0))
                    .flex_none()
                    .text_color(rgb(theme.muted)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().truncate().child(group.name.clone()))
                    .when(!line.is_empty(), |row| {
                        row.child(
                            div()
                                .truncate()
                                .text_size(px(12.0))
                                .text_color(rgb(theme.muted))
                                .child(line),
                        )
                    }),
            )
            .when(!member, |row| {
                row.child(
                    Button::new(SharedString::from(format!("join-{}", group.id.as_str())))
                        .label(cx.tr(if joining { "Joining…" } else { "Join" }))
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Secondary)
                        .on_click(cx.listener(move |pane, _, _, cx| {
                            pane.book
                                .update(cx, |book, cx| book.join(&community_id, &group_id, cx));
                        })),
                )
            })
    }
}

/// One small header control: always shown, so pinning, moving and
/// folding are found without a menu; `active` tints it with the
/// accent (a pinned community's pin), a disabled one (move at a
/// section's edge) is faded and takes no press. The move-up arrow
/// is the move-down one turned over, there being no up arrow icon.
fn control(
    id: String,
    icon: Icon,
    tooltip: &str,
    active: bool,
    enabled: bool,
    flip: bool,
    theme: Theme,
) -> Stateful<gpui::Div> {
    div()
        .id(SharedString::from(id))
        .flex_none()
        .size(px(28.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .tooltip(Tooltip::text(tooltip.to_owned()))
        .when(enabled, |button| {
            button
                .cursor_pointer()
                .hover(|button| button.bg(theme.hover))
        })
        .when(!enabled, |button| button.opacity(0.35))
        .child(
            svg()
                .path(icon.path())
                .size(px(15.0))
                .flex_none()
                .text_color(rgb(if active { theme.accent } else { theme.muted }))
                .when(flip, |arrow| {
                    arrow.with_transformation(Transformation::rotate(gpui::radians(
                        std::f32::consts::PI,
                    )))
                }),
        )
}

impl Render for CommunitiesPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let communities = self.book.read(cx).communities().to_vec();
        let shown: Vec<_> = communities
            .iter()
            .map(|community| self.community(community, cx).into_any_element())
            .collect();
        let empty = shown.is_empty();
        div()
            .size_full()
            .flex()
            .flex_col()
            .text_color(rgb(theme.text))
            .child(
                div()
                    .px_5()
                    .pt_4()
                    .pb_1()
                    .font_family(DISPLAY_FONT)
                    .text_size(px(24.0))
                    .font_weight(FontWeight::BOLD)
                    .child(cx.tr("Communities")),
            )
            .child(
                div()
                    .id("community-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .pb_3()
                    .children(shown)
                    .when(empty, |list| {
                        list.child(
                            div()
                                .px_5()
                                .pt_6()
                                .text_size(px(13.5))
                                .text_color(rgb(theme.muted))
                                .child(cx.tr("You are not in any community yet.")),
                        )
                    }),
            )
    }
}
