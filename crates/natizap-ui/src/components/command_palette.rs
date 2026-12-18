//! Every action with a shortcut, found by typing what it does: the
//! command palette.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    Action, App, Context, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent,
    ScrollStrategy, SharedString, UniformListScrollHandle, Window, div, px, rgb, uniform_list,
};

use crate::TextInput;
use crate::components::keycaps::keycaps;
use crate::hotkeys::{Hotkey, HotkeyGroup};
use crate::i18n::Tr as _;
use crate::input_keys::{Down, Submit, Up};
use crate::theme::ActiveTheme as _;

const ROW_HEIGHT: f32 = 40.0;

/// The user chose an action; the palette is done.
#[derive(Debug)]
pub struct CommandChosen(pub Box<dyn Action>);

/// The user backed out of the palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaletteDismissed;

/// A search over every listed shortcut's action, best match first; the
/// arrows move, Enter emits [`CommandChosen`], Escape [`PaletteDismissed`].
/// Show it in a [`dialog`](crate::dialog).
#[derive(Debug)]
pub struct CommandPalette {
    groups: Rc<[HotkeyGroup]>,
    search: Entity<TextInput>,
    /// The match Enter chooses.
    lit: usize,
    scroll: UniformListScrollHandle,
}

impl EventEmitter<CommandChosen> for CommandPalette {}
impl EventEmitter<PaletteDismissed> for CommandPalette {}

impl Focusable for CommandPalette {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.search.focus_handle(cx)
    }
}

impl CommandPalette {
    /// A palette over `groups`' shortcuts, taking the keyboard.
    pub fn new(groups: Rc<[HotkeyGroup]>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| TextInput::new("Type a command", cx));
        cx.observe(&search, |this, _, cx| {
            this.lit = 0;
            this.scroll.scroll_to_item(0, ScrollStrategy::Top);
            cx.notify();
        })
        .detach();
        window.focus(&search.focus_handle(cx), cx);
        Self {
            groups,
            search,
            lit: 0,
            scroll: UniformListScrollHandle::new(),
        }
    }

    fn matches(&self, cx: &App) -> Vec<(&'static str, &Hotkey)> {
        matching(&self.groups, self.search.read(cx).text(), |text| {
            cx.tr(text)
        })
    }

    fn step(&mut self, down: bool, cx: &mut Context<Self>) {
        let count = self.matches(cx).len();
        if count == 0 {
            return;
        }
        self.lit = match down {
            true if self.lit + 1 < count => self.lit + 1,
            true => 0,
            false => self.lit.checked_sub(1).unwrap_or(count - 1),
        };
        self.scroll
            .scroll_to_item(self.lit, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn choose(&mut self, index: usize, cx: &mut Context<Self>) {
        let chosen = self
            .matches(cx)
            .get(index)
            .and_then(|(_, hotkey)| hotkey.action().map(|action| action.boxed_clone()));
        if let Some(action) = chosen {
            cx.emit(CommandChosen(action));
        }
    }
}

/// The listed shortcuts whose description or group holds `query`, with
/// their group, those whose description starts with it first.
///
/// Both are read through `tr`, the interface's language, so people find
/// commands by the words they see.
fn matching<'a>(
    groups: &'a [HotkeyGroup],
    query: &str,
    tr: impl Fn(&'static str) -> &'static str,
) -> Vec<(&'static str, &'a Hotkey)> {
    let query = query.trim().to_lowercase();
    let (mut starting, rest): (Vec<_>, Vec<_>) = groups
        .iter()
        .flat_map(|group| {
            group
                .listed()
                .filter(|hotkey| hotkey.action().is_some())
                .map(move |hotkey| (group.title(), hotkey))
        })
        .filter(|(group, hotkey)| {
            tr(hotkey.what()).to_lowercase().contains(&query)
                || tr(group).to_lowercase().contains(&query)
        })
        .partition(|(_, hotkey)| {
            !query.is_empty() && tr(hotkey.what()).to_lowercase().starts_with(&query)
        });
    starting.extend(rest);
    starting
}

impl Render for CommandPalette {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let rows: Vec<(&'static str, &'static str, crate::Shortcut)> = self
            .matches(cx)
            .into_iter()
            .map(|(group, hotkey)| (cx.tr(group), cx.tr(hotkey.what()), hotkey.shortcut()))
            .collect();
        let count = rows.len();
        let current = self.lit.min(count.saturating_sub(1));
        let list = uniform_list(
            "palette-commands",
            count,
            cx.processor(move |_, range: std::ops::Range<usize>, _, cx| {
                range
                    .map(|index| {
                        let (group, what, shortcut) = rows[index];
                        div()
                            .id(("command", index))
                            .w_full()
                            .h(px(ROW_HEIGHT))
                            .px_3()
                            .flex()
                            .items_center()
                            .gap_3()
                            .rounded_lg()
                            .cursor_pointer()
                            .when(index == current, |row| row.bg(rgb(theme.raised)))
                            .hover(|row| row.bg(theme.hover))
                            .on_click(cx.listener(move |this, _, _, cx| this.choose(index, cx)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(14.0))
                                    .text_color(rgb(theme.text))
                                    .child(what),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(rgb(theme.muted))
                                    .child(SharedString::from(group)),
                            )
                            .child(keycaps(shortcut, theme))
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.scroll)
        .flex_1()
        .min_h_0();
        div()
            .id("command-palette")
            .w(px(560.0))
            .h(px(400.0))
            .flex()
            .flex_col()
            .rounded_xl()
            .bg(rgb(theme.panel))
            .map(|surface| theme.glass(surface))
            .occlude()
            .capture_action(cx.listener(|this, _: &Up, _, cx| {
                this.step(false, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &Down, _, cx| {
                this.step(true, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(move |this, _: &Submit, _, cx| {
                this.choose(current, cx);
                cx.stop_propagation();
            }))
            .capture_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    cx.emit(PaletteDismissed);
                }
            }))
            .child(
                div()
                    .m_3()
                    .px_4()
                    .py_2p5()
                    .rounded_full()
                    .bg(rgb(theme.raised))
                    .text_color(rgb(theme.text))
                    .child(self.search.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .px_2()
                    .pb_2()
                    .child(list),
            )
    }
}

#[cfg(test)]
mod tests {
    use gpui::NoAction;

    use super::*;
    use crate::Shortcut;

    fn groups() -> Vec<HotkeyGroup> {
        vec![
            HotkeyGroup::new(
                "Chats",
                vec![
                    Hotkey::new(Shortcut::new("secondary-k"), "Go to a chat", NoAction),
                    Hotkey::new(Shortcut::new("secondary-n"), "New chat", NoAction),
                ],
            ),
            HotkeyGroup::new(
                "Calls",
                vec![Hotkey::new(
                    Shortcut::new("secondary-shift-h"),
                    "Hang up",
                    NoAction,
                )],
            ),
        ]
    }

    fn found(query: &str) -> Vec<&'static str> {
        let groups = groups();
        matching(&groups, query, |text| text)
            .iter()
            .map(|(_, hotkey)| hotkey.what())
            .collect()
    }

    #[test]
    fn finds_actions_by_what_they_do_or_their_group() {
        assert_eq!(found("new"), ["New chat"]);
        assert_eq!(found("chat"), ["Go to a chat", "New chat"]);
        assert_eq!(found("calls"), ["Hang up"]);
        assert_eq!(found("").len(), 3);
    }

    #[test]
    fn names_starting_with_the_query_come_first() {
        assert_eq!(found("h"), ["Hang up", "Go to a chat", "New chat"]);
    }
}
