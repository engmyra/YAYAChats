//! What narrows the chat list: the search field, the filter chips, and the
//! archived chats in place of the rest.

use gpui::prelude::*;
use gpui::{App, Context, Div, Entity, FontWeight, SharedString, Stateful, div, px, rgb, svg};
use natizap_ui::theme::Theme;
use natizap_ui::{Icon, TextInput, Tr as _};

use crate::list::{ChatRow, PreparedQuery};

/// Which chats the list shows, as the chips above it choose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Filter {
    #[default]
    All,
    Unread,
    /// The favorites the phone and this app keep together.
    Favorites,
    Groups,
    /// Contacts to follow up, kept on this computer.
    FollowUps,
}

impl Filter {
    const ALL: [Self; 5] = [
        Self::All,
        Self::Unread,
        Self::Favorites,
        Self::Groups,
        Self::FollowUps,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Unread => "Unread",
            Self::Favorites => "Favorites",
            Self::Groups => "Groups",
            Self::FollowUps => "Follow-ups",
        }
    }

    pub(crate) fn keeps(self, row: &ChatRow) -> bool {
        match self {
            Self::All => true,
            Self::Unread => row.unread > 0 || row.marked_unread,
            Self::Favorites => row.favorite,
            Self::Groups => row.id.is_group(),
            // The follow-ups draw their own grouped list, not rows.
            Self::FollowUps => true,
        }
    }
}

/// The rows of `rows` that `filter` keeps and that answer `query`.
pub(crate) fn narrowed(rows: &[ChatRow], filter: Filter, query: &str) -> Vec<ChatRow> {
    let prepared = PreparedQuery::new(query);
    rows.iter()
        .filter(|row| filter.keeps(row) && row.matches_prepared(&prepared))
        .cloned()
        .collect()
}

/// What the list says when the chip in use leaves no chat in it, rather
/// than showing nothing at all.
pub(crate) fn none_shown(filter: Filter, theme: Theme, cx: &App) -> Div {
    div()
        .pt_10()
        .px_6()
        .flex()
        .justify_center()
        .text_size(px(13.5))
        .text_color(rgb(theme.muted))
        .child(cx.tr(match filter {
            Filter::All => "No chats here",
            Filter::Unread => "You're all caught up",
            Filter::Favorites => "No favorites yet: right-click a chat to add one",
            Filter::Groups => "No groups",
            Filter::FollowUps => "No follow-ups: add one from a contact's profile",
        }))
}

/// The rounded search field, taking the room its row leaves it.
pub(crate) fn search_field<V: 'static>(
    input: &Entity<TextInput>,
    theme: Theme,
    cx: &mut Context<V>,
) -> Div {
    div()
        .flex_1()
        .min_w_0()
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
        .child(div().flex_1().min_w_0().child(input.clone()))
        .when(!input.read(cx).text().is_empty(), |field| {
            let input = input.clone();
            field.child(
                div()
                    .id("search-clear")
                    .flex_none()
                    .size(px(20.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .hover(|clear| clear.bg(rgb(theme.line)))
                    .on_click(move |_, window, cx| {
                        input.update(cx, |input, cx| input.clear(window, cx));
                    })
                    .child(
                        svg()
                            .path(Icon::Close.path())
                            .size(px(12.0))
                            .text_color(rgb(theme.muted)),
                    ),
            )
        })
}

/// The filter chips, `chosen` lit; `unread` counts the chats to read.
pub(crate) fn chips(
    chosen: Option<Filter>,
    unread: usize,
    follow_up_badge: usize,
    show_follow_ups: bool,
    on_choose: impl Fn(Filter, &mut App) + Clone + 'static,
    theme: Theme,
    cx: &App,
) -> Stateful<Div> {
    // Scrolls sideways once the column is too narrow for every chip.
    div()
        .id("filter-chips")
        .px_3()
        .flex()
        .gap_1p5()
        .overflow_x_scroll()
        .children(
            Filter::ALL
                .into_iter()
                .filter(|filter| *filter != Filter::FollowUps || show_follow_ups)
                .map(|filter| {
                    let on = Some(filter) == chosen;
                    let label: SharedString = match filter {
                        Filter::Unread if unread > 0 => {
                            format!("{} {unread}", cx.tr(filter.label())).into()
                        }
                        // The badge counts what is due today or overdue.
                        Filter::FollowUps if follow_up_badge > 0 => {
                            format!("{} {follow_up_badge}", cx.tr(filter.label())).into()
                        }
                        _ => cx.tr(filter.label()).into(),
                    };
                    let on_choose = on_choose.clone();
                    div()
                        .id(filter.label())
                        .flex_none()
                        .px_3()
                        .h(px(28.0))
                        .flex()
                        .items_center()
                        .rounded_full()
                        .border_1()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .cursor_pointer()
                        .map(|chip| {
                            if on {
                                chip.bg(rgb(theme.accent))
                                    .border_color(rgb(theme.accent))
                                    .text_color(rgb(theme.accent_ink))
                            } else {
                                chip.border_color(rgb(theme.line))
                                    .text_color(rgb(theme.muted))
                                    .hover(|chip| chip.text_color(rgb(theme.text)))
                            }
                        })
                        .on_click(move |_, _, cx| on_choose(filter, cx))
                        .child(label)
                }),
        )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use natizap_protocol::ChatId;

    use super::*;

    fn row(id: &str, title: &str, unread: u32) -> ChatRow {
        ChatRow {
            id: ChatId::new(id),
            addresses: Arc::from([ChatId::new(id)]),
            title: title.to_owned().into(),
            preview: None,
            said: None,
            preview_kind: None,
            looked_up: false,
            sent_at: None,
            preview_id: None,
            preview_from_me: false,
            preview_text: None,
            preview_author: None,
            preview_author_id: None,
            preview_deleted: false,
            preview_delivery: None,
            unread,
            marked_unread: false,
            pinned: false,
            favorite: false,
            muted: false,
            mute: None,
            verified: false,
            business: false,
            disappearing: None,
            auto_download: None,
            snoozed_until: None,
            blurred: false,
            locked: false,
            archived: false,
        }
    }

    #[test]
    fn narrows_by_chip_name_and_number() {
        let rows = [
            row("5511987654321@s.whatsapp.net", "Bruno", 0),
            row("120363@g.us", "Família", 2),
            row("5541988776655@s.whatsapp.net", "Padaria", 1),
        ];
        let titles = |filter, query| -> Vec<String> {
            narrowed(&rows, filter, query)
                .iter()
                .map(|row| row.title.to_string())
                .collect()
        };
        assert_eq!(titles(Filter::Unread, ""), ["Família", "Padaria"]);
        assert_eq!(titles(Filter::Groups, ""), ["Família"]);
        assert_eq!(titles(Filter::All, "FAMÍ"), ["Família"]);
        assert_eq!(titles(Filter::All, "11 98765"), ["Bruno"]);
        assert_eq!(titles(Filter::Unread, "bruno"), Vec::<String>::new());
    }
}
