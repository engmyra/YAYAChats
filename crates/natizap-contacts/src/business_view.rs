//! How a business's public details read on a profile: labeled fields,
//! links the system opens, and its hours.

use gpui::prelude::*;
use gpui::{App, Div, div, px, rgb};
use natizap_protocol::Business;
use natizap_ui::Tr as _;
use natizap_ui::theme::Theme;

use crate::hours;

/// The business's description, address, email and websites, each that it
/// gives.
pub(crate) fn business_fields(business: &Business, theme: Theme, cx: &App) -> Vec<Div> {
    let fields = [
        (cx.tr("Description"), business.description.clone()),
        (cx.tr("Address"), business.address.clone()),
    ];
    let email = business.email.clone().map(|email| {
        links(
            cx.tr("Email"),
            vec![(format!("mailto:{email}"), email)],
            theme,
        )
    });
    let websites: Vec<(String, String)> = business
        .websites
        .iter()
        .map(|site| {
            let target = if site.contains("://") {
                site.clone()
            } else {
                format!("https://{site}")
            };
            (target, site.clone())
        })
        .collect();
    let websites = (!websites.is_empty()).then(|| links(cx.tr("Website"), websites, theme));
    fields
        .into_iter()
        .filter_map(|(label, value)| Some(compact_field(label, value?, theme)))
        .chain(email)
        .chain(websites)
        .collect()
}

/// Everything the business gives, its category and every day's hours
/// included, as its own profile lists it.
pub(crate) fn business_info(business: &Business, theme: Theme, cx: &App) -> Div {
    let category = business
        .category
        .clone()
        .map(|category| compact_field(cx.tr("Category"), category, theme));
    let week = hours::week(&business.hours, &|text| cx.tr(text));
    let hours = (!week.is_empty()).then(|| {
        labeled(cx.tr("Business hours"), theme, true).children(week.into_iter().map(|(day, hours)| {
            div()
                .flex()
                .text_size(px(13.5))
                .child(
                    div()
                        .w(px(92.0))
                        .flex_none()
                        .child(capitalized(cx.tr(day))),
                )
                .child(div().text_color(rgb(theme.muted)).child(hours))
        }))
    });
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .children(category)
        .children(business_fields(business, theme, cx))
        .children(hours)
}

/// `text` with its first letter capitalized, as a day heads its row:
/// languages such as Portuguese write weekdays in lower case.
fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

pub(crate) fn field(label: &'static str, value: String, theme: Theme) -> Div {
    labeled(label, theme, false).child(div().text_size(px(14.5)).child(value))
}

/// A business field at the compact size the business profile uses:
/// smaller text and no spare room between label and value.
fn compact_field(label: &'static str, value: String, theme: Theme) -> Div {
    labeled(label, theme, true).child(div().text_size(px(13.5)).child(value))
}

fn labeled(label: &'static str, theme: Theme, compact: bool) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(if compact { 2.0 } else { 4.0 }))
        .child(
            div()
                .text_size(px(if compact { 11.5 } else { 12.5 }))
                .text_color(rgb(theme.muted))
                .child(label),
        )
}

/// A field of `(target, text)` links, each opened by the system.
fn links(label: &'static str, links: Vec<(String, String)>, theme: Theme) -> Div {
    labeled(label, theme, true).children(
        links
            .into_iter()
            .enumerate()
            .map(|(index, (target, text))| {
                div()
                    .id((label, index))
                    .text_size(px(13.5))
                    .text_color(rgb(theme.link))
                    .cursor_pointer()
                    .hover(Styled::underline)
                    .on_click(move |_, _, cx| { if natizap_protocol::safe_sender_url(&target) { cx.open_url(&target); } })
                    .child(text)
            }),
    )
}
