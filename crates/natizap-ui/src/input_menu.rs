//! A [`TextInput`]'s own right-click menu — copy, cut, paste, select
//! all, delete — so every field offers it, not only the composer's,
//! whose owner shows a richer menu of its own instead.

use gpui::prelude::*;
use gpui::{AnyElement, Context, EntityInputHandler as _, Pixels, Point, WeakEntity, Window};

use crate::Icon;
use crate::components::menu::Menu;
use crate::i18n::Tr as _;
use crate::input::TextInput;

impl TextInput {
    /// The right-click menu, while it is open, floating where the user
    /// clicked. Entries that cannot act now (copy with nothing
    /// selected, paste with an empty clipboard) stay, greyed out, so
    /// the menu does not change shape.
    pub(crate) fn context_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let at = self.menu_at?;
        let selected = !self.selected_range.is_empty();
        let pasteable = cx.read_from_clipboard().is_some_and(|item| {
            item.text().is_some_and(|text| !text.is_empty()) || !item.entries().is_empty()
        });
        let view = cx.weak_entity();
        let mut menu = Menu::new().on_dismiss({
            let view = view.clone();
            move |_, cx| close(&view, cx)
        });
        menu = entry(
            menu,
            &view,
            Icon::Copy,
            cx.tr("Copy"),
            selected,
            |input, _, cx| {
                input.copy_selection(cx);
            },
        );
        menu = entry(
            menu,
            &view,
            Icon::Edit,
            cx.tr("Cut"),
            selected,
            |input, window, cx| {
                input.cut_selection(window, cx);
            },
        );
        menu = entry(
            menu,
            &view,
            Icon::Copy,
            cx.tr("Paste"),
            pasteable,
            |input, window, cx| input.paste_clipboard(window, cx),
        );
        menu = entry(
            menu,
            &view,
            Icon::Grid,
            cx.tr("Select all"),
            !self.content.is_empty(),
            |input, window, cx| input.select_all_text(window, cx),
        );
        menu = entry(
            menu,
            &view,
            Icon::Trash,
            cx.tr("Delete"),
            selected,
            |input, window, cx| input.delete_selection(window, cx),
        );
        Some(menu.at(at).into_any_element())
    }

    /// Deletes the selection, if any. For a menu's Delete.
    pub fn delete_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    /// Opens the field's own menu at `at`, unless its owner shows one.
    pub(crate) fn open_menu(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if !self.owner_menu {
            self.menu_at = Some(at);
            cx.notify();
        }
    }

    /// Closes the field's own menu, if open.
    pub(crate) fn close_menu(&mut self, cx: &mut Context<Self>) {
        if self.menu_at.take().is_some() {
            cx.notify();
        }
    }
}

/// One menu entry: picking it closes the menu, gives the field its
/// focus back and runs `act` on it; greyed out when it cannot act.
fn entry(
    menu: Menu,
    view: &WeakEntity<TextInput>,
    icon: Icon,
    label: &'static str,
    enabled: bool,
    act: impl Fn(&mut TextInput, &mut Window, &mut Context<TextInput>) + 'static,
) -> Menu {
    if !enabled {
        return menu.disabled_action(icon, label);
    }
    let view = view.clone();
    menu.action(icon, label, move |window, cx| {
        let _ = view.update(cx, |input, cx| {
            input.menu_at = None;
            window.focus(&input.focus_handle, cx);
            act(input, window, cx);
            cx.notify();
        });
    })
}

fn close(view: &WeakEntity<TextInput>, cx: &mut gpui::App) {
    let _ = view.update(cx, |input, cx| input.close_menu(cx));
}
