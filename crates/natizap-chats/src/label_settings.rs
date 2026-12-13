//! The labels' section of the settings window: whether they sync
//! with the phone's lists, and sending them there now.

use gpui::prelude::*;
use gpui::{Context, Entity, Window, div, px, rgb};
use natizap_ui::theme::{ActiveTheme as _, Theme};
use natizap_ui::{Button, ButtonVariant, Switch, Tr as _, fill};

use crate::list::ChatList;

/// Shows and changes whether `list`'s labels sync with the phone.
pub struct LabelSettings {
    list: Entity<ChatList>,
}

impl std::fmt::Debug for LabelSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LabelSettings").finish_non_exhaustive()
    }
}

impl LabelSettings {
    /// Shows and changes the label sync of `list`.
    pub fn new(list: Entity<ChatList>, cx: &mut Context<Self>) -> Self {
        cx.observe(&list, |_, _, cx| cx.notify()).detach();
        Self { list }
    }
}

impl Render for LabelSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme: Theme = *cx.theme();
        let (on, (total, synced), sync_error) = {
            let list = self.list.read(cx);
            (
                list.label_sync(),
                list.label_counts(),
                list.label_sync_error().map(str::to_owned),
            )
        };
        let counts: gpui::SharedString = fill(
            cx.tr("{synced} of {total} labels are on the phone"),
            &[
                ("synced", &synced.to_string()),
                ("total", &total.to_string()),
            ],
        )
        .into();
        let (toggling, sending) = (self.list.clone(), self.list.clone());
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_5()
                    .py_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(cx.tr("Sync labels with phone"))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(rgb(theme.muted))
                                    .child(cx.tr("The phone's lists show here, and labels made, \
                                         renamed, deleted or put on chats here go to the \
                                         phone. Off, labels stay on this computer. The \
                                         phone's built-in lists (Unread, Favorites, \
                                         Groups) are not labels here.")),
                            )
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(rgb(theme.muted))
                                    .child(counts),
                            ),
                    )
                    .child(Switch::new("label-sync", on).on_toggle(move |on, _, cx| {
                        toggling.update(cx, |list, cx| list.set_label_sync(on, cx));
                    })),
            )
            .when(on && sync_error.is_some(), |page| {
                let why: gpui::SharedString = fill(
                    cx.tr(
                        "A label change did not reach the phone: {error}. It is kept \
                         here; send the labels again to retry.",
                    ),
                    &[("error", sync_error.as_deref().unwrap_or_default())],
                )
                .into();
                page.child(
                    div()
                        .px_5()
                        .pb_2()
                        .text_size(px(12.5))
                        .text_color(rgb(theme.alert))
                        .child(why),
                )
            })
            .when(on, |page| {
                page.child(
                    div().px_5().pb_3().child(
                        Button::new("send-labels")
                            .label(cx.tr("Send labels to phone now"))
                            .variant(ButtonVariant::Secondary)
                            .on_click(move |_, _, cx| {
                                sending.update(cx, ChatList::send_labels_to_phone);
                            }),
                    ),
                )
            })
    }
}
