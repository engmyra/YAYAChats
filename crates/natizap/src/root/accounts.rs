//! The other accounts on the rail, above the settings: each a small avatar
//! with how many chats wait there, a click away.

use gpui::prelude::*;
use gpui::{Context, SharedString, div, px};
use natizap_ui::Tr as _;
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{BadgeTone, RAIL_AVATAR, Rail, avatar, badge, count_label, rail_avatar};

use super::Root;

impl Root {
    /// `rail` with a button for each account the window does not show.
    pub(super) fn other_accounts(&self, mut rail: Rail, cx: &mut Context<Self>) -> Rail {
        let theme = *cx.theme();
        let active = self.shared.accounts.read(cx).active();
        let others: Vec<_> = self
            .shared
            .accounts
            .read(cx)
            .cards()
            .iter()
            .enumerate()
            .filter(|(_, card)| card.id != active)
            .map(|(place, card)| (place + 1, card.clone()))
            .collect();
        for (place, card) in others {
            let id = card.id;
            let title = card.title(cx.tr("Account"));
            let seed = card.phone.clone().unwrap_or_else(|| title.clone());
            let face = avatar(&seed, &title, card.picture.clone(), px(RAIL_AVATAR))
                // Not the account shown: it steps back.
                .opacity(0.72);
            let mut tooltip = title.to_string();
            if let Some(phone) = &card.phone {
                if phone.as_ref() != title.as_ref() {
                    tooltip.push_str(&format!(" · {phone}"));
                }
            }
            if card.unread > 0 {
                tooltip.push_str(&format!(" · {} unread", count_label(card.unread)));
            }
            if place <= 9 {
                tooltip.push_str(&format!(" · Ctrl+{place}"));
            }
            let tooltip: SharedString = tooltip.into();
            let button = rail_avatar(
                SharedString::from(format!("rail-account-{}", id.number())),
                face,
                false,
                theme,
            )
            .tooltip(natizap_ui::Tooltip::text(tooltip))
            .on_click(cx.listener(move |root, _, _, cx| {
                root.shared
                    .accounts
                    .update(cx, |book, cx| book.choose(id, cx));
            }));
            rail = rail.bottom(
                div()
                    .relative()
                    .child(button)
                    .when(card.unread > 0, |slot| {
                        slot.child(div().absolute().top(px(-4.0)).right(px(-6.0)).child(badge(
                            count_label(card.unread),
                            BadgeTone::Accent,
                            theme,
                        )))
                    }),
            );
        }
        rail
    }
}
