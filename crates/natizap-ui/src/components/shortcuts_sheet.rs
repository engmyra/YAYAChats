//! Every keyboard shortcut, under its feature's heading, for people to
//! learn them.

use gpui::prelude::*;
use gpui::{App, Div, FontWeight, ScrollHandle, Window, div, px, rgb};

use crate::components::keycaps::keycaps;
use crate::components::scrollbar::scrollbar;
use crate::hotkeys::HotkeyGroup;
use crate::i18n::Tr as _;
use crate::theme::{DISPLAY_FONT, Theme};

/// The sheet listing `groups`' shortcuts, each with its keys as keycaps.
/// Put it in a [`dialog`](crate::dialog) to show it over the window.
///
/// The panel never exceeds the window: width and height are capped to
/// the viewport less a margin, the title stays put and the list scrolls
/// under it, so no shortcut is cut off on a short or narrow window.
/// Two columns when the panel is wide enough for both, one when not.
#[must_use]
pub fn shortcuts_sheet(
    groups: &[HotkeyGroup],
    theme: Theme,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let viewport = window.viewport_size();
    let width = px(760.0).min((viewport.width - px(32.0)).max(px(280.0)));
    let two_columns = width >= px(620.0);
    let sizes: Vec<usize> = groups
        .iter()
        .map(|group| group.listed().count() + 1)
        .collect();
    let split = if two_columns {
        balanced_split(&sizes)
    } else {
        groups.len()
    };
    let scroll: ScrollHandle = window
        .use_keyed_state("shortcuts-sheet-scroll", cx, |_, _| ScrollHandle::new())
        .read(cx)
        .clone();
    let column = |groups: &[HotkeyGroup], cx: &App| {
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_5()
            .children(groups.iter().map(|group| group_list(group, theme, cx)))
    };
    div()
        .relative()
        .w(width)
        .max_h((viewport.height - px(32.0)).max(px(240.0)))
        .p_6()
        .flex()
        .flex_col()
        .gap_5()
        .rounded_xl()
        .bg(rgb(theme.panel))
        .map(|surface| theme.glass(surface))
        .child(
            div()
                .flex_none()
                .font_family(DISPLAY_FONT)
                .font_weight(FontWeight::BOLD)
                .text_size(px(18.0))
                .text_color(rgb(theme.text))
                .child(cx.tr("Keyboard shortcuts")),
        )
        .child(
            div()
                .id("shortcuts-sheet-list")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&scroll)
                .pr_2()
                .child(
                    div()
                        .flex()
                        .gap_10()
                        .child(column(&groups[..split], cx))
                        .when(two_columns, |row| row.child(column(&groups[split..], cx))),
                ),
        )
        .child(scrollbar("shortcuts-sheet-bar", &scroll, window, cx))
}

/// One group: its heading, then a row per shortcut.
fn group_list(group: &HotkeyGroup, theme: Theme, cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .pb_1()
                .text_size(px(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme.muted))
                .child(cx.tr(group.title())),
        )
        .children(group.listed().map(|hotkey| {
            div()
                .min_h(px(32.0))
                .flex()
                .items_center()
                .justify_between()
                .gap_4()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(14.0))
                        .text_color(rgb(theme.text))
                        .child(cx.tr(hotkey.what())),
                )
                .child(div().flex_none().child(keycaps(hotkey.shortcut(), theme)))
        }))
}

/// Where to cut groups of `sizes` rows into two columns, keeping them
/// whole, so the columns are as even as can be.
fn balanced_split(sizes: &[usize]) -> usize {
    let total: usize = sizes.iter().sum();
    let mut above = 0;
    (0..=sizes.len())
        .min_by_key(|&cut| {
            let left = above;
            if let Some(size) = sizes.get(cut) {
                above += size;
            }
            left.abs_diff(total - left)
        })
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::balanced_split;

    #[test]
    fn splits_groups_into_even_columns() {
        // 12 rows against 6 is as even as whole groups allow.
        assert_eq!(balanced_split(&[5, 7, 2, 4]), 2);
        assert_eq!(balanced_split(&[3, 3]), 1);
        assert_eq!(balanced_split(&[]), 0);
    }
}
