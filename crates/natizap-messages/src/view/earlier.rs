//! The way to messages older than those the chat shows: the next ones
//! kept here load as the list reaches its top, and past them a button
//! over the first message asks the phone for more.

use gpui::prelude::*;
use gpui::{AnyElement, App, Context, SharedString, WeakEntity, div};
use natizap_ui::{Button, ButtonVariant, Tr as _};

use super::ConversationView;
use crate::log::Earlier;

impl ConversationView {
    /// The list reached its top: the messages kept here before those
    /// shown load on their own; the phone is asked only with a click.
    pub(super) fn reached_top(&mut self, cx: &mut Context<Self>) {
        let pane = self.pane;
        if self.log.read(cx).earlier(pane) == Some(Earlier::Stored) {
            self.log.update(cx, |log, cx| log.go_back(pane, cx));
        }
    }
}

/// `first`, the list's first row when `earlier` is given, under a button asking the phone for
/// older messages once this computer keeps none, or word that it was
/// asked. It scrolls with the messages, so it never covers one.
pub(super) fn above_first(
    first: AnyElement,
    earlier: Option<Earlier>,
    diag: Option<SharedString>,
    view: &WeakEntity<ConversationView>,
    cx: &App,
) -> AnyElement {
    let asking = match earlier {
        None | Some(Earlier::Stored) => return first,
        Some(Earlier::OnPhone) => false,
        Some(Earlier::Asking) => true,
    };
    let label = if asking {
        "Asking your phone…"
    } else {
        "Load earlier messages from your phone"
    };
    // Asking, it stays the same size, so the rows under it do not move.
    let control = Button::new("earlier-from-phone")
        .label(cx.tr(label))
        .variant(ButtonVariant::Secondary)
        .round()
        .on_click({
            let view = view.clone();
            move |_, _, cx| {
                let _ = view.update(cx, |view, cx| {
                    let pane = view.pane;
                    view.log.update(cx, |log, cx| log.go_back(pane, cx));
                });
            }
        });
    div()
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .child(div().pt_2().pb_1().child(control))
        .children(diag.map(|diag| div().pb_1().text_xs().child(diag)))
        .child(first)
        .into_any_element()
}
