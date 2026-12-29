//! Colored label pills over the chat list, a camera icon at their
//! left opening the all-chats media window: a dot in the label's color,
//! its name and how many unread messages its chats hold; clicking one
//! shows only its chats, the `+` makes a new label, and a right click
//! on a pill offers editing it, moving it left or right among the
//! pills (the arrangement is kept), or deleting it. A chat's own
//! labels are put on and taken off in the Labels submenu of its
//! right-click menu.
//! The labels themselves live in the chat list, synced with the
//! phone's lists; a synced pill says so in its tooltip.

use gpui::prelude::*;
use gpui::{
    Context, Div, EventEmitter, FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent,
    ScrollEvent, SharedString, Stateful, Window, div, px, rgb, svg,
};
use natizap_protocol::{ChatAction, ChatId};
use natizap_ui::theme::{ActiveTheme as _, LABEL_COLORS, Theme};
use natizap_ui::{AlertDialog, ButtonVariant, Icon, Menu, Tooltip, Tr as _, fill};

use super::ChatListView;
use super::menu::{ChatPopup, Submenu};
use crate::filters::Filter;
use crate::labels::{Label, MAX_LABELS};

/// The user asked for the all-chats media, links and docs window,
/// from the camera icon at the left of the label pills; the app
/// answers with the same window the rail's media button opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AllMediaRequested;

impl EventEmitter<AllMediaRequested> for ChatListView {}

/// How many label pills show at once; the rest scroll in. The same
/// eight as the total cap ([`MAX_LABELS`]): only a set from before
/// the cap, or the phone's, ever scrolls.
const VISIBLE_LABELS: usize = MAX_LABELS;

/// The first shown label, kept so the window of [`VISIBLE_LABELS`]
/// never runs past the end (and is the start while all fit).
fn label_window(offset: usize, total: usize) -> usize {
    offset.min(total.saturating_sub(VISIBLE_LABELS))
}

/// The label dialog, when open: making a label, or editing the one
/// called this.
#[derive(Debug, Clone)]
pub(super) enum LabelForm {
    New,
    Edit(String),
}

/// The color a label's dot is drawn in.
pub(super) fn dot_color(label: &Label) -> u32 {
    LABEL_COLORS
        .iter()
        .find(|(key, _)| *key == label.color)
        .map_or(LABEL_COLORS[0].1, |(_, color)| *color)
}

impl ChatListView {
    /// Unread messages in the chats carrying the label called `name`.
    fn label_unread(&self, name: &str, cx: &Context<Self>) -> u32 {
        let list = self.list.read(cx);
        list.rows()
            .iter()
            .chain(list.archived().iter())
            .filter(|row| {
                list.labels().carries(&row.addresses, name)
                    || list.labels().carries(std::slice::from_ref(&row.id), name)
            })
            .map(|row| row.unread)
            .sum()
    }

    /// The label pills and the `+` that makes a label, under the filter
    /// chips. At most eight labels show at once, each at its natural
    /// width so its name stays readable, wrapping onto the next line
    /// when the row is too narrow for them all: arrows, the wheel and
    /// dragging across the row scroll the rest into view.
    pub(super) fn label_pills(&self, theme: Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let active = self.active_label.clone();
        let labels = self.list.read(cx).labels().all.clone();
        let total = labels.len();
        let offset = label_window(self.label_offset, total);
        let shown = &labels[offset..(offset + VISIBLE_LABELS).min(total)];
        let scrolls = total > VISIBLE_LABELS;
        let arrow = |id: &'static str,
                     icon: Icon,
                     hint: &'static str,
                     step: isize,
                     enabled: bool,
                     cx: &mut Context<Self>| {
            div()
                .id(id)
                .flex_none()
                .mt(px(2.0))
                .size(px(24.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .when(enabled, |arrow| {
                    arrow
                        .cursor_pointer()
                        .hover(|arrow| arrow.bg(rgb(theme.raised)))
                })
                .tooltip(Tooltip::text(cx.tr(hint)))
                .on_click(cx.listener(move |view, _, _, cx| {
                    if enabled {
                        view.label_offset =
                            label_window(view.label_offset.saturating_add_signed(step), total);
                        cx.notify();
                    }
                }))
                .child(
                    svg()
                        .path(icon.path())
                        .size(px(14.0))
                        .text_color(rgb(if enabled { theme.muted } else { theme.line })),
                )
        };
        div()
            .id("label-pills")
            .px_3()
            .pt_2()
            .flex()
            .items_start()
            .gap_1()
            .on_scroll_wheel(cx.listener(move |view, event: &ScrollEvent, _, cx| {
                let delta = event.delta.pixel_delta(px(28.0));
                let amount = if delta.x.abs() > delta.y.abs() {
                    delta.x
                } else {
                    delta.y
                };
                // Wheel down/right brings later labels in.
                let step = if amount < px(0.0) {
                    1
                } else if amount > px(0.0) {
                    -1
                } else {
                    0
                };
                if step != 0 {
                    let next = label_window(view.label_offset.saturating_add_signed(step), total);
                    if next != view.label_offset {
                        view.label_offset = next;
                        cx.notify();
                    }
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, event: &MouseDownEvent, _, _| {
                    view.label_drag = Some((f32::from(event.position.x), view.label_offset, false));
                }),
            )
            .on_mouse_move(cx.listener(move |view, event: &MouseMoveEvent, _, cx| {
                if event.dragging()
                    && let Some((start, from, _)) = view.label_drag
                {
                    // Dragging left brings later labels in, a label
                    // roughly every pill's width.
                    let moved = start - f32::from(event.position.x);
                    let step = (moved / 56.0).round() as isize;
                    let next = label_window(from.saturating_add_signed(step), total);
                    view.label_drag = Some((start, from, moved.abs() > 6.0));
                    if next != view.label_offset {
                        view.label_offset = next;
                        cx.notify();
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|view, _, _, _| {
                    // Keep a moved drag's flag for the click that
                    // follows release; a plain press clears it.
                    if matches!(view.label_drag, Some((_, _, false))) {
                        view.label_drag = None;
                    }
                }),
            )
            .child(
                div()
                    .id("labels-media")
                    .flex_none()
                    .size(px(28.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .hover(|icon| icon.bg(rgb(theme.raised)))
                    .tooltip(Tooltip::text(cx.tr("Media, links and docs")))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(AllMediaRequested)))
                    .child(
                        svg()
                            .path(Icon::Camera.path())
                            .size(px(16.0))
                            .text_color(rgb(theme.muted)),
                    ),
            )
            .when(scrolls, |bar| {
                bar.child(arrow(
                    "labels-earlier",
                    Icon::ChevronLeft,
                    "Earlier labels",
                    -(VISIBLE_LABELS as isize / 2),
                    offset > 0,
                    cx,
                ))
            })
            .child(
                div()
                    .id("label-pills-row")
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .gap_1p5()
                    .children(shown.iter().map(|label| {
                        let name = label.name.clone();
                        let unread = self.label_unread(&name, cx);
                        let on = active.as_deref() == Some(name.as_str());
                        let (clicked, menued) = (name.clone(), name.clone());
                        div()
                            .id(SharedString::from(format!("label-{name}")))
                            // Natural width (a long name truncates
                            // at the cap): pills never shrink below
                            // their name, they wrap instead.
                            .flex_none()
                            .max_w(px(132.0))
                            .px_3()
                            .h(px(28.0))
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .rounded_full()
                            .border_1()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::MEDIUM)
                            .cursor_pointer()
                            .tooltip(Tooltip::text(cx.tr(if label.remote.is_some() {
                                "Synced with your phone · right click edits or moves the label"
                            } else {
                                "Right click edits or moves the label"
                            })))
                            .map(|pill| {
                                if on {
                                    pill.bg(rgb(theme.accent))
                                        .border_color(rgb(theme.accent))
                                        .text_color(rgb(theme.accent_ink))
                                } else {
                                    pill.border_color(rgb(theme.line))
                                        .text_color(rgb(theme.muted))
                                        .hover(|pill| pill.text_color(rgb(theme.text)))
                                }
                            })
                            .on_click(cx.listener(move |view, _, _, cx| {
                                // A drag that scrolled the row is not
                                // a click on the pill it ended over.
                                if matches!(view.label_drag, Some((_, _, true))) {
                                    view.label_drag = None;
                                    return;
                                }
                                view.active_label =
                                    if view.active_label.as_deref() == Some(&clicked) {
                                        None
                                    } else {
                                        Some(clicked.clone())
                                    };
                                cx.notify();
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |view, event: &MouseDownEvent, _, cx| {
                                    view.popup =
                                        Some(ChatPopup::LabelMenu(menued.clone(), event.position));
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .size(px(9.0))
                                    .flex_none()
                                    .rounded_full()
                                    .bg(rgb(dot_color(label))),
                            )
                            .child(div().min_w_0().truncate().child(name))
                            .when(unread > 0, |pill| {
                                pill.child(
                                    div()
                                        .flex_none()
                                        .px_1p5()
                                        .rounded_full()
                                        .bg(rgb(if on { theme.accent_ink } else { theme.accent }))
                                        .text_size(px(11.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(if on {
                                            theme.accent
                                        } else {
                                            theme.accent_ink
                                        }))
                                        .child(unread.to_string()),
                                )
                            })
                    })),
            )
            .when(scrolls, |bar| {
                bar.child(arrow(
                    "labels-more",
                    Icon::ChevronRight,
                    "More labels",
                    VISIBLE_LABELS as isize / 2,
                    offset + VISIBLE_LABELS < total,
                    cx,
                ))
            })
            .child(
                div()
                    .id("label-add")
                    .flex_none()
                    .size(px(28.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .text_size(px(17.0))
                    // At the cap the `+` dims and says why; pressing
                    // it still opens the dialog, which says the same.
                    .text_color(rgb(if total >= MAX_LABELS {
                        theme.line
                    } else {
                        theme.muted
                    }))
                    .hover(|plus| plus.text_color(rgb(theme.text)).bg(rgb(theme.raised)))
                    .tooltip(Tooltip::text(cx.tr(if total >= MAX_LABELS {
                        "Maximum 8 labels — delete one to add another"
                    } else {
                        "New label"
                    })))
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.new_label(None, window, cx);
                    }))
                    .child("+"),
            )
            .child(
                // The list's own menu (fix436): Mark all as read
                // lives here now, not in a row of its own over the
                // chats.
                div()
                    .id("chat-list-menu")
                    .flex_none()
                    .size(px(28.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .text_size(px(17.0))
                    .text_color(rgb(theme.muted))
                    .hover(|dots| dots.text_color(rgb(theme.text)).bg(rgb(theme.raised)))
                    .tooltip(Tooltip::text(cx.tr("More")))
                    .on_click(cx.listener(|view, event: &gpui::ClickEvent, _, cx| {
                        // A drag that scrolled the row is not a
                        // press on the dots it ended over.
                        if matches!(view.label_drag, Some((_, _, true))) {
                            view.label_drag = None;
                            return;
                        }
                        view.popup = Some(ChatPopup::ListMenu(event.position()));
                        cx.notify();
                    }))
                    .child("\u{22ee}"),
            )
    }

    /// The chats Mark all as read would clear: the ones shown now
    /// (current filter or label, search included) holding unread
    /// messages or marked unread.
    fn shown_unread(&self, cx: &gpui::App) -> Vec<crate::list::ChatRow> {
        self.shown_rows(cx)
            .into_iter()
            .filter(|row| row.unread > 0 || row.marked_unread)
            .collect()
    }

    /// What the shown chats are narrowed to, for the menu and the
    /// question: the label's name, the filter's, or all chats.
    fn shown_scope(&self, cx: &Context<Self>) -> String {
        if let Some(name) = &self.active_label {
            return name.clone();
        }
        cx.tr(match self.filter {
            Filter::All => "All",
            Filter::Unread => "Unread",
            Filter::Favorites => "Favorites",
            Filter::Groups => "Groups",
            Filter::FollowUps => "Follow-ups",
        })
        .to_owned()
    }

    /// The `⋮` menu beside the label `+` (fix436).
    pub(super) fn list_menu(&self, cx: &mut Context<Self>) -> Menu {
        let view = cx.weak_entity();
        let count = self.shown_unread(cx).len();
        let label = fill(
            cx.tr("Mark all as read ({count} in {scope})"),
            &[
                ("count", &count.to_string()),
                ("scope", &self.shown_scope(cx)),
            ],
        );
        let menu = Menu::new().on_dismiss({
            let view = view.clone();
            move |_, cx| {
                let _ = view.update(cx, ChatListView::close_popup);
            }
        });
        if count == 0 {
            menu.disabled_action(Icon::Checks, label)
        } else {
            menu.action(Icon::Checks, label, move |_, cx| {
                let _ = view.update(cx, |view, cx| {
                    view.popup = Some(ChatPopup::MarkAllRead);
                    cx.notify();
                });
            })
        }
    }

    /// Asking before every shown unread chat is marked read, naming
    /// how many and in which filter or label (fix436).
    pub(super) fn mark_all_read_dialog(&self, cx: &mut Context<Self>) -> AlertDialog {
        let view = cx.weak_entity();
        let close = {
            let view = view.clone();
            move |_: &mut Window, cx: &mut gpui::App| {
                let _ = view.update(cx, ChatListView::close_popup);
            }
        };
        let count = self.shown_unread(cx).len().to_string();
        let scope = self.shown_scope(cx);
        AlertDialog::new(cx.tr("Mark all as read?"), close.clone())
            .description(fill(
                cx.tr("{count} chats in {scope} will be marked read."),
                &[("count", &count), ("scope", &scope)],
            ))
            .action(cx.tr("Cancel"), ButtonVariant::Ghost, close)
            .action(
                cx.tr("Mark all as read"),
                ButtonVariant::Primary,
                move |_, cx| {
                    let _ = view.update(cx, |view, cx| {
                        view.popup = None;
                        let rows = view.shown_unread(cx);
                        let list = view.list.read(cx);
                        for row in &rows {
                            list.act(row, ChatAction::MarkRead(true), cx);
                        }
                        cx.notify();
                    });
                },
            )
    }

    /// Opens the dialog making a label, to go on `for_chat` when it was
    /// asked for from that chat's menu.
    fn new_label(&mut self, for_chat: Option<ChatId>, window: &mut Window, cx: &mut Context<Self>) {
        self.label_form = Some(LabelForm::New);
        self.label_for = for_chat;
        self.label_bad = false;
        self.label_input
            .update(cx, |input, cx| input.set_text("", window, cx));
        cx.notify();
    }

    /// Opens the dialog editing the label called `name`, its name and
    /// color already in place.
    fn edit_label(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(color) = self
            .list
            .read(cx)
            .labels()
            .get(name)
            .map(|label| label.color)
        else {
            return;
        };
        self.label_color = color;
        self.label_form = Some(LabelForm::Edit(name.to_owned()));
        self.label_for = None;
        self.label_bad = false;
        self.label_input
            .update(cx, |input, cx| input.set_text(name, window, cx));
        cx.notify();
    }

    /// Making or editing a label: its name, and the color its dot wears.
    pub(super) fn label_dialog(&self, cx: &mut Context<Self>) -> Option<AlertDialog> {
        let form = self.label_form.clone()?;
        let theme = *cx.theme();
        let view = cx.weak_entity();
        let close = {
            let view = view.clone();
            move |_: &mut Window, cx: &mut gpui::App| {
                let _ = view.update(cx, |view, cx| {
                    view.label_form = None;
                    view.label_for = None;
                    cx.notify();
                });
            }
        };
        let (title, hint, answer) = match &form {
            LabelForm::New => (
                "New label",
                "Then put it on chats from their right-click menu.",
                "Create",
            ),
            LabelForm::Edit(_) => ("Edit label", "Rename it, or pick another color.", "Save"),
        };
        // At the total cap a new label is refused whatever name is
        // typed, so the dialog says that from the start instead of
        // blaming the name; editing is never capped.
        let full = matches!(form, LabelForm::New) && !self.list.read(cx).labels().can_add();
        let hint = if full {
            "Maximum 8 labels. Delete one before adding another."
        } else if self.label_bad {
            "That name is taken, or empty. Pick another."
        } else {
            hint
        };
        let chosen = self.label_color;
        let dialog = AlertDialog::new(cx.tr(title), close.clone())
            .body(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .px_3()
                            .h(px(36.0))
                            .flex()
                            .items_center()
                            .rounded_full()
                            .bg(rgb(theme.raised))
                            .text_size(px(14.0))
                            .child(div().flex_1().min_w_0().child(self.label_input.clone())),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .px_1()
                            .children(LABEL_COLORS.iter().map(|(key, color)| {
                                let key = *key;
                                div()
                                    .id(SharedString::from(format!("label-color-{key}")))
                                    .size(px(24.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_full()
                                    .cursor_pointer()
                                    .when(chosen == key, |dot| {
                                        dot.border_2().border_color(rgb(theme.text))
                                    })
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        view.label_color = key;
                                        cx.notify();
                                    }))
                                    .child(div().size(px(15.0)).rounded_full().bg(rgb(*color)))
                            })),
                    )
                    .child(
                        div()
                            .px_2()
                            .text_size(px(12.5))
                            .text_color(rgb(if self.label_bad || full {
                                theme.alert
                            } else {
                                theme.muted
                            }))
                            .child(cx.tr(hint)),
                    ),
            )
            .action(cx.tr("Cancel"), ButtonVariant::Ghost, close);
        // Editing can also delete the label, asking first.
        let dialog = match &form {
            LabelForm::New => dialog,
            LabelForm::Edit(name) => {
                let (view, name) = (view.clone(), name.clone());
                dialog.action(
                    cx.tr("Delete label"),
                    ButtonVariant::Danger,
                    move |_, cx| {
                        let _ = view.update(cx, |view, cx| {
                            view.label_form = None;
                            view.label_for = None;
                            view.popup = Some(ChatPopup::DeleteLabel(name.clone()));
                            cx.notify();
                        });
                    },
                )
            }
        };
        Some(
            dialog.action(cx.tr(answer), ButtonVariant::Primary, move |_, cx| {
                let _ = view.update(cx, |view, cx| {
                    let name = view.label_input.read(cx).text().to_owned();
                    let list = view.list.clone();
                    let done = match &form {
                        LabelForm::New => {
                            let for_chat = view.label_for.clone();
                            let made = list.update(cx, |list, cx| {
                                list.add_label(&name, view.label_color, for_chat, cx)
                            });
                            // Made from a chat's menu, it goes on that
                            // chat; made from the pills, its chats show.
                            if made && view.label_for.is_none() {
                                view.active_label = Some(name.trim().to_owned());
                                // Show the new pill, at the row's end.
                                let total = list.read(cx).labels().all.len();
                                view.label_offset = label_window(total, total);
                            }
                            made
                        }
                        LabelForm::Edit(old) => {
                            let renamed = list.update(cx, |list, cx| {
                                list.rename_label(old, &name, view.label_color, cx)
                            });
                            if renamed && view.active_label.as_deref() == Some(old.as_str()) {
                                view.active_label = Some(name.trim().to_owned());
                            }
                            renamed
                        }
                    };
                    if done {
                        view.label_form = None;
                        view.label_for = None;
                        view.label_bad = false;
                    } else {
                        view.label_bad = true;
                    }
                    cx.notify();
                });
            }),
        )
    }

    /// A menu that goes away when the user presses outside it.
    fn dismissable_menu(&self, cx: &mut Context<Self>) -> Menu {
        let view = cx.weak_entity();
        Menu::new().on_dismiss(move |_, cx| {
            let _ = view.update(cx, ChatListView::close_popup);
        })
    }

    /// The Labels submenu of a chat's menu: every label, ticked while
    /// the chat carries it. Picking one puts it on or takes it off and
    /// leaves the flyout and the menu open, so several can be set at once.
    pub(super) fn labels_menu(&self, row: &crate::list::ChatRow, cx: &mut Context<Self>) -> Menu {
        // No dismiss of its own: it flies out beside the chat's menu,
        // and pressing outside the pair closes both.
        let mut menu = Menu::new();
        let labels = self.list.read(cx).labels().all.clone();
        for label in &labels {
            let on = self
                .list
                .read(cx)
                .labels()
                .carries(&row.addresses, &label.name)
                || self
                    .list
                    .read(cx)
                    .labels()
                    .carries(std::slice::from_ref(&row.id), &label.name);
            let text = if on {
                format!("✓ {}", label.name)
            } else {
                label.name.clone()
            };
            let (addresses, id, name) = (row.addresses.clone(), row.id.clone(), label.name.clone());
            let view = cx.weak_entity();
            menu = menu.action(Icon::Star, text, move |_, cx| {
                let _ = view.update(cx, |view, cx| {
                    let list = view.list.clone();
                    list.update(cx, |list, cx| {
                        list.toggle_label(&addresses, &id, &name, cx);
                    });
                    cx.notify();
                });
            });
        }
        if !labels.is_empty() {
            let view = cx.weak_entity();
            menu = menu
                .separator()
                .action(Icon::Edit, cx.tr("Edit labels"), move |_, cx| {
                    // The picker takes the Labels flyout's place beside
                    // the menu, which stays showing.
                    let _ = view.update(cx, |view, cx| {
                        view.open_submenu(Submenu::EditLabels, cx);
                    });
                });
        }
        let (view, chat) = (cx.weak_entity(), row.id.clone());
        menu.action(Icon::Plus, cx.tr("New label"), move |window, cx| {
            let _ = view.update(cx, |view, cx| {
                view.popup = None;
                view.new_label(Some(chat.clone()), window, cx);
            });
        })
    }

    /// The labels, to pick the one to edit (and, in its dialog, delete).
    pub(super) fn labels_edit_menu(&self, cx: &mut Context<Self>) -> Menu {
        let mut menu = Menu::new();
        let labels = self.list.read(cx).labels().all.clone();
        for label in &labels {
            let (view, name) = (cx.weak_entity(), label.name.clone());
            menu = menu.action(Icon::Edit, label.name.clone(), move |window, cx| {
                let _ = view.update(cx, |view, cx| {
                    view.popup = None;
                    view.edit_label(&name, window, cx);
                });
            });
        }
        menu
    }

    /// What a right click on a label's pill offers.
    pub(super) fn label_pill_menu(&self, name: String, cx: &mut Context<Self>) -> Menu {
        let view = cx.weak_entity();
        let editing = {
            let (view, name) = (view.clone(), name.clone());
            move |window: &mut Window, cx: &mut gpui::App| {
                let _ = view.update(cx, |view, cx| {
                    view.popup = None;
                    view.edit_label(&name, window, cx);
                });
            }
        };
        // Where the pill sits decides which moves are offered: the
        // first label cannot go left, the last cannot go right.
        let (at, total) = {
            let labels = &self.list.read(cx).labels().all;
            (
                labels.iter().position(|label| label.name == name),
                labels.len(),
            )
        };
        let menu = self
            .dismissable_menu(cx)
            .action(Icon::Edit, cx.tr("Edit label"), editing);
        let menu = match at {
            Some(0) | None => menu.disabled_action(Icon::ChevronLeft, cx.tr("Move left")),
            Some(_) => {
                let (view, name) = (view.clone(), name.clone());
                menu.action(Icon::ChevronLeft, cx.tr("Move left"), move |_, cx| {
                    let _ = view.update(cx, |view, cx| {
                        view.popup = None;
                        let list = view.list.clone();
                        list.update(cx, |list, cx| list.move_label(&name, -1, cx));
                        cx.notify();
                    });
                })
            }
        };
        let menu = match at {
            Some(at) if at + 1 < total => {
                let (view, name) = (view.clone(), name.clone());
                menu.action(Icon::ChevronRight, cx.tr("Move right"), move |_, cx| {
                    let _ = view.update(cx, |view, cx| {
                        view.popup = None;
                        let list = view.list.clone();
                        list.update(cx, |list, cx| list.move_label(&name, 1, cx));
                        cx.notify();
                    });
                })
            }
            _ => menu.disabled_action(Icon::ChevronRight, cx.tr("Move right")),
        };
        menu.danger(Icon::Trash, cx.tr("Delete label"), move |_, cx| {
            let _ = view.update(cx, |view, cx| {
                view.popup = Some(ChatPopup::DeleteLabel(name.clone()));
                cx.notify();
            });
        })
    }

    /// Asking before a label goes, with every assignment of it.
    pub(super) fn delete_label_dialog(&self, name: String, cx: &mut Context<Self>) -> AlertDialog {
        let view = cx.weak_entity();
        let close = {
            let view = view.clone();
            move |_: &mut Window, cx: &mut gpui::App| {
                let _ = view.update(cx, ChatListView::close_popup);
            }
        };
        AlertDialog::new(
            fill(cx.tr("Delete the label {name}?"), &[("name", &name)]),
            close.clone(),
        )
        .description(cx.tr("Chats keep everything else; only the label goes."))
        .action(cx.tr("Cancel"), ButtonVariant::Ghost, close)
        .action(
            cx.tr("Delete label"),
            ButtonVariant::Danger,
            move |_, cx| {
                let _ = view.update(cx, |view, cx| {
                    view.popup = None;
                    let list = view.list.clone();
                    list.update(cx, |list, cx| list.remove_label(&name, cx));
                    if view.active_label.as_deref() == Some(name.as_str()) {
                        view.active_label = None;
                    }
                    cx.notify();
                });
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{VISIBLE_LABELS, label_window};

    #[test]
    fn at_most_eight_labels_show_and_the_rest_scroll() {
        assert_eq!(VISIBLE_LABELS, 8);
        // All fit: no scrolling, always from the start.
        assert_eq!(label_window(0, 8), 0);
        assert_eq!(label_window(3, 8), 0);
        assert_eq!(label_window(3, 4), 0);
        // More than eight: the window moves, never past the end.
        assert_eq!(label_window(0, 12), 0);
        assert_eq!(label_window(2, 12), 2);
        assert_eq!(label_window(4, 12), 4);
        assert_eq!(label_window(9, 12), 4);
        assert_eq!(label_window(usize::MAX, 12), 4);
    }
}
