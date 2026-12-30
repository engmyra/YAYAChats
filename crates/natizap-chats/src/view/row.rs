//! One chat's row in the list: picture, name, time, its last message or
//! what shows in place of it, and its marks. A chat's labels are compact
//! colored dots beside its name, never a named chip in the row. The
//! mute, pin and unread count marks sit compactly right of the date
//! and time, drawn only when they apply, so no row reserves empty
//! space for marks it does not carry and the name and preview keep
//! the room. The chat's CRM tags sit as small chips at the preview
//! line's right end, under those marks, inside the row's fixed
//! height.

use std::ops::Range;

use chrono::{DateTime, Datelike as _, Local, TimeZone as _};
use gpui::prelude::*;
use gpui::{AnyElement, App, Div, FontWeight, SharedString, Stateful, div, px, relative, rgb, svg};
use natizap_protocol::ContentKind;
use natizap_ui::i18n::weekday_name;
use natizap_ui::theme::LABEL_COLORS;
use natizap_ui::theme::Theme;
use natizap_ui::{
    BadgeTone, Icon, Tooltip, Tr as _, badge, blur_bar, count_label, found_line, name_color,
    verified_seal,
};

use super::row_height;
use super::snooze::wake_label;
use crate::book::PreviewDelivery;
use crate::crm::CrmTag;
use crate::list::{ChatRow, Said};
use natizap_ui::fill;

/// What a chat's row says in place of its last message.
pub(super) enum Line {
    /// Who types in it.
    Typing(SharedString),
    /// What an AI agent does in it.
    Agent(SharedString),
    /// What was written in it and not sent yet.
    Draft(SharedString),
    /// What the notes kept about it answered a search with
    /// (fix458): the field's name and its words.
    Note {
        label: &'static str,
        line: SharedString,
    },
    /// What a search found in it: the line around the match, where the
    /// match is in it, and who wrote it.
    Found {
        line: SharedString,
        found: Vec<Range<usize>>,
        by: Option<SharedString>,
        /// The seed the writer's colour is picked by, when the
        /// writer is a group sender (fix437).
        by_seed: Option<SharedString>,
        by_me: bool,
    },
}

/// One chat's row; `line`, when given, shows in place of the last
/// message, and `label_dots` are the colors of its labels' dots. A
/// hidden name or preview (the privacy blur) reads as a soft bar
/// instead of its text, which is not drawn at all.
#[expect(
    clippy::too_many_arguments,
    reason = "one row's whole face, handed over in one place"
)]
pub(super) fn chat_row(
    row: &ChatRow,
    face: AnyElement,
    checked: Option<bool>,
    typing: Option<Line>,
    label_dots: Vec<u32>,
    tags: Vec<CrmTag>,
    now: DateTime<Local>,
    hide_name: bool,
    hide_preview: bool,
    locked_shut: bool,
    theme: Theme,
    cx: &App,
) -> Stateful<Div> {
    let has_unread = row.unread > 0 || row.marked_unread;
    let typed = typing.is_some();
    let time = row
        .sent_at
        .map_or_default(|sent_at| time_label(sent_at, now, &|text| cx.tr(text)));

    let badge = has_unread.then(|| unread_badge(row, theme));
    let dots = (!label_dots.is_empty()).then(|| {
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            .children(label_dots.into_iter().map(|color| {
                div()
                    .size(px(8.0))
                    .flex_none()
                    .rounded_full()
                    .bg(rgb(color))
            }))
    });

    div()
        .id(SharedString::from(row.id.as_str().to_owned()))
        .h(px(row_height()))
        .w_full()
        .px_3()
        .flex()
        .items_center()
        .gap_3()
        .rounded_xl()
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme.raised)))
        .active(|style| style.bg(rgb(theme.line)))
        .children(checked.map(|checked| check_box(checked, theme)))
        .child(face)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div().flex().items_center().gap_2().child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_size(natizap_ui::zoomed(15.0))
                            .font_weight(if has_unread {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .child(if hide_name {
                                blur_bar(&row.title, 150.0, 12.0, theme).into_any_element()
                            } else {
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .child(row.title.clone())
                                    .into_any_element()
                            })
                            .when(row.verified && !hide_name, |title| {
                                title.child(verified_seal(15.0, theme))
                            })
                            .when(row.locked, |title| {
                                title.child(status_icon(Icon::Lock, theme))
                            })
                            .children(dots),
                    ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .text_size(natizap_ui::zoomed(13.5))
                        .line_height(relative(1.3))
                        .text_color(rgb(theme.muted))
                        .when(!typed && !locked_shut && !hide_preview, |line| {
                            line.children(
                                row.preview_delivery
                                    .map(|delivery| delivery_ticks(delivery, theme)),
                            )
                            .children(row.preview_kind.and_then(kind_icon).map(|icon| {
                                // A missed call's icon is red, as on
                                // the phone; every other preview icon
                                // keeps the messages' muted colour.
                                let missed = matches!(
                                    row.preview_kind,
                                    Some(
                                        ContentKind::MissedVoiceCall
                                            | ContentKind::MissedVideoCall
                                    )
                                );
                                status_icon_colored(
                                    icon,
                                    if missed { theme.alert } else { theme.muted },
                                )
                            }))
                        })
                        .child(if locked_shut {
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(cx.tr("Locked chat").to_owned())
                                .into_any_element()
                        } else if hide_preview {
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .child(blur_bar(
                                    row.preview.as_deref().unwrap_or(""),
                                    220.0,
                                    11.0,
                                    theme,
                                ))
                                .into_any_element()
                        } else {
                            preview_text(row, typing, theme, cx).into_any_element()
                        })
                        .children(row.snoozed_until.map(|until| {
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(status_icon(Icon::Clock, theme))
                                .child(fill(
                                    cx.tr("until {time}"),
                                    &[("time", &wake_label(until, now, |text| cx.tr(text)))],
                                ))
                        })),
                ),
        )
        // The right column: date and marks on top, the chat's CRM
        // tag chips directly under them (under the pin), right
        // aligned. Fixed two-line height, so the row never grows
        // and the chips never mix with the name, preview or icons.
        .child(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .items_end()
                .gap(px(3.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_none()
                                .text_size(natizap_ui::zoomed(12.0))
                                .text_color(rgb(if has_unread && !row.muted {
                                    theme.accent
                                } else {
                                    theme.muted
                                }))
                                .child(time),
                        )
                        .children(row.muted.then(|| status_icon(Icon::Muted, theme)))
                        .children(row.pinned.then(|| status_icon(Icon::Pin, theme)))
                        .children(badge),
                )
                .child(if tags.is_empty() || locked_shut || hide_preview {
                    div().h(px(15.0)).into_any_element()
                } else {
                    tag_chips(&row.id, &tags, theme).into_any_element()
                }),
        )
}

/// A chat's CRM tags in its row: two chips at most, each its
/// color's dot and its name cut short, then `+N` for the rest;
/// resting on them names every tag. Small enough to sit in the
/// preview line without growing the row.
fn tag_chips(chat: &natizap_protocol::ChatId, tags: &[CrmTag], theme: Theme) -> Stateful<Div> {
    const SHOWN: usize = 2;
    let all = tags
        .iter()
        .map(|tag| tag.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let chip = |content: AnyElement| {
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            .max_w(px(72.0))
            .px_1p5()
            .rounded_full()
            .bg(rgb(theme.line))
            .text_size(px(10.5))
            .line_height(relative(1.4))
            .text_color(rgb(theme.text))
            .child(content)
    };
    div()
        .id(SharedString::from(format!("row-tags-{}", chat.as_str())))
        .tooltip(Tooltip::text(all))
        .flex_none()
        .flex()
        .items_center()
        .gap_1()
        .children(tags.iter().take(SHOWN).map(|tag| {
            let color = LABEL_COLORS
                .iter()
                .find(|(key, _)| *key == tag.color)
                .map_or(LABEL_COLORS[0].1, |(_, color)| *color);
            chip(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .min_w_0()
                    .child(
                        div()
                            .size(px(6.0))
                            .flex_none()
                            .rounded_full()
                            .bg(rgb(color)),
                    )
                    .child(div().min_w_0().truncate().child(tag.name.clone()))
                    .into_any_element(),
            )
        }))
        .children((tags.len() > SHOWN).then(|| {
            chip(
                div()
                    .child(format!("+{}", tags.len() - SHOWN))
                    .into_any_element(),
            )
        }))
}

/// The chat's last message, or `line` in its place. A last message that
/// reads right to left right-aligns, as it does in its bubble; the
/// typing, agent and draft lines stay left to right, as they are written
/// in the interface's language.
fn preview_text(row: &ChatRow, line: Option<Line>, theme: Theme, cx: &App) -> Div {
    let text = div().flex_1().min_w_0().truncate();
    let shown = div().flex_1().min_w_0().flex().items_center().gap_1();
    match line {
        Some(Line::Typing(said)) => shown.child(text.text_color(rgb(theme.accent)).child(said)),
        Some(Line::Agent(said)) => shown
            .child(
                svg()
                    .path(Icon::Agent.path())
                    .size(px(13.0))
                    .flex_none()
                    .text_color(rgb(theme.accent)),
            )
            .child(text.text_color(rgb(theme.accent)).child(said)),
        Some(Line::Found {
            line,
            found,
            by,
            by_seed,
            by_me,
        }) => shown
            .children(by.map(|by| {
                let name = div()
                    .flex_none()
                    .max_w(px(140.0))
                    .truncate()
                    .child(format!("{by}: "));
                match by_seed {
                    Some(seed) => name.text_color(rgb(name_color(&seed, theme))),
                    None if by_me => name.text_color(rgb(theme.accent)),
                    None => name,
                }
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(found_line(line, &found, theme)),
            ),
        Some(Line::Note { label, line }) => shown
            .child(
                div()
                    .flex_none()
                    .text_color(rgb(theme.accent))
                    .child(format!("{}:", cx.tr(label))),
            )
            .child(text.child(line)),
        Some(Line::Draft(written)) => shown
            .child(
                div()
                    .flex_none()
                    .text_color(rgb(theme.accent))
                    .child(cx.tr("Draft:")),
            )
            .child(text.child(written)),
        None => {
            // The direction comes from the message itself, not the
            // drawn line: "You: " or an author's name prefixes it in
            // Latin, which would read an Arabic message left to right.
            let rtl = row.said.as_ref().is_some_and(Said::is_rtl);
            // "Missed voice call" reads red under the name, as on
            // the phone; a plain voice or video call keeps the
            // messages' muted colour.
            let missed = matches!(
                row.preview_kind,
                Some(ContentKind::MissedVoiceCall | ContentKind::MissedVideoCall)
            );
            // A group sender names the preview in their own
            // colour, apart from the message (fix437), as in
            // their bubble; the message keeps the muted colour.
            match row.said.as_ref().and_then(|said| said.author(cx)) {
                Some((name, seed)) => shown
                    .child(
                        div()
                            .flex_none()
                            .max_w(px(140.0))
                            .truncate()
                            .text_color(rgb(match &seed {
                                Some(seed) => name_color(seed, theme),
                                None => theme.accent,
                            }))
                            .child(format!("{name}: ")),
                    )
                    .child(
                        text.when(rtl, Styled::text_right)
                            .when(missed, |text| text.text_color(rgb(theme.alert)))
                            .children(row.said.as_ref().map(|said| said.message(cx))),
                    ),
                None => shown.child(
                    text.when(rtl, Styled::text_right)
                        .when(missed, |text| text.text_color(rgb(theme.alert)))
                        .children(row.said.as_ref().map(|said| said.read(cx))),
                ),
            }
        }
    }
}

/// How many messages are unread, or a dot for a chat marked unread; grey
/// when the chat is muted.
/// One chat's row in a list folded to a column of pictures: its picture
/// alone, with its unread count on its corner.
pub(super) fn folded_row(
    row: &ChatRow,
    face: AnyElement,
    checked: Option<bool>,
    theme: Theme,
) -> Stateful<Div> {
    let has_unread = row.unread > 0 || row.marked_unread;
    div()
        .id(SharedString::from(row.id.as_str().to_owned()))
        .h(px(row_height()))
        .w_full()
        .flex()
        .items_center()
        .justify_center()
        .rounded_xl()
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme.raised)))
        .active(|style| style.bg(rgb(theme.line)))
        .child(
            div()
                .relative()
                .child(face)
                .children(checked.map(|checked| {
                    div()
                        .absolute()
                        .bottom(px(-2.0))
                        .left(px(-4.0))
                        .child(check_box(checked, theme))
                }))
                .when(row.locked, |face| {
                    face.child(
                        div()
                            .absolute()
                            .bottom(px(-2.0))
                            .right(px(-4.0))
                            .child(status_icon(Icon::Lock, theme)),
                    )
                })
                .when(has_unread, |face| {
                    face.child(
                        div()
                            .absolute()
                            .top(px(-2.0))
                            .right(px(-4.0))
                            .child(unread_badge(row, theme)),
                    )
                }),
        )
}

/// The box a row shows while several chats are being chosen:
/// filled with a tick when the chat is checked.
fn check_box(checked: bool, theme: Theme) -> Div {
    div()
        .size(px(22.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .border_1()
        .when(checked, |box_| {
            box_.bg(rgb(theme.accent)).border_color(rgb(theme.accent))
        })
        .when(!checked, |box_| box_.border_color(rgb(theme.muted)))
        .when(checked, |box_| {
            box_.child(
                svg()
                    .path(Icon::Check.path())
                    .size(px(14.0))
                    .text_color(rgb(theme.accent_ink)),
            )
        })
}

fn unread_badge(row: &ChatRow, theme: Theme) -> impl IntoElement + use<> {
    let label = if row.unread > 0 {
        count_label(row.unread)
    } else {
        String::new()
    };
    let tone = if row.muted {
        BadgeTone::Muted
    } else {
        BadgeTone::Accent
    };
    badge(label, tone, theme)
}

/// The last sent message's ticks at the preview's left, as in its
/// bubble: clock while sending, one check sent, two delivered,
/// tinted once read.
fn delivery_ticks(delivery: PreviewDelivery, theme: Theme) -> impl IntoElement {
    let (icon, color) = match delivery {
        PreviewDelivery::Sending => (Icon::Clock, theme.muted),
        PreviewDelivery::Sent => (Icon::Check, theme.muted),
        PreviewDelivery::Delivered => (Icon::Checks, theme.muted),
        PreviewDelivery::Read => (Icon::Checks, theme.mint),
    };
    svg()
        .path(icon.path())
        .size(px(15.0))
        .flex_none()
        .text_color(rgb(color))
}

fn status_icon(icon: Icon, theme: Theme) -> impl IntoElement {
    status_icon_colored(icon, theme.muted)
}

fn status_icon_colored(icon: Icon, color: u32) -> impl IntoElement {
    svg()
        .path(icon.path())
        .size(px(15.0))
        .flex_none()
        .text_color(rgb(color))
}

/// When a message was sent, as the chat list shows it: the time today,
/// "Yesterday", the weekday within the last week, and the date before that,
/// its words in the language `tr` reads.
fn time_label(
    sent_at: i64,
    now: DateTime<Local>,
    tr: &dyn Fn(&'static str) -> &'static str,
) -> String {
    let Some(sent) = Local.timestamp_opt(sent_at, 0).single() else {
        return String::new();
    };
    let days_ago = (now.date_naive() - sent.date_naive()).num_days();
    match days_ago {
        ..=0 => sent.format("%H:%M").to_string(),
        1 => tr("Yesterday").to_owned(),
        2..=6 => tr(weekday_name(sent.weekday())).to_owned(),
        _ if sent.year() == now.year() => sent.format("%d/%m").to_string(),
        _ => sent.format("%d/%m/%Y").to_string(),
    }
}

/// The icon a preview of `kind` shows before its text, as the phone does.
fn kind_icon(kind: ContentKind) -> Option<Icon> {
    Some(match kind {
        ContentKind::Text => return None,
        ContentKind::Photo => Icon::Camera,
        ContentKind::Video | ContentKind::VideoCall => Icon::Video,
        ContentKind::VoiceMessage => Icon::Mic,
        ContentKind::Audio => Icon::Waveform,
        ContentKind::Document => Icon::File,
        ContentKind::Sticker => Icon::Sticker,
        ContentKind::Location => Icon::Location,
        ContentKind::Contact => Icon::Contact,
        ContentKind::Poll => Icon::Poll,
        ContentKind::MissedVoiceCall | ContentKind::MissedVideoCall => Icon::CallMissed,
        ContentKind::VoiceCall => Icon::Call,
    })
}

#[cfg(test)]
mod tests {
    use chrono::Duration;

    use super::*;

    /// Reads text in English, as the code writes it.
    fn english(text: &'static str) -> &'static str {
        text
    }

    fn at(now: DateTime<Local>, ago: Duration) -> i64 {
        (now - ago).timestamp()
    }

    #[test]
    fn labels_recent_messages_like_the_mobile_app() {
        let now = Local.with_ymd_and_hms(2026, 11, 16, 15, 30, 0).single();
        let Some(now) = now else {
            panic!("test date must exist in the local zone")
        };

        assert_eq!(
            time_label(at(now, Duration::minutes(5)), now, &english),
            "15:25"
        );
        assert_eq!(
            time_label(at(now, Duration::days(1)), now, &english),
            "Yesterday"
        );
        assert_eq!(
            time_label(at(now, Duration::days(3)), now, &english),
            "Friday"
        );
        assert_eq!(
            time_label(at(now, Duration::days(30)), now, &english),
            "17/10"
        );
        assert_eq!(
            time_label(at(now, Duration::days(400)), now, &english),
            "12/10/2025"
        );
    }
}
