//! A chat's sound and muting, from its menu: the tone it alone
//! chimes with, its sound off while its notifications still show,
//! and muting it for an hour, eight hours, two days, until a picked
//! time, or forever. A mute syncs to the account's other devices,
//! as the phone's does; the tone and the sound are this computer's.

use chrono::Local;
use gpui::prelude::*;
use gpui::{Context, Window};
use natizap_ui::{AlertDialog, ButtonVariant, DateTimePicker, Icon, Menu, Tr as _, fill};

use super::ChatListView;
use super::menu::{ChatSoundToggled, ChatTone, ChatToneChosen, Submenu};
use super::snooze::wake_label;
use crate::book::Mute;
use crate::list::ChatRow;

impl ChatListView {
    /// The chat's sound and muting: select its tone, disable its
    /// sound, or mute it for a while or forever. A muted chat
    /// offers unmuting first, and says until when it stands.
    pub(super) fn mute_menu(&self, row: &ChatRow, cx: &mut Context<Self>) -> Menu {
        let view = cx.weak_entity();
        // No dismiss of its own: it flies out beside the chat's menu,
        // and pressing outside the pair closes both.
        let mut menu = Menu::new();
        // Selecting a tone swaps this flyout for the tones; the
        // chat's menu itself stays where it was clicked.
        {
            let view = view.clone();
            menu = menu.action(Icon::Bell, cx.tr("Select tone"), move |_, cx| {
                let _ = view.update(cx, |this, cx| this.open_submenu(Submenu::Tone, cx));
            });
        }
        let sound_off = row
            .addresses
            .iter()
            .chain([&row.id])
            .any(|address| self.sound_off.contains(address));
        {
            let label = if sound_off {
                format!("✓ {}", cx.tr("Disable sound"))
            } else {
                cx.tr("Disable sound").to_owned()
            };
            let (chat, addresses) = (row.id.clone(), std::sync::Arc::clone(&row.addresses));
            let view = view.clone();
            menu = menu.action(Icon::Muted, label, move |_, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.close_popup(cx);
                    cx.emit(ChatSoundToggled {
                        chat: chat.clone(),
                        addresses: std::sync::Arc::clone(&addresses),
                        sound: sound_off,
                    });
                });
            });
        }
        menu = menu.separator();
        if row.muted {
            let until = match row.mute {
                Some(Mute::Until(at)) => fill(
                    cx.tr("Muted until {time}"),
                    &[("time", &wake_label(at, Local::now(), |text| cx.tr(text)))],
                ),
                _ => cx.tr("Muted forever").to_owned(),
            };
            menu = menu.disabled_action(Icon::Muted, until);
            let (view, row) = (view.clone(), row.clone());
            menu = menu.action(Icon::Bell, cx.tr("Unmute notifications"), move |_, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.close_popup(cx);
                    this.list.read(cx).set_mute(&row.id, None, cx);
                });
            });
            menu = menu.separator();
        }
        let now = Local::now().timestamp();
        for (label, mute) in [
            ("Mute for 1 hour", Mute::Until(now + 60 * 60)),
            ("Mute for 8 hours", Mute::Until(now + 8 * 60 * 60)),
            ("Mute for 2 days", Mute::Until(now + 2 * 24 * 60 * 60)),
        ] {
            let text = if row.mute == Some(mute) {
                format!("✓ {}", cx.tr(label))
            } else {
                cx.tr(label).to_owned()
            };
            let (view, row) = (view.clone(), row.clone());
            menu = menu.action(Icon::Muted, text, move |_, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.close_popup(cx);
                    this.list.read(cx).set_mute(&row.id, Some(mute), cx);
                });
            });
        }
        {
            let (view, row) = (view.clone(), row.clone());
            menu = menu.action(Icon::Calendar, cx.tr("Mute for…"), move |_, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.close_popup(cx);
                    this.mute_picker = Some((row.id.clone(), cx.new(|_| DateTimePicker::soon())));
                    cx.notify();
                });
            });
        }
        let text = if row.mute == Some(Mute::Forever) {
            format!("✓ {}", cx.tr("Mute forever"))
        } else {
            cx.tr("Mute forever").to_owned()
        };
        let row = row.clone();
        menu.action(Icon::Muted, text, move |_, cx| {
            let _ = view.update(cx, |this, cx| {
                this.close_popup(cx);
                this.list
                    .read(cx)
                    .set_mute(&row.id, Some(Mute::Forever), cx);
            });
        })
    }

    /// The tone this chat alone chimes with: its kind's tone by
    /// default, or one of the built-in tones, ticked while chosen.
    /// Choosing one turns the chat's sound back on.
    pub(super) fn tone_menu(&self, row: &ChatRow, cx: &mut Context<Self>) -> Menu {
        let view = cx.weak_entity();
        let chosen = row
            .addresses
            .iter()
            .chain([&row.id])
            .find_map(|address| self.chat_tones.get(address).copied());
        let mut menu = Menu::new();
        for (label, tone) in std::iter::once((cx.tr("Default tone"), None)).chain(
            ChatTone::ALL
                .into_iter()
                .map(|tone| (cx.tr(tone.name()), Some(tone))),
        ) {
            let text = if chosen == tone {
                format!("✓ {label}")
            } else {
                label.to_owned()
            };
            let (chat, addresses) = (row.id.clone(), std::sync::Arc::clone(&row.addresses));
            let view = view.clone();
            menu = menu.action(Icon::Bell, text, move |_, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.close_popup(cx);
                    cx.emit(ChatToneChosen {
                        chat: chat.clone(),
                        addresses: std::sync::Arc::clone(&addresses),
                        tone,
                    });
                });
            });
        }
        menu
    }

    /// Picking a day and time to mute the chat until, on the calendar.
    pub(super) fn mute_dialog(&self, cx: &mut Context<Self>) -> Option<AlertDialog> {
        let (chat, picker) = self.mute_picker.clone()?;
        let view = cx.weak_entity();
        let close = {
            let view = view.clone();
            move |_: &mut Window, cx: &mut gpui::App| {
                let _ = view.update(cx, |this, cx| {
                    this.mute_picker = None;
                    cx.notify();
                });
            }
        };
        Some(
            AlertDialog::new(cx.tr("Mute notifications"), close.clone())
                .description(cx.tr("Silent on every device until then."))
                .body(picker)
                .action(cx.tr("Cancel"), ButtonVariant::Ghost, close)
                .action(cx.tr("Mute"), ButtonVariant::Primary, move |_, cx| {
                    let _ = view.update(cx, |this, cx| {
                        let at = this
                            .mute_picker
                            .as_ref()
                            .and_then(|(_, picker)| picker.read(cx).timestamp());
                        this.mute_picker = None;
                        if let Some(at) = at.filter(|at| *at > Local::now().timestamp()) {
                            this.list
                                .read(cx)
                                .set_mute(&chat, Some(Mute::Until(at)), cx);
                        }
                        cx.notify();
                    });
                }),
        )
    }
}
