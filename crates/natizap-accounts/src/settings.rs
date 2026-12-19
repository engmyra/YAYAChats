//! The accounts page of the settings: every account, adding one and
//! removing one.

use gpui::prelude::*;
use gpui::{Context, Div, Entity, SharedString, Window, div, px, rgb};
use natizap_ui::theme::{ActiveTheme as _, Theme};
use natizap_ui::{
    BadgeTone, Button, ButtonVariant, Icon, Switch, Tr as _, avatar, badge, count_label,
};

use crate::{AccountBook, AccountCard, AccountId};

/// Lists the accounts in an [`AccountBook`], adds and removes them: the
/// accounts page of the settings window.
#[derive(Debug)]
pub struct AccountSettings {
    book: Entity<AccountBook>,
    /// The account whose removal waits for a second click.
    confirming: Option<AccountId>,
    /// The account whose logout waits for a second click.
    logging_out: Option<AccountId>,
    /// Whether that logout keeps the downloaded media folder;
    /// keeping it is the default, reset for every logout asked.
    keep_downloads: bool,
    /// Whether a full backup is made first; off by default, and
    /// off means no backup at all.
    make_backup: bool,
}

impl AccountSettings {
    /// Shows and changes `book`'s accounts.
    pub fn new(book: Entity<AccountBook>, cx: &mut Context<Self>) -> Self {
        cx.observe(&book, |_, _, cx| cx.notify()).detach();
        Self {
            book,
            confirming: None,
            logging_out: None,
            keep_downloads: true,
            make_backup: false,
        }
    }

    fn row(&self, card: &AccountCard, active: AccountId, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        let id = card.id;
        let detail: SharedString = if card.unlinked {
            cx.tr("Not linked yet").into()
        } else {
            card.name
                .as_ref()
                .and(card.phone.clone())
                .unwrap_or_default()
        };
        let title = card.title(cx.tr("Account"));
        let seed = card.phone.clone().unwrap_or_else(|| title.clone());
        div()
            .flex()
            .items_center()
            .gap_3()
            .px_5()
            .py_2()
            .child(avatar(&seed, &title, card.picture.clone(), px(36.0)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().truncate().child(title))
                    .when(!detail.is_empty(), |text| {
                        text.child(
                            div()
                                .text_size(px(12.5))
                                .text_color(rgb(theme.muted))
                                .child(detail),
                        )
                    }),
            )
            .when(card.unread > 0 && id != active, |row| {
                row.child(badge(count_label(card.unread), BadgeTone::Accent, theme))
            })
            .child(self.action(card, active, theme, cx))
    }

    fn action(
        &self,
        card: &AccountCard,
        active: AccountId,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = card.id;
        let slot = div().flex().items_center().gap_2();
        if id == active {
            let slot = slot.child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("Shown now")),
            );
            return if card.unlinked {
                slot
            } else {
                slot.child(self.log_out_button(id, cx))
            };
        }
        let slot = slot.child(
            Button::new(SharedString::from(format!("account-show-{}", id.number())))
                .label(cx.tr("Show"))
                .variant(ButtonVariant::Secondary)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.book.update(cx, |book, cx| book.choose(id, cx));
                })),
        );
        if id == AccountId::FIRST {
            return slot;
        }
        let confirming = self.confirming == Some(id);
        slot.child(
            Button::new(SharedString::from(format!(
                "account-remove-{}",
                id.number()
            )))
            .icon(Icon::Trash)
            .when(confirming, |button| button.label(cx.tr("Remove for good")))
            .variant(if confirming {
                ButtonVariant::Danger
            } else {
                ButtonVariant::Ghost
            })
            .tooltip(cx.tr("Unlink and delete this account's data here"))
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.confirming == Some(id) {
                    this.confirming = None;
                    this.book.update(cx, |book, cx| book.remove(id, cx));
                } else {
                    this.confirming = Some(id);
                }
                cx.notify();
            })),
        )
    }
}

impl AccountSettings {
    /// Log out, asking with a second click first: the phone stops
    /// listing this device, this account's data here is deleted at
    /// the next start unless it links again before then, and linking
    /// again is needed to come back. While it waits, the choice
    /// about the downloaded files shows under the row, keeping
    /// them unless the user turns it on.
    fn log_out_button(&self, id: AccountId, cx: &mut Context<Self>) -> Button {
        let confirming = self.logging_out == Some(id);
        Button::new(SharedString::from(format!(
            "account-log-out-{}",
            id.number()
        )))
        .label(cx.tr(if confirming {
            "Log out for good"
        } else {
            "Log out"
        }))
        .variant(if confirming {
            ButtonVariant::Danger
        } else {
            ButtonVariant::Ghost
        })
        .tooltip(cx.tr("Delete account data at next start"))
        .on_click(cx.listener(move |this, _, _, cx| {
            if this.logging_out == Some(id) {
                this.logging_out = None;
                let delete_downloads = !this.keep_downloads;
                let make_backup = this.make_backup;
                this.keep_downloads = true;
                this.make_backup = false;
                this.book.update(cx, |book, cx| {
                    book.log_out(id, delete_downloads, make_backup, cx)
                });
            } else {
                this.logging_out = Some(id);
                this.keep_downloads = true;
                this.make_backup = false;
            }
            cx.notify();
        }))
    }
}

impl AccountSettings {
    /// The choices shown while a logout waits for its second
    /// click: keep the downloaded media folder (on unless turned
    /// off), and make a full backup first (off unless turned on;
    /// off means no backup at all).
    fn downloads_choice(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let weak = cx.weak_entity();
        let weak_backup = cx.weak_entity();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .px_5()
            .pb_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        Switch::new("account-log-out-downloads", self.keep_downloads).on_toggle(
                            move |on, _, cx| {
                                let _ = weak.update(cx, |this, cx| {
                                    this.keep_downloads = on;
                                    cx.notify();
                                });
                            },
                        ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(cx.tr("Keep media folder"))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(rgb(theme.muted))
                                    .child(cx.tr(
                                        "Downloaded files stay where they are. Turn off to delete them too.",
                                    )),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        Switch::new("account-log-out-backup", self.make_backup).on_toggle(
                            move |on, _, cx| {
                                let _ = weak_backup.update(cx, |this, cx| {
                                    this.make_backup = on;
                                    cx.notify();
                                });
                            },
                        ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(cx.tr("Make a full backup first"))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(rgb(theme.muted))
                                    .child(cx.tr(
                                        "Off: no backup. On: pick a folder; log out waits until it finishes.",
                                    )),
                            ),
                    ),
            )
    }
}

impl Render for AccountSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let (cards, active) = {
            let book = self.book.read(cx);
            (book.cards().to_vec(), book.active())
        };
        div()
            .flex()
            .flex_col()
            .py_2()
            .child(
                div()
                    .px_5()
                    .pb_2()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("All accounts stay connected")),
            )
            .children(cards.iter().map(|card| {
                div()
                    .flex()
                    .flex_col()
                    .child(self.row(card, active, cx))
                    .when(self.logging_out == Some(card.id), |row| {
                        row.child(self.downloads_choice(theme, cx))
                    })
            }))
            .child(
                div().flex().px_5().pt_3().child(
                    Button::new("account-add")
                        .icon(Icon::Plus)
                        .label(cx.tr("Add account"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.book.update(cx, AccountBook::add);
                        })),
                ),
            )
    }
}
