//! How group tools look in a group's profile: the export, the
//! inactive members and adding in bulk, for admins; for anyone else,
//! why they are not theirs to use.

use chrono::{Local, TimeZone as _};
use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Div, FontWeight, Window, div, px, rgb};
use natizap_ui::theme::{ActiveTheme as _, Theme};
use natizap_ui::{
    AlertDialog, Button, ButtonSize, ButtonVariant, Icon, TextInput, Tr as _, fill, separator,
};

use super::{Bulk, Export, Inactive};
use crate::members::listed;
use crate::panel::ProfilePanel;
use crate::sections::row;

/// Inactive members listed at most, so a huge group stays readable.
const MOST_INACTIVE: usize = 100;
const DAY: i64 = 24 * 60 * 60;

impl ProfilePanel {
    /// Export, inactive members and bulk adding, for an admin; a
    /// clear word for anyone else. `None` until the group is read.
    pub(crate) fn group_tools(&self, cx: &mut Context<Self>) -> Option<Div> {
        let group = self.group.clone()?;
        let theme = *cx.theme();
        let mut section = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().w_full().py_2().child(separator(theme)))
            .child(
                div()
                    .text_size(px(13.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(cx.tr("Group tools")),
            );
        if !group.own_admin {
            return Some(
                section
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(rgb(theme.muted))
                            .child(cx.tr("Only group admins can export the member list, see \
                                 inactive members or add members in bulk.")),
                    )
                    .child(
                        div()
                            .opacity(0.45)
                            .flex()
                            .flex_col()
                            .child(row(Icon::Download, cx.tr("Export members (CSV)"), theme))
                            .child(row(Icon::Copy, cx.tr("Copy numbers"), theme))
                            .child(row(Icon::Clock, cx.tr("Inactive members"), theme))
                            .child(row(Icon::Plus, cx.tr("Add members in bulk"), theme)),
                    ),
            );
        }
        section = section
            .child(self.export_row(
                "export-members",
                Icon::Download,
                cx.tr("Export members (CSV)"),
                theme,
                cx,
                |panel, cx| panel.export_members(Export::All, cx),
            ))
            .child(self.export_row(
                "export-members-saved",
                Icon::Download,
                cx.tr("Export saved contacts (CSV)"),
                theme,
                cx,
                |panel, cx| panel.export_members(Export::Saved, cx),
            ))
            .child(self.export_row(
                "export-members-unsaved",
                Icon::Download,
                cx.tr("Export unsaved contacts (CSV)"),
                theme,
                cx,
                |panel, cx| panel.export_members(Export::Unsaved, cx),
            ))
            .child(self.export_row(
                "copy-numbers",
                Icon::Copy,
                cx.tr("Copy numbers"),
                theme,
                cx,
                |panel, cx| panel.copy_numbers(Export::All, cx),
            ))
            .child(self.export_row(
                "copy-numbers-unsaved",
                Icon::Copy,
                cx.tr("Copy unsaved numbers"),
                theme,
                cx,
                |panel, cx| panel.copy_numbers(Export::Unsaved, cx),
            ))
            .child(self.inactive_section(theme, cx))
            .child(self.bulk_section(theme, cx));
        if let Some(note) = &self.tools.note {
            section = section.child(
                div()
                    .px_2()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(note.clone()),
            );
        }
        if !self.tools.failures.is_empty() {
            section = section.child(
                div()
                    .px_2()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.alert))
                            .child(cx.tr("Could not be added:")),
                    )
                    .children(self.tools.failures.iter().map(|(number, reason)| {
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(theme.muted))
                            .child(format!("{number} — {reason}"))
                    })),
            );
        }
        Some(section)
    }

    /// One group-tools action row, pressed to run `action`.
    fn export_row(
        &self,
        id: &'static str,
        icon: Icon,
        label: &'static str,
        theme: Theme,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> gpui::Stateful<Div> {
        row(icon, label, theme)
            .id(id)
            .cursor_pointer()
            .hover(|row| row.bg(rgb(theme.raised)))
            .on_click(cx.listener(move |panel, _, _, cx| action(panel, cx)))
    }

    /// Who has not written lately, by the history on this computer.
    fn inactive_section(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let choices: [(Inactive, &str); 3] = [
            (Inactive::Days(30), "30 days"),
            (Inactive::Days(90), "90 days"),
            (Inactive::Never, "Never wrote"),
        ];
        let mut section =
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(row(Icon::Clock, cx.tr("Inactive members"), theme))
                .child(
                    div()
                        .px_2()
                        .text_size(px(12.0))
                        .text_color(rgb(theme.muted))
                        .child(cx.tr("Based only on the message history on this computer: \
                         someone who wrote before it linked, or in history \
                         never loaded here, looks inactive.")),
                )
                .child(
                    div()
                        .px_2()
                        .flex()
                        .gap_1p5()
                        .children(choices.into_iter().enumerate().map(
                            |(index, (choice, text))| {
                                let on = self.tools.inactive == Some(choice);
                                Button::new(("inactive", index))
                                    .label(cx.tr(text))
                                    .variant(if on {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Secondary
                                    })
                                    .size(ButtonSize::Small)
                                    .on_click(cx.listener(move |panel, _, _, cx| {
                                        panel.tools.inactive = if on { None } else { Some(choice) };
                                        cx.notify();
                                    }))
                            },
                        )),
                );
        if let Some(choice) = self.tools.inactive {
            section = section.child(self.inactive_list(choice, theme, cx));
        }
        section
    }

    fn inactive_list(&self, choice: Inactive, theme: Theme, cx: &mut Context<Self>) -> Div {
        let (Some(group), Some(last_active)) = (&self.group, &self.tools.last_active) else {
            return div()
                .px_2()
                .text_size(px(13.0))
                .text_color(rgb(theme.muted))
                .child(cx.tr("Reading the history on this computer…"));
        };
        let now = Local::now().timestamp();
        let mut inactive: Vec<(String, Option<String>, Option<i64>)> =
            listed(&group.members, &self.names, |address| {
                self.protocol.read(cx).is_own(address)
            })
            .into_iter()
            .filter(|member| !member.own)
            .filter_map(|member| {
                let last = [Some(&member.address), Some(&member.profile)]
                    .into_iter()
                    .flatten()
                    .filter_map(|address| last_active.get(address).copied())
                    .max();
                let quiet = match choice {
                    Inactive::Days(days) => last.is_none_or(|at| at < now - i64::from(days) * DAY),
                    Inactive::Never => last.is_none(),
                };
                quiet.then(|| {
                    (
                        member.name.trim_start_matches("~ ").to_owned(),
                        member.phone.clone().or_else(|| member.number.clone()),
                        last,
                    )
                })
            })
            .collect();
        // Never wrote first, then the longest quiet.
        inactive.sort_by_key(|(_, _, last)| last.unwrap_or(i64::MIN));
        if inactive.is_empty() {
            return div()
                .px_2()
                .text_size(px(13.0))
                .text_color(rgb(theme.muted))
                .child(cx.tr("Nobody is inactive by this measure."));
        }
        let total = inactive.len();
        let mut list = div().px_2().flex().flex_col().gap_1().child(
            div()
                .text_size(px(12.5))
                .text_color(rgb(theme.muted))
                .child(fill(
                    cx.tr("{count} inactive members"),
                    &[("count", &total.to_string())],
                )),
        );
        for (name, number, last) in inactive.into_iter().take(MOST_INACTIVE) {
            let when = last.map_or_else(
                || {
                    cx.tr("No messages in the history on this computer")
                        .to_owned()
                },
                |at| fill(cx.tr("Last wrote {date}"), &[("date", &date(at))]),
            );
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .py_1()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().truncate().text_size(px(13.5)).child(name))
                            .children(number.map(|number| {
                                div()
                                    .text_size(px(12.0))
                                    .text_color(rgb(theme.muted))
                                    .child(number)
                            })),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(12.0))
                            .text_color(rgb(theme.muted))
                            .child(when),
                    ),
            );
        }
        if total > MOST_INACTIVE {
            list = list.child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(fill(
                        cx.tr("and {count} more"),
                        &[("count", &(total - MOST_INACTIVE).to_string())],
                    )),
            );
        }
        list
    }

    /// Pasting numbers to add, and how the adding is going.
    fn bulk_section(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let mut section = div().flex().flex_col().gap_2().child(row(
            Icon::Plus,
            cx.tr("Add members in bulk"),
            theme,
        ));
        match &self.tools.bulk {
            None => {
                section = section.child(
                    div().px_2().child(
                        Button::new("open-bulk")
                            .label(cx.tr("Paste numbers…"))
                            .variant(ButtonVariant::Secondary)
                            .size(ButtonSize::Small)
                            .on_click(cx.listener(|panel, _, _, cx| {
                                let input = cx.new(|cx| {
                                    TextInput::new("One number per line, with country code", cx)
                                        .wrapping()
                                });
                                cx.observe(&input, |_, _, cx| cx.notify()).detach();
                                panel.tools.bulk = Some(Bulk {
                                    input,
                                    confirm: None,
                                    progress: None,
                                });
                                cx.notify();
                            })),
                    ),
                );
            }
            Some(bulk) => {
                section = section
                    .child(
                        div()
                            .px_2()
                            .text_size(px(12.0))
                            .text_color(rgb(theme.muted))
                            .child(
                                cx.tr("One number per line or split by commas, with country \
                                 code. They are added all at once; anyone \
                                 WhatsApp refuses is listed afterwards."),
                            ),
                    )
                    .child(
                        div()
                            .mx_2()
                            .px_3()
                            .py_2()
                            .rounded_lg()
                            .bg(rgb(theme.raised))
                            .child(bulk.input.clone()),
                    );
                section = match bulk.progress {
                    Some(total) => section.child(
                        div().px_2().text_size(px(13.0)).child(fill(
                            cx.tr("Adding {total}…"),
                            &[("total", &total.to_string())],
                        )),
                    ),
                    None => section.child(
                        div()
                            .px_2()
                            .flex()
                            .gap_2()
                            .child(
                                Button::new("check-bulk")
                                    .label(cx.tr("Check numbers"))
                                    .size(ButtonSize::Small)
                                    .on_click(cx.listener(|panel, _, _, cx| {
                                        panel.check_bulk(cx);
                                    })),
                            )
                            .child(
                                Button::new("close-bulk")
                                    .label(cx.tr("Cancel"))
                                    .variant(ButtonVariant::Ghost)
                                    .size(ButtonSize::Small)
                                    .on_click(cx.listener(|panel, _, _, cx| {
                                        panel.tools.bulk = None;
                                        cx.notify();
                                    })),
                            ),
                    ),
                };
            }
        }
        section
    }

    /// The question before a bulk add, over the panel.
    pub(crate) fn bulk_overlay(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let parsed = self.tools.bulk.as_ref()?.confirm.clone()?;
        let theme = *cx.theme();
        let close = {
            let panel = cx.weak_entity();
            move |_: &mut Window, cx: &mut App| {
                let _ = panel.update(cx, |panel, cx| {
                    if let Some(bulk) = &mut panel.tools.bulk {
                        bulk.confirm = None;
                    }
                    cx.notify();
                });
            }
        };
        let mut lines: Vec<String> = parsed
            .people
            .iter()
            .take(8)
            .map(|person| {
                person
                    .phone_number()
                    .unwrap_or_else(|| person.as_str().to_owned())
            })
            .collect();
        if parsed.people.len() > lines.len() {
            lines.push(fill(
                cx.tr("and {count} more"),
                &[("count", &(parsed.people.len() - lines.len()).to_string())],
            ));
        }
        if parsed.already > 0 {
            lines.push(fill(
                cx.tr("{count} already in the group, skipped"),
                &[("count", &parsed.already.to_string())],
            ));
        }
        if !parsed.invalid.is_empty() {
            lines.push(fill(
                cx.tr("{count} could not be read as numbers: {list}"),
                &[
                    ("count", &parsed.invalid.len().to_string()),
                    ("list", &parsed.invalid.join(", ")),
                ],
            ));
        }
        let people = parsed.people.clone();
        let add = {
            let panel = cx.weak_entity();
            move |_: &mut Window, cx: &mut App| {
                let people = people.clone();
                let _ = panel.update(cx, |panel, cx| panel.add_in_bulk(people, cx));
            }
        };
        let mut dialog = AlertDialog::new(
            fill(
                cx.tr("Add {count} members?"),
                &[("count", &parsed.people.len().to_string())],
            ),
            close.clone(),
        )
        .description(cx.tr("They are added one by one. Anyone whose privacy settings refuse being added is listed afterwards."))
        .body(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .text_size(px(13.0))
                .text_color(rgb(theme.muted))
                .children(lines.into_iter().map(|line| div().child(line))),
        )
        .action(cx.tr("Cancel"), ButtonVariant::Ghost, close);
        if !parsed.people.is_empty() {
            dialog = dialog.action(cx.tr("Add members"), ButtonVariant::Primary, add);
        }
        Some(dialog.into_any_element())
    }
}

fn date(at: i64) -> String {
    Local
        .timestamp_opt(at, 0)
        .single()
        .map(|at| at.format("%d/%m/%Y").to_string())
        .unwrap_or_default()
}
