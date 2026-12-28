//! A chat's sound and muting, from its menu: the tone it alone
//! chimes with, its sound off while its notifications still show,
//! and muting it for an hour, eight hours, two days, until a picked
//! time, or forever. A mute syncs to the account's other devices,
//! as the phone's does; the tone and the sound are this computer's.

use std::path::Path;
use std::sync::Arc;

use chrono::Local;
use gpui::prelude::*;
use gpui::{Context, PathPromptOptions, Window};
use natizap_protocol::ChatId;
use natizap_ui::{AlertDialog, ButtonVariant, DateTimePicker, Icon, Menu, Tr as _, fill};

use super::ChatListView;
use super::menu::{ChatSoundToggled, ChatTone, ChatToneChosen, ChatToneFileChosen, Submenu};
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
    /// default, one of the built-in tones, or a sound file of
    /// the user's own browsed to, ticked while chosen — the
    /// file's name beside Browse while one stands. Choosing
    /// any of them turns the chat's sound back on; Default
    /// clears a chosen file as it clears a chosen tone.
    pub(super) fn tone_menu(&self, row: &ChatRow, cx: &mut Context<Self>) -> Menu {
        let view = cx.weak_entity();
        let chosen = row
            .addresses
            .iter()
            .chain([&row.id])
            .find_map(|address| self.chat_tones.get(address).copied());
        let file = row
            .addresses
            .iter()
            .chain([&row.id])
            .find_map(|address| self.chat_tone_files.get(address));
        let mut menu = Menu::new();
        for (label, tone) in std::iter::once((cx.tr("Default tone"), None)).chain(
            ChatTone::ALL
                .into_iter()
                .map(|tone| (cx.tr(tone.name()), Some(tone))),
        ) {
            let text = if chosen == tone && file.is_none() {
                format!("✓ {label}")
            } else {
                label.to_owned()
            };
            let (chat, addresses) = (row.id.clone(), Arc::clone(&row.addresses));
            let view = view.clone();
            menu = menu.action(Icon::Bell, text, move |_, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.close_popup(cx);
                    // Tick the choice at once, under every address
                    // the chat goes by: the notifier's word back
                    // through `set_chat_tones` says the same, but
                    // the menu must not reopen unticked while that
                    // round trip is still in flight (fix393).
                    this.note_tone_choice(&chat, &addresses, tone);
                    cx.emit(ChatToneChosen {
                        chat: chat.clone(),
                        addresses: Arc::clone(&addresses),
                        tone,
                    });
                });
            });
        }
        menu = menu.separator();
        let label = match file {
            Some(file) => format!("✓ {} — {}", cx.tr("Browse…"), short_file_name(file)),
            None => cx.tr("Browse…").to_owned(),
        };
        let (chat, addresses) = (row.id.clone(), Arc::clone(&row.addresses));
        menu.action(Icon::File, label, move |_, cx| {
            let _ = view.update(cx, |this, cx| {
                this.close_popup(cx);
                this.browse_tone_file(chat.clone(), Arc::clone(&addresses), cx);
            });
        })
    }

    /// Records a tone just chosen in this menu, under the chat
    /// and every address it goes by, so its tick stands on the
    /// next opening: a built-in tone lifts a chosen file, and
    /// Default (`None`) lifts both. Choosing a tone turns the
    /// chat's sound back on, as the notifier does with the
    /// choice itself; Default leaves the sound as it stands.
    fn note_tone_choice(&mut self, chat: &ChatId, addresses: &[ChatId], tone: Option<ChatTone>) {
        for address in addresses.iter().chain([chat]) {
            self.chat_tone_files.remove(address);
            match tone {
                Some(tone) => {
                    self.chat_tones.insert(address.clone(), tone);
                    self.sound_off.remove(address);
                }
                None => {
                    self.chat_tones.remove(address);
                }
            }
        }
    }

    /// Records a sound file just browsed to, under the chat and
    /// every address it goes by, lifting a chosen built-in tone
    /// and turning the chat's sound back on, as choosing a tone
    /// does.
    fn note_tone_file_choice(&mut self, chat: &ChatId, addresses: &[ChatId], file: &Path) {
        for address in addresses.iter().chain([chat]) {
            self.chat_tones.remove(address);
            self.chat_tone_files
                .insert(address.clone(), file.to_path_buf());
            self.sound_off.remove(address);
        }
    }

    /// Asks for a sound file for `chat` alone to chime with.
    /// The system's picker cannot be told which kinds to show,
    /// so a file the player cannot sound is refused here and
    /// nothing changes; a playable one is handed up, which
    /// keeps it for the chat and plays it once. Cancelling
    /// changes nothing.
    fn browse_tone_file(&mut self, chat: ChatId, addresses: Arc<[ChatId]>, cx: &mut Context<Self>) {
        let picking = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(cx.tr("Choose tone (MP3, WAV, OGG, M4A, FLAC…)").into()),
        });
        cx.spawn(async move |this, cx| {
            let file = match picking.await {
                Ok(Ok(Some(mut paths))) if !paths.is_empty() => paths.swap_remove(0),
                _ => return,
            };
            if !playable_tone_file(&file) {
                natizap_ui::log_note(&format!(
                    "tone file refused, not a sound the player plays: {}",
                    file.display()
                ));
                return;
            }
            let _ = this.update(cx, |this, cx| {
                // As a chosen tone: Browse shows the file's name
                // from the next opening, not only once the
                // notifier's word comes back (fix393).
                this.note_tone_file_choice(&chat, &addresses, &file);
                cx.emit(ChatToneFileChosen {
                    chat,
                    addresses,
                    file,
                });
            });
        })
        .detach();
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

/// Whether `file` is a sound the notification player can sound:
/// it decodes with the built-in FFmpeg, and these are the kinds
/// offered. Anything else is refused at the picker, so a chat
/// is never left chiming with a file that cannot play.
fn playable_tone_file(file: &Path) -> bool {
    file.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            [
                "mp3", "wav", "ogg", "oga", "opus", "m4a", "aac", "flac", "wma", "aiff", "aif",
                "amr",
            ]
            .iter()
            .any(|kind| extension.eq_ignore_ascii_case(kind))
        })
}

/// `file`'s name for the tone menu, shortened in the middle
/// when long so the menu stays a menu.
fn short_file_name(file: &Path) -> String {
    let name = file.file_name().map_or_else(
        || file.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let mut chars = name.chars();
    let head: String = chars.by_ref().take(28).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{playable_tone_file, short_file_name};

    #[test]
    fn only_sounds_the_player_plays_are_offered() {
        for file in [
            "ding.mp3", "DING.WAV", "a.b.ogg", "x.m4a", "x.flac", "x.opus",
        ] {
            assert!(playable_tone_file(Path::new(file)), "{file}");
        }
        for file in ["ding.txt", "photo.jpg", "ding", "ding.mp3.exe", ".mp3"] {
            assert!(!playable_tone_file(Path::new(file)), "{file}");
        }
    }

    #[test]
    fn a_long_file_name_is_shortened_for_the_menu() {
        assert_eq!(short_file_name(Path::new("/a/ding.mp3")), "ding.mp3");
        let long = short_file_name(Path::new("/a/abcdefghijklmnopqrstuvwxyz0123456789.mp3"));
        assert_eq!(long.chars().count(), 29);
        assert!(long.ends_with('…'));
    }
}
