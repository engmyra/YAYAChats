//! How notes and follow-ups look in a contact's profile: what is kept,
//! and the form that changes it.

use chrono::{Local, TimeZone as _};
use gpui::prelude::*;
use gpui::{Context, Div, Entity, FontWeight, div, px, rgb};
use natizap_ui::theme::{ActiveTheme as _, LABEL_COLORS, Theme};
use natizap_ui::{
    Button, ButtonSize, ButtonVariant, DateTimePicker, Icon, TextInput, Tr as _, fill, separator,
};

use super::{ContactNotesExportRequested, ContactTag, Editing};
use crate::panel::ProfilePanel;

impl ProfilePanel {
    /// Notes, tags, company/role/site and the follow-up, kept on this
    /// computer only, for a group (under its JID) as for a contact.
    /// `None` only for yourself.
    pub(crate) fn crm_section(&self, cx: &mut Context<Self>) -> Option<Div> {
        if self.own {
            return None;
        }
        let theme = *cx.theme();
        let editing = self.crm.editing.is_some();
        let mut section = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().w_full().py_2().child(separator(theme)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(cx.tr("Notes & follow-up")),
                    )
                    .when(!editing, |head| {
                        head.child(
                            Button::new("edit-notes")
                                .icon(Icon::Edit)
                                .label(cx.tr(if self.crm.notes.is_some() {
                                    "Edit"
                                } else {
                                    "Add"
                                }))
                                .variant(ButtonVariant::Ghost)
                                .size(ButtonSize::Small)
                                .on_click(cx.listener(|panel, _, window, cx| {
                                    panel.start_editing_notes(window, cx);
                                })),
                        )
                    }),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("Kept on this computer only; not synced to your phone.")),
            );
        section = match &self.crm.editing {
            Some(editing) => section.child(self.notes_form(editing, theme, cx)),
            None => section.child(self.notes_shown(theme, cx)),
        };
        Some(section)
    }

    /// What is kept, or that nothing is yet.
    fn notes_shown(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let Some(notes) = &self.crm.notes else {
            return div()
                .py_1()
                .text_size(px(13.5))
                .text_color(rgb(theme.muted))
                .child(cx.tr("No notes yet."));
        };
        let mut shown = div().flex().flex_col().gap_2();
        if !notes.tags.is_empty() {
            shown = shown.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1p5()
                    .children(notes.tags.iter().map(|tag| tag_pill(tag, theme))),
            );
        }
        if !notes.notes.is_empty() {
            shown = shown.child(div().text_size(px(14.0)).child(notes.notes.clone()));
        }
        for (label, value) in [
            ("Company", &notes.company),
            ("Role", &notes.role),
            ("Site", &notes.site),
        ] {
            if !value.is_empty() {
                shown = shown.child(line(cx.tr(label), value, theme));
            }
        }
        if let Some(at) = notes.follow_up_at {
            shown = shown.child(line(cx.tr("Follow up"), &date(at), theme));
        }
        if let Some(days) = notes.no_reply_days {
            let waiting = notes
                .last_outgoing_at
                .map(|at| fill(cx.tr("waiting since {date}"), &[("date", &date(at))]));
            shown = shown.child(line(
                cx.tr("Remind if no reply"),
                &fill(cx.tr("in {days} days"), &[("days", &days.to_string())]),
                theme,
            ));
            if let Some(waiting) = waiting {
                shown = shown.child(
                    div()
                        .text_size(px(12.5))
                        .text_color(rgb(theme.muted))
                        .child(waiting),
                );
            }
        }
        shown.child(
            div().pt_1().child(
                Button::new("export-notes")
                    .icon(Icon::Download)
                    .label(cx.tr("Export notes (CSV)"))
                    .variant(ButtonVariant::Ghost)
                    .size(ButtonSize::Small)
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.emit(ContactNotesExportRequested);
                    })),
            ),
        )
    }

    /// The form: a field per line, tags with their colors, the
    /// follow-up date picker and the no-reply choices.
    fn notes_form(&self, editing: &Editing, theme: Theme, cx: &mut Context<Self>) -> Div {
        let mut form = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(field(cx.tr("Notes"), &editing.notes, theme))
            .child(field(cx.tr("Company"), &editing.company, theme))
            .child(field(cx.tr("Role"), &editing.role, theme))
            .child(field(cx.tr("Site"), &editing.site, theme))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(label(cx.tr("Tags"), theme))
                    .when(!editing.tags.is_empty(), |tags| {
                        tags.child(div().flex().flex_wrap().gap_1p5().children(
                            editing.tags.iter().enumerate().map(|(index, tag)| {
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(tag_pill(tag, theme))
                                    .child(
                                        Button::new(("remove-tag", index))
                                            .icon(Icon::Close)
                                            .variant(ButtonVariant::Ghost)
                                            .size(ButtonSize::Small)
                                            .round()
                                            .tooltip(cx.tr("Remove tag"))
                                            .on_click(cx.listener(move |panel, _, _, cx| {
                                                if let Some(editing) = &mut panel.crm.editing
                                                    && index < editing.tags.len()
                                                {
                                                    editing.tags.remove(index);
                                                }
                                                cx.notify();
                                            })),
                                    )
                            }),
                        ))
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(input_box(&editing.tag_name, theme)),
                            )
                            .child(
                                Button::new("add-tag")
                                    .label(cx.tr("Add tag"))
                                    .variant(ButtonVariant::Secondary)
                                    .size(ButtonSize::Small)
                                    .on_click(cx.listener(|panel, _, _, cx| panel.add_tag(cx))),
                            ),
                    )
                    .child(color_dots(editing.tag_color, theme, cx)),
            )
            .child(self.follow_up_form(editing, theme, cx));
        form = form.child(
            div()
                .flex()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("cancel-notes")
                        .label(cx.tr("Cancel"))
                        .variant(ButtonVariant::Ghost)
                        .size(ButtonSize::Small)
                        .on_click(cx.listener(|panel, _, _, cx| {
                            panel.crm.editing = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("save-notes")
                        .label(cx.tr("Save"))
                        .size(ButtonSize::Small)
                        .on_click(cx.listener(|panel, _, _, cx| panel.save_notes(cx))),
                ),
        );
        form
    }

    /// The follow-up half of the form: a picked date, and the
    /// no-reply timer's choices.
    fn follow_up_form(&self, editing: &Editing, theme: Theme, cx: &mut Context<Self>) -> Div {
        let picked = editing
            .picker
            .as_ref()
            .and_then(|picker| picker.read(cx).timestamp())
            .or(editing.follow_up_at);
        let mut form = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(label(cx.tr("Follow up on"), theme))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("pick-follow-up")
                            .icon(Icon::Calendar)
                            .label(match picked {
                                Some(at) => date(at),
                                None => cx.tr("Pick a date").to_owned(),
                            })
                            .variant(ButtonVariant::Secondary)
                            .size(ButtonSize::Small)
                            .on_click(cx.listener(|panel, _, _, cx| {
                                if let Some(editing) = &mut panel.crm.editing {
                                    if editing.picker.is_some() {
                                        editing.picker = None;
                                    } else {
                                        let at = editing
                                            .follow_up_at
                                            .and_then(|at| Local.timestamp_opt(at, 0).single())
                                            .map_or_else(
                                                || {
                                                    Local::now().naive_local()
                                                        + chrono::Duration::days(1)
                                                },
                                                |at| at.naive_local(),
                                            );
                                        editing.picker = Some(cx.new(|_| DateTimePicker::new(at)));
                                    }
                                }
                                cx.notify();
                            })),
                    )
                    .when(picked.is_some(), |row| {
                        row.child(
                            Button::new("clear-follow-up")
                                .label(cx.tr("Clear date"))
                                .variant(ButtonVariant::Ghost)
                                .size(ButtonSize::Small)
                                .on_click(cx.listener(|panel, _, _, cx| {
                                    if let Some(editing) = &mut panel.crm.editing {
                                        editing.follow_up_at = None;
                                        editing.picker = None;
                                    }
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .children(editing.picker.clone())
            .child(label(cx.tr("Remind if no reply in"), theme))
            .child(no_reply_chips(editing, theme, cx));
        if editing.custom {
            form = form.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(px(90.0))
                            .child(input_box(&editing.custom_days, theme)),
                    )
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(rgb(theme.muted))
                            .child(cx.tr("days after my last message")),
                    ),
            );
        }
        form.child(
            div()
                .text_size(px(12.0))
                .text_color(rgb(theme.muted))
                .child(cx.tr(
                    "The timer counts from my last outgoing message to this chat \
                     and stops when they reply.",
                )),
        )
    }
}

/// The no-reply choices: off, 1, 3 or 7 days, or a count of my own.
fn no_reply_chips(editing: &Editing, _theme: Theme, cx: &mut Context<ProfilePanel>) -> Div {
    let choices: [(Option<u32>, bool, &str); 5] = [
        (None, false, "Off"),
        (Some(1), false, "1 day"),
        (Some(3), false, "3 days"),
        (Some(7), false, "7 days"),
        (editing.no_reply, true, "Custom"),
    ];
    div()
        .flex()
        .flex_wrap()
        .gap_1p5()
        .children(
            choices
                .into_iter()
                .enumerate()
                .map(|(index, (days, custom, text))| {
                    let on = editing.custom == custom && (custom || editing.no_reply == days);
                    Button::new(("no-reply", index))
                        .label(cx.tr(text))
                        .variant(if on {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Secondary
                        })
                        .size(ButtonSize::Small)
                        .on_click(cx.listener(move |panel, _, _, cx| {
                            if let Some(editing) = &mut panel.crm.editing {
                                editing.custom = custom;
                                if !custom {
                                    editing.no_reply = days;
                                }
                            }
                            cx.notify();
                        }))
                }),
        )
}

/// The label colors as dots; the chosen one is ringed.
fn color_dots(chosen: &'static str, theme: Theme, cx: &mut Context<ProfilePanel>) -> Div {
    div().flex().gap_1p5().children(
        LABEL_COLORS
            .iter()
            .enumerate()
            .map(|(index, (key, color))| {
                let key = *key;
                div()
                    .id(("tag-color", index))
                    .size(px(20.0))
                    .rounded_full()
                    .bg(rgb(*color))
                    .cursor_pointer()
                    .when(key == chosen, |dot| {
                        dot.border_2().border_color(rgb(theme.text))
                    })
                    .on_click(cx.listener(move |panel, _, _, cx| {
                        if let Some(editing) = &mut panel.crm.editing {
                            editing.tag_color = key;
                        }
                        cx.notify();
                    }))
            }),
    )
}

fn tag_pill(tag: &ContactTag, theme: Theme) -> Div {
    let color = LABEL_COLORS
        .iter()
        .find(|(key, _)| *key == tag.color)
        .map_or(LABEL_COLORS[0].1, |(_, color)| *color);
    div()
        .flex()
        .items_center()
        .gap_1p5()
        .px_2()
        .py_0p5()
        .rounded_full()
        .bg(rgb(theme.raised))
        .text_size(px(12.5))
        .child(div().size(px(8.0)).rounded_full().bg(rgb(color)))
        .child(tag.name.clone())
}

fn label(text: &str, theme: Theme) -> Div {
    div()
        .text_size(px(12.5))
        .text_color(rgb(theme.muted))
        .child(text.to_owned())
}

fn field(text: &str, input: &Entity<TextInput>, theme: Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(label(text, theme))
        .child(input_box(input, theme))
}

fn input_box(input: &Entity<TextInput>, theme: Theme) -> Div {
    div()
        .w_full()
        .px_3()
        .py_2()
        .rounded_lg()
        .bg(rgb(theme.raised))
        .child(input.clone())
}

fn line(label: &str, value: &str, theme: Theme) -> Div {
    div()
        .flex()
        .gap_2()
        .text_size(px(13.5))
        .child(
            div()
                .w(px(110.0))
                .flex_none()
                .text_color(rgb(theme.muted))
                .child(label.to_owned()),
        )
        .child(div().flex_1().min_w_0().child(value.to_owned()))
}

fn date(at: i64) -> String {
    Local
        .timestamp_opt(at, 0)
        .single()
        .map(|at| at.format("%d/%m/%Y %H:%M").to_string())
        .unwrap_or_default()
}
