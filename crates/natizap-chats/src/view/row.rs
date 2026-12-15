//! One chat's row in the list: picture, name, time, its last message or
//! what shows in place of it, and its marks. The mute, pin and unread
//! count marks sit in fixed slots right of the date and time, always
//! reserved whether shown or not, so they line up down the list, the
//! date ends in the same place on every row, and nothing shifts when
//! a mark appears or goes.

use chrono::{DateTime, Datelike as _, Local, TimeZone as _};
use gpui::prelude::*;
use gpui::{AnyElement, App, Div, FontWeight, SharedString, Stateful, div, px, relative, rgb, svg};
use natizap_protocol::ContentKind;
use natizap_ui::i18n::weekday_name;
use natizap_ui::theme::Theme;
use natizap_ui::{BadgeTone, Icon, Tr as _, badge, blur_bar, count_label, verified_seal};

use super::ROW_HEIGHT;
use super::snooze::wake_label;
use crate::list::{ChatRow, Said};
use natizap_ui::fill;

/// The fixed width of a mute or pin mark's slot, its 15px icon
/// centered in it.
const MARK_SLOT: f32 = 18.0;
/// The fixed width of the unread count's slot: the widest badge
/// (`999+`) fits, narrower ones right-align in it.
const COUNT_SLOT: f32 = 36.0;

/// What a chat's row says in place of its last message.
pub(super) enum Line {
    /// Who types in it.
    Typing(SharedString),
    /// What an AI agent does in it.
    Agent(SharedString),
    /// What was written in it and not sent yet.
    Draft(SharedString),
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
    now: DateTime<Local>,
    hide_name: bool,
    hide_preview: bool,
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
        .h(px(ROW_HEIGHT))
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
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_size(px(15.0))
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
                                .children(dots),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(12.0))
                                .text_color(rgb(if has_unread && !row.muted {
                                    theme.accent
                                } else {
                                    theme.muted
                                }))
                                .child(time),
                        )
                        // Mute, pin and count in fixed slots right
                        // of the date, in that order, reserved even
                        // when empty: each mark keeps its place down
                        // the list, and the date's right edge never
                        // moves with them.
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(mark_slot(
                                    MARK_SLOT,
                                    row.muted.then(|| status_icon(Icon::Muted, theme)),
                                ))
                                .child(mark_slot(
                                    MARK_SLOT,
                                    row.pinned.then(|| status_icon(Icon::Pin, theme)),
                                ))
                                .child(
                                    div()
                                        .w(px(COUNT_SLOT))
                                        .flex_none()
                                        .flex()
                                        .items_center()
                                        .justify_end()
                                        .children(badge),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .text_size(px(13.5))
                        .line_height(relative(1.3))
                        .text_color(rgb(theme.muted))
                        .when(!typed, |line| {
                            line.children(
                                row.preview_kind
                                    .and_then(kind_icon)
                                    .map(|icon| status_icon(icon, theme)),
                            )
                        })
                        .child(if hide_preview {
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
            shown.child(
                text.when(rtl, Styled::text_right)
                    .children(row.said.as_ref().map(|said| said.read(cx))),
            )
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
        .h(px(ROW_HEIGHT))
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

/// A mark's fixed slot: `width` wide whether the mark shows or
/// not, the mark centered in it.
fn mark_slot(width: f32, mark: Option<impl IntoElement>) -> Div {
    div()
        .w(px(width))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .children(mark)
}

fn status_icon(icon: Icon, theme: Theme) -> impl IntoElement {
    svg()
        .path(icon.path())
        .size(px(15.0))
        .flex_none()
        .text_color(rgb(theme.muted))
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
