//! The main window's layout: the rail, the side column, the conversation
//! and a profile beside or over it, and what floats above them.

use gpui::prelude::*;
use gpui::{AnyElement, Context, Div, PathPromptOptions, Pixels, SharedString, div, px, rgb};
use natizap_calls::CallLayout;
use natizap_session::SessionState;
use natizap_ui::Tr as _;
use natizap_ui::motion::slide_in;
use natizap_ui::theme::{ActiveTheme as _, Theme};
use natizap_ui::{
    Alert, AlertTone, Button, ButtonVariant, Icon, RAIL_WIDTH, Rail, TITLE_STRIP_HEIGHT,
    window_buttons_room,
};

use natizap_layout::Part;
use natizap_ui::Resizing;

use super::arrangement::{SideMode, handle_room};
use super::home::home;
use super::{Place, Root};

/// Where the drawer slides out to: beside the rail, past the window's
/// margin and the gap after the rail.
const DRAWER_LEFT: f32 = 8.0 + RAIL_WIDTH + 4.0;
/// How round a sheet's corners are: the side column, a profile beside.
const SHEET_RADIUS: f32 = 26.0;
/// The narrowest a conversation gets with a profile beside it; narrower
/// windows show the profile over it.
const LEAST_CONVERSATION: f32 = 420.0;
/// The slim strip left where a hidden chat list was, holding the
/// button that shows it again, and the room it takes with its gap.
const HIDDEN_STRIP_WIDTH: f32 = 40.0;
const HIDDEN_STRIP_ROOM: f32 = HIDDEN_STRIP_WIDTH + 8.0;

impl Root {
    /// The chat's area: the conversation, with the call under way over it
    /// as the user arranged it, docked above it or filling the area.
    fn chat_area(&self, area: Div, cx: &mut Context<Self>) -> Div {
        let desk = self.desk.read(cx);
        let layout = desk.call(cx).map(|_| desk.layout());
        let stage = self.call_views.stage.clone();
        match layout {
            Some(CallLayout::Docked) => area
                .child(
                    call_sheet(*cx.theme())
                        .h(desk.docked_height())
                        .flex_none()
                        .child(stage),
                )
                .child(div().flex_1().min_h_0().child(self.tiled(cx))),
            Some(CallLayout::Filled) => {
                area.child(call_sheet(*cx.theme()).flex_1().min_h_0().child(stage))
            }
            // Tasks: the list on the left, the picked task's details
            // docked as the fixed right panel in place of the empty
            // "pick a task" area.
            _ if self.place == Place::Topics => match &self.places.topics_detail {
                Some(detail) => area.child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .relative()
                        .child(detail.clone())
                        // A wallet Preview stands over the
                        // Wallet (fix510): the focused view
                        // draws only its viewer there.
                        .when(
                            self.focused_view().read(cx).has_overlay(),
                            |pane| {
                                pane.child(
                                    div()
                                        .absolute()
                                        .inset_0()
                                        .child(self.focused_view()),
                                )
                            },
                        ),
                ),
                None => area.child(home(self.place, *cx.theme(), cx)),
            },
            _ if self.place == Place::Tasks => match &self.places.tasks_detail {
                Some(detail) => area.child(div().flex_1().min_h_0().child(detail.clone())),
                None => area.child(home(self.place, *cx.theme(), cx)),
            },
            // A media browser opened from the rail shows over the
            // panes even in the Channels place, chat open or not.
            _ if self.place == Place::Channels
                && !self
                    .numbered_pane_views()
                    .iter()
                    .any(|(_, view)| view.read(cx).has_overlay()) =>
            {
                match &self.places.channels {
                    Some((_, feed)) if self.channels.read(cx).open_channel().is_some() => {
                        area.child(div().size_full().child(feed.clone()))
                    }
                    _ => area.child(home(self.place, *cx.theme(), cx)),
                }
            }
            _ => area.child(self.tiled(cx)),
        }
    }

    fn pick_pre_qr(&mut self, kind: u8, cx: &mut Context<Self>) {
        let picking = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(cx.tr("Use this media folder").into()),
        });
        cx.spawn(async move |root, cx| {
            let folder = match picking.await {
                Ok(Ok(Some(mut paths))) if !paths.is_empty() => paths.swap_remove(0),
                _ => return,
            };
            let _ = std::fs::create_dir_all(&folder);
            let _ = root.update(cx, |root, cx| {
                root.pre_qr_kind = kind;
                root.pre_qr_folder = Some(folder);
                cx.notify();
            });
        })
        .detach();
    }

    /// The pairing screen. Before every linking the media choice
    /// window stands instead of the QR code: existing folder, new
    /// folder, default folder, or restore backup. An existing
    /// choice only preselects its option; the QR code is not
    /// drawn until Continue in this run. A restored backup is
    /// the one exception: after its restart the QR shows direct.
    fn pairing_or_backup(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let restored = self.messages.read(cx).restore_done();
        let chosen = self.messages.read(cx).media_folder_chosen();
        // Preselect what stands: a kept/existing folder, or the
        // default where that was the choice. Nothing preselects
        // where no choice stands (fresh, or remove-media logout
        // cleared it), so the user chooses first.
        if self.pre_qr_kind == 0 && !self.pre_qr_done {
            if let Some(folder) = self.messages.read(cx).download_folder() {
                self.pre_qr_kind = 1;
                self.pre_qr_folder = Some(folder.to_owned());
            } else if chosen {
                self.pre_qr_kind = 3;
            }
        }
        let shown = self.backup_shown && !restored;
        let needs_choice = !restored && !self.pre_qr_done && !shown;
        let media = self
            .messages
            .read(cx)
            .download_folder()
            .map(|folder| folder.display().to_string());
        let default_path = natizap_backup::default_media_folder().map_or_else(
            || "Downloads\\YAYAChats".to_owned(),
            |folder| folder.display().to_string(),
        );
        let mut bar = div().flex().flex_col().gap_2().px_5().py_3()
            .child(div().text_size(px(12.5)).text_color(rgb(theme.muted))
                .child(if restored {
                    cx.tr("Backup restored. Scan the QR code to link; your chats and media are already here.")
                } else if needs_choice {
                    cx.tr("Choose media folder before linking. Downloads will go directly to this folder.")
                } else {
                    cx.tr("Scan the QR code to link.")
                }))
            .when_some(media, |bar, media| bar.child(
                div().text_size(px(12.5)).text_color(rgb(theme.muted))
                    .child(format!("{} {media}", cx.tr("Media folder:")))));
        if shown {
            bar = bar.child(
                div().flex().gap_3().child(
                    Button::new("pairing-restore-back")
                        .label(cx.tr("Back to media choice"))
                        .variant(ButtonVariant::Secondary)
                        .on_click(cx.listener(|root, _, _, cx| {
                            root.backup_shown = false;
                            cx.notify();
                        })),
                ),
            );
        }
        let body: AnyElement = if shown {
            let backups = self.shared.backups.clone();
            if self.backup_settings.is_none() {
                let settings =
                    cx.new(|cx| natizap_backup::BackupSettings::new_restore_only(backups, cx));
                cx.subscribe(
                    &settings,
                    |root, _, picked: &natizap_backup::MediaFolderPicked, cx| {
                        // Back to the choice window with this folder
                        // preselected; Continue still gates the QR.
                        root.pre_qr_kind = 1;
                        root.pre_qr_folder = picked.0.clone();
                        if root.pre_qr_folder.is_none() {
                            root.pre_qr_kind = 3;
                        }
                        root.backup_shown = false;
                        cx.notify();
                    },
                )
                .detach();
                cx.subscribe(
                    &settings,
                    |root, _, _: &natizap_backup::RestoreSkipped, cx| {
                        root.backup_shown = false;
                        cx.notify();
                    },
                )
                .detach();
                self.backup_settings = Some(settings);
            }
            let settings = self.backup_settings.clone().unwrap();
            div()
                .id("backup-restore-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(settings)
                .into_any_element()
        } else if needs_choice {
            let kind = self.pre_qr_kind;
            let folder = self.pre_qr_folder.clone();
            let ready = kind == 3 || ((kind == 1 || kind == 2) && folder.is_some());
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .w(px(520.0))
                        .flex()
                        .flex_col()
                        .gap_3()
                        .p_5()
                        .rounded(px(16.0))
                        .bg(rgb(theme.panel))
                        .border_1()
                        .border_color(rgb(theme.line))
                        .child(
                            div()
                                .text_size(px(16.0))
                                .child(cx.tr("Choose media folder")),
                        )
                        .child(
                            Button::new("pre-qr-existing")
                                .label(cx.tr("Use existing Media folder"))
                                .variant(if kind == 1 {
                                    ButtonVariant::Primary
                                } else {
                                    ButtonVariant::Secondary
                                })
                                .on_click(
                                    cx.listener(move |root, _, _, cx| root.pick_pre_qr(1, cx)),
                                ),
                        )
                        .child(
                            Button::new("pre-qr-new")
                                .label(cx.tr("Use new Media folder"))
                                .variant(if kind == 2 {
                                    ButtonVariant::Primary
                                } else {
                                    ButtonVariant::Secondary
                                })
                                .on_click(
                                    cx.listener(move |root, _, _, cx| root.pick_pre_qr(2, cx)),
                                ),
                        )
                        .child(
                            Button::new("pre-qr-default")
                                .label(format!("{} {default_path}", cx.tr("Use default folder")))
                                .variant(if kind == 3 {
                                    ButtonVariant::Primary
                                } else {
                                    ButtonVariant::Secondary
                                })
                                .on_click(cx.listener(|root, _, _, cx| {
                                    root.pre_qr_kind = 3;
                                    root.pre_qr_folder = None;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("pre-qr-restore")
                                .label(cx.tr("Restore backup"))
                                .variant(ButtonVariant::Secondary)
                                .on_click(cx.listener(|root, _, _, cx| {
                                    root.backup_shown = true;
                                    cx.notify();
                                })),
                        )
                        .children(folder.map(|folder| {
                            div()
                                .text_size(px(12.5))
                                .text_color(rgb(theme.muted))
                                .child(folder.display().to_string())
                        }))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(rgb(theme.muted))
                                .child(cx.tr("QR appears after you choose.")),
                        )
                        .when(ready, |card| {
                            card.child(
                                div().flex().justify_end().child(
                                    Button::new("pre-qr-continue")
                                        .label(cx.tr("Continue"))
                                        .on_click(cx.listener(|root, _, _, cx| {
                                            let folder = if root.pre_qr_kind == 3 {
                                                None
                                            } else {
                                                root.pre_qr_folder.clone()
                                            };
                                            root.messages.update(cx, |log, cx| {
                                                log.set_download_folder(folder, cx);
                                            });
                                            root.pre_qr_done = true;
                                            cx.notify();
                                        })),
                                ),
                            )
                        }),
                )
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_h_0()
                .child(self.pairing.clone())
                .into_any_element()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(bar)
            .child(body)
            .into_any_element()
    }

    /// The media-folder window after a fresh link, when no media
    /// choice was made before linking: the default folder (path
    /// shown) or an existing folder browsed for, then OK.
    fn media_ask_card(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let picked = self.media_ask.clone()?;
        let theme = *cx.theme();
        let default_path = natizap_backup::default_media_folder().map_or_else(
            || "Downloads\\YAYAChats".to_owned(),
            |folder| folder.display().to_string(),
        );
        let card = div()
            .w(px(460.0))
            .flex()
            .flex_col()
            .gap_3()
            .p_5()
            .rounded(px(16.0))
            .bg(rgb(theme.panel))
            .border_1()
            .border_color(rgb(theme.line))
            .child(
                div()
                    .text_size(px(16.0))
                    .child(cx.tr("Media folder")),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr(
                        "Your device is linked. Choose where media goes on this device; coming media goes there too.",
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("media-ask-default")
                            .label(cx.tr("Use default media folder"))
                            .variant(if picked.is_none() {
                                ButtonVariant::Primary
                            } else {
                                ButtonVariant::Secondary
                            })
                            .on_click(cx.listener(|root, _, _, cx| {
                                root.media_ask = Some(None);
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(theme.muted))
                            .child(default_path),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("media-ask-existing")
                            .label(cx.tr("I have existing media folder"))
                            .variant(if picked.is_some() {
                                ButtonVariant::Primary
                            } else {
                                ButtonVariant::Secondary
                            })
                            .on_click(cx.listener(|root, _, _, cx| {
                                let picking = cx.prompt_for_paths(PathPromptOptions {
                                    files: false,
                                    directories: true,
                                    multiple: false,
                                    prompt: Some(cx.tr("Use this media folder").into()),
                                });
                                cx.spawn(async move |root, cx| {
                                    let folder = match picking.await {
                                        Ok(Ok(Some(mut paths))) if !paths.is_empty() => {
                                            paths.swap_remove(0)
                                        }
                                        _ => return,
                                    };
                                    let _ = root.update(cx, |root, cx| {
                                        root.media_ask = Some(Some(folder));
                                        cx.notify();
                                    });
                                })
                                .detach();
                            })),
                    )
                    .children(picked.clone().map(|folder| {
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(theme.muted))
                            .child(folder.display().to_string())
                    })),
            )
            .child(
                div().flex().justify_end().child(
                    Button::new("media-ask-ok")
                        .label(cx.tr("OK"))
                        .on_click(cx.listener(|root, _, _, cx| {
                            let folder = root.media_ask.take().flatten();
                            root.messages.update(cx, |log, cx| {
                                log.set_download_folder(folder, cx);
                            });
                            cx.notify();
                        })),
                ),
            );
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb(theme.deep).opacity(0.72))
                .child(card)
                .into_any_element(),
        )
    }

    /// Backup progress pill, and the finished line with its
    /// Dismiss button until pressed. fix586: the focused
    /// pane puts it in the playing audio's row, right of the
    /// audio controls; with no audio row shown it floats at
    /// the main window's top right instead (fix583), so it
    /// stays visible from Settings/Wallet/etc. Never over
    /// the composer.
    pub(super) fn backup_pill(&self, cx: &mut Context<Self>) -> Option<Div> {
        let banner = self.shared.backups.read(cx).banner()?;
        let theme = *cx.theme();
        let mut card = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .rounded_full()
            .bg(rgb(theme.raised))
            .child(div().text_xs().child(banner.text.clone()));
        if let Some(percent) = banner.percent {
            card = card.child(
                div()
                    .h(px(6.0))
                    .w(px(120.0))
                    .rounded_full()
                    .bg(rgb(theme.deep))
                    .child(
                        div()
                            .h_full()
                            .w(px(120.0 * percent as f32 / 100.0))
                            .rounded_full()
                            .bg(rgb(theme.accent)),
                    ),
            );
        }
        if banner.finished {
            card = card.child(
                div().flex().child(
                    Button::new("backup-banner-dismiss")
                        .label(cx.tr("Dismiss"))
                        .variant(ButtonVariant::Secondary)
                        .on_click(cx.listener(|root, _, _, cx| {
                            root.shared
                                .backups
                                .update(cx, |backups, cx| backups.dismiss_banner(cx));
                        })),
                ),
            );
        }
        Some(card)
    }

    /// The backup pill floating at the main window's top
    /// right, for when no audio row is shown to carry it
    /// right of the audio controls (fix586): no voice note
    /// playing in the focused pane, or a place that replaces
    /// the panes (Wallet/Tasks/Channels). Under the azkar
    /// pill when that shows: never over either.
    fn backup_pill_floating(&self, cx: &mut Context<Self>) -> Option<Div> {
        let panes_shown = match self.place {
            Place::Topics | Place::Tasks => false,
            Place::Channels => self
                .numbered_pane_views()
                .iter()
                .any(|(_, view)| view.read(cx).has_overlay()),
            _ => true,
        };
        if panes_shown && self.focused_view().read(cx).voice_bar().is_some() {
            return None;
        }
        let card = self.backup_pill(cx)?;
        let azkar_showing = self.azkar_float.is_none()
            && natizap_ui::prayer_enabled()
            && self
                .places
                .prayer
                .as_ref()
                .is_some_and(|pane| pane.read(cx).azkar().is_some());
        Some(
            div()
                .absolute()
                .top(TITLE_STRIP_HEIGHT + px(if azkar_showing { 56.0 } else { 8.0 }))
                .right(px(12.0))
                .child(card),
        )
    }

    /// The relink banner floating over the chats after WhatsApp
    /// unlinked this device (401 device_removed): the window, the
    /// rail with the other accounts, the chat list and the open
    /// conversation all stay where they were, and linking again
    /// -- by QR code, or with a phone number -- starts from here.
    /// Nothing is deleted; the pairing screen (behind the
    /// media-folder choice, as before every linking) replaces the
    /// chats only once linking is actually under way.
    fn unlinked_banner(&self, cx: &mut Context<Self>) -> Option<Div> {
        if !matches!(self.session.read(cx).state(), SessionState::LoggedOut) {
            return None;
        }
        Some(
            div()
                .absolute()
                .top_3()
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_2()
                        .child(
                            Alert::new(AlertTone::Error, cx.tr("This computer was unlinked"))
                                .description(cx.tr(
                                    "WhatsApp removed this device. Your chats and history stay on this computer — nothing was deleted. Link again to send and receive.",
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(
                                    Button::new("relink-qr")
                                        .label(cx.tr("Link again"))
                                        .on_click(cx.listener(|root, _, _, cx| {
                                            root.pairing
                                                .update(cx, |pairing, cx| pairing.link_by_qr(cx));
                                        })),
                                )
                                .child(
                                    Button::new("relink-phone")
                                        .label(cx.tr("Link with phone number instead"))
                                        .variant(ButtonVariant::Secondary)
                                        .on_click(cx.listener(|root, _, _, cx| {
                                            root.pairing.update(cx, |pairing, cx| {
                                                pairing.link_by_phone(cx);
                                            });
                                        })),
                                ),
                        ),
                ),
        )
    }

    /// The window's content, laid out for a window `width` wide, with the
    /// title `strip` where it belongs (its room left empty without one).
    pub(super) fn content(
        &mut self,
        width: Pixels,
        strip: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !self.shows_chats(cx) {
            self.saw_pairing = true;
            // Restoring can come before linking: the backups page opens
            // over the pairing screen, and after the restart the QR
            // code links again (the link is never in a backup).
            let main = self.pairing_or_backup(cx);
            // An account being linked leaves the way back to the others.
            if self.shared.accounts.read(cx).others().next().is_none() {
                return under_strip(strip, main).into_any_element();
            }
            let row = div()
                .size_full()
                .flex()
                .child(self.other_accounts(Rail::new(), cx))
                .child(div().flex_1().min_w_0().h_full().child(main));
            return under_strip(strip, row).into_any_element();
        }
        // Only linking through this run's pairing screen spends
        // these. A restore's auto restart can briefly show
        // Connected on the kept link before WhatsApp answers
        // device_removed; that frame is not a new linking, and
        // spending the restored state there put the media
        // window back in front of the restore's QR code when
        // Link again was pressed. The marker therefore stands
        // until a pairing screen actually shown in this run
        // links: after restore + restart the QR shows direct,
        // with no media-window check again. An explicit log
        // out still trims the marker from conversation.conf
        // (and forces restart), so its next pairing stands
        // behind the media window as always.
        if self.saw_pairing && self.session.read(cx).is_linked() {
            // Linked through the pairing screen: the next
            // pairing in this run (add account) stands behind
            // the media window again.
            self.pre_qr_done = false;
            self.pre_qr_kind = 0;
            self.pre_qr_folder = None;
            // Linking spends the one-time restored state.
            if self.messages.read(cx).restore_done() {
                self.messages
                    .update(cx, |log, cx| log.clear_restore_done(cx));
            }
        }
        if self.chat_only.is_some() {
            // A chat's own window: the title strip and the
            // conversation alone — no rail, no chat list, no other
            // places. The forward picker still opens over it, and a
            // call docked over the chat still shows in its area.
            let area = div()
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .flex()
                .flex_col()
                .px_3()
                .pb_3();
            return div()
                .size_full()
                .relative()
                .flex()
                .flex_col()
                .child(strip_room(strip))
                .child(self.chat_area(area, cx))
                .children(self.unlinked_banner(cx))
                .children(self.profile_sheet(width, *cx.theme(), cx))
                .children(self.picker.clone())
                .into_any_element();
        }
        // A fresh link in this window with no media choice made
        // before linking asks once where media goes; a choice
        // already made (restore or existing folder) asks nothing.
        if self.saw_pairing
            && self.media_ask.is_none()
            && !self.messages.read(cx).media_folder_chosen()
        {
            self.media_ask = Some(None);
        }
        if self.messages.read(cx).media_folder_chosen() {
            self.saw_pairing = false;
        }
        let media_ask = self.media_ask_card(cx);
        let reconnecting = matches!(self.session.read(cx).state(), SessionState::Reconnecting);
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .child(self.places(width, strip, cx))
            .child(self.call_views.panel.clone())
            .child(self.call_views.card.clone())
            // The azan card floats over any place, like the ringing
            // call card; it draws nothing while no azan rings.
            .children(self.azan_card(cx))
            // The changelog card on the first start of a newer
            // version, like the azan card; nothing later.
            .children(self.changelog_card(cx))
            // The azkar pill under the title strip's right end.
            .children(self.azkar_pill(cx))
            // fix586: backup progress right of the audio
            // controls when the audio row shows; floating top
            // right on the main window otherwise.
            .children(self.backup_pill_floating(cx))
            .child(self.call_views.picker.clone())
            .children(media_ask)
            // Unlinked by WhatsApp: the relink banner floats over
            // the chats, which stay readable, instead of the
            // pairing screen replacing the whole window.
            .children(self.unlinked_banner(cx))
            // Chats stay readable offline, so the news floats over them
            // instead of replacing them.
            .when(reconnecting, |content| {
                content.child(
                    div()
                        .absolute()
                        .top_3()
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(
                            Alert::new(AlertTone::Warning, cx.tr("Reconnecting…")).description(
                                cx.tr("The connection dropped. YAYAChats keeps trying."),
                            ),
                        ),
                )
            })
            .into_any_element()
    }

    /// The rail and the side column reaching the window's top, and beside
    /// them the title `strip` over the conversation and the profile, with
    /// what opens over them all.
    fn places(
        &mut self,
        width: Pixels,
        strip: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = *cx.theme();
        self.fit_side(f32::from(width), cx);
        let mode = self.arrangement.mode;
        // Chats side by side take the side column's room when the window
        // is too narrow for the column and two of them.
        let split = self.panes.is_split();
        // A chat list the user hid leaves its room to the chat area,
        // keeping only the strip that shows it again.
        let hidden = self.chat_list_hidden(cx);
        let side_width = self.width_of(Part::Side, cx);
        let side_room = if hidden {
            HIDDEN_STRIP_ROOM
        } else {
            side_width
        };
        let roomy = f32::from(width) - RAIL_WIDTH - side_room >= 2.0 * LEAST_CONVERSATION;
        let side_shown = !hidden && mode != SideMode::Drawer && (!split || roomy);
        let show_strip = hidden.then(|| self.hidden_strip(theme, cx));
        let drawer = self.drawer(theme, cx);
        // While a call is under way its bar floats over the chats
        // column; the column moves down clear of it, so the bar never
        // covers the "Chats" heading or the Search box.
        let in_call = self.desk.read(cx).call(cx).is_some();
        let side = side_shown.then(|| {
            div()
                .h_full()
                .flex()
                .flex_col()
                .when(in_call, |col| col.pt(px(44.0)))
                .child(div().flex_1().min_h_0().child(Self::resizable(
                    Part::Side,
                    self.side_sheet(side_width, theme),
                    cx,
                )))
                .into_any_element()
        });
        let profile = self.profile_sheet(width, theme, cx);
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .relative()
            .flex()
            .px_2()
            .pb_2()
            // A handle is let go wherever the pointer is.
            .on_drop(cx.listener(|this, _: &Resizing, _, cx| this.end_resizing(cx)))
            .child(
                div()
                    .h_full()
                    .flex()
                    .gap_1()
                    .pt_2()
                    .child(self.rail(cx))
                    .children(side),
            )
            .map(|row| {
                // A list folded by a narrow window has no width to drag.
                if side_shown && mode == SideMode::Open {
                    row.child(self.handle(Part::Side, theme, cx))
                } else {
                    row.child(handle_room())
                }
            })
            .children(show_strip)
            .child(
                // The title strip takes a row of its own over the chat
                // area, in the theme's colour: floating it over the
                // panes covered their tabs once it had a background.
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .relative()
                    .flex()
                    .flex_col()
                    .child(strip_room(strip))
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .relative()
                            .flex()
                            .child(
                                // Free to shrink below what it holds, so a long line in it
                                // is cut or wrapped instead of pushing it past the window.
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .flex()
                                    .flex_col()
                                    .map(|chat| self.chat_area(chat, cx)),
                            )
                            .children(profile),
                    ),
            )
            // The call bar floats over the chats column; the column
            // moves down clear of it while a call is under way (see
            // `side` above), so it covers neither the heading nor
            // Search. With no call it draws nothing and blocks nothing.
            .child(
                div()
                    .absolute()
                    .top(px(20.0))
                    .left(px(8.0 + RAIL_WIDTH + 4.0))
                    // Wider than the chats column when the call needs
                    // it (timer, recording badge and seven controls
                    // crowded into the column merged into one strip),
                    // anchored at its left so a short pill still sits
                    // over the chats and only a long one reaches past.
                    .w(px(side_width.max(500.0)))
                    .px_2()
                    .flex()
                    .justify_start()
                    .child(self.call_views.bar.clone()),
            )
            .children(drawer)
            .children(self.picker.clone())
            .children(self.new_group.clone())
            .children(self.settings.clone())
            .children(self.status_viewer.clone())
            .children(self.status_composer.clone())
            .into_any_element()
    }

    /// The side column slid out over a narrow window, when the rail asked
    /// for it, over a scrim that slides it in again when clicked.
    fn drawer(&self, theme: Theme, cx: &mut Context<Self>) -> Option<Div> {
        if !self.arrangement.drawer {
            return None;
        }
        let width = self.shared.layout.read(cx).span(Part::Side).open_size();
        Some(
            div()
                .absolute()
                .inset_0()
                .child(
                    div()
                        .id("drawer-scrim")
                        .absolute()
                        .inset_0()
                        .bg(theme.scrim)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.arrangement.drawer = false;
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .absolute()
                        .top_3()
                        .bottom_3()
                        .left(px(DRAWER_LEFT))
                        .occlude()
                        .child(slide_in(
                            "side-drawer",
                            self.side_sheet(width, theme)
                                .map(|drawer| theme.glass(drawer)),
                            -24.0,
                        )),
                ),
        )
    }

    /// The slim strip standing where the hidden chat list was, beside
    /// the rail: its one button shows the list again, so hiding it
    /// never strands the way back.
    fn hidden_strip(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        div()
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .pt_3()
            .pr_2()
            .child(
                sheet(theme)
                    .w(px(HIDDEN_STRIP_WIDTH))
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .pt_2()
                    .child(
                        Button::new("show-chat-list")
                            .icon(Icon::Sidebar)
                            .variant(ButtonVariant::Ghost)
                            .round()
                            .tooltip(cx.tr("Show chat list"))
                            .on_click(cx.listener(|root, _, _, cx| {
                                root.set_chat_list_hidden(false, cx);
                            })),
                    ),
            )
    }

    /// The side column: the chat list, or the place the rail shows, or
    /// the account's own profile over them.
    fn side_sheet(&self, width: f32, theme: Theme) -> Div {
        let pane = sheet(theme).w(px(width)).h_full().flex_none();
        if let Some(profile) = self.own_profile.clone().filter(|_| self.own_shown) {
            return pane.child(slide_in(
                SharedString::from(format!("own-profile-{}", profile.entity_id())),
                div().size_full().child(profile),
                -24.0,
            ));
        }
        match self.place {
            Place::Status if let Some(status) = &self.places.status => pane.child(status.clone()),
            Place::Calls if let Some(calls) = &self.places.calls => pane.child(calls.clone()),
            Place::Calendar if let Some(calendar) = &self.places.calendar => {
                pane.child(calendar.clone())
            }
            Place::Tasks if let Some(tasks) = &self.places.tasks => pane.child(tasks.clone()),
            Place::Topics if let Some(topics) = &self.places.topics => {
                pane.child(topics.clone())
            }
            Place::Football if let Some(football) = &self.places.football => {
                pane.child(football.clone())
            }
            Place::Prayer if let Some(prayer) = &self.places.prayer => pane.child(prayer.clone()),
            Place::Channels if let Some((list, _)) = &self.places.channels => {
                pane.child(list.clone())
            }
            Place::Communities if let Some(communities) = &self.places.communities => {
                pane.child(communities.clone())
            }
            _ => pane.child(self.chat_list.clone()),
        }
    }

    /// The profile open, if one is. Each slides in from the side it opens
    /// on: beside the conversation, behind a handle resizing it, when a
    /// window `width` wide has room for both, over it otherwise, so the
    /// conversation never shrinks to nothing.
    fn profile_sheet(&self, width: Pixels, theme: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let profile = self.profile.clone()?;
        let id = SharedString::from(format!("profile-{}", profile.entity_id()));
        let wide = self.width_of(Part::Profile, cx);
        // A hidden chat list takes only its strip's room.
        let side_room = if self.chat_list_hidden(cx) {
            HIDDEN_STRIP_ROOM
        } else {
            self.width_of(Part::Side, cx)
        };
        let beside = self.arrangement.mode == SideMode::Open
            && f32::from(width) - RAIL_WIDTH - side_room - wide >= LEAST_CONVERSATION;
        // No slide-in: a stalled animation left a blank sheet on
        // open and close. The panel shows and goes at once.
        let _ = id;
        let panel = div().size_full().child(profile);
        Some(if beside {
            let sheet = sheet(theme).w(px(wide)).h_full().flex_none().child(panel);
            Self::resizable(
                Part::Profile,
                div()
                    .h_full()
                    .flex()
                    .flex_none()
                    .child(self.handle(Part::Profile, theme, cx))
                    .child(sheet),
                cx,
            )
        } else {
            div()
                .absolute()
                .top_0()
                .right_0()
                .bottom_0()
                .w(px(wide))
                .rounded(px(SHEET_RADIUS))
                .bg(rgb(theme.panel))
                .map(|over| theme.glass(over))
                // Over the conversation: its clicks stay here, or the
                // header below would open the profile again.
                .occlude()
                .child(panel)
        })
    }
}

/// The sheet the call's stage sits on in the chat's area. Its inset
/// keeps the stage's square corners inside the sheet's round ones: GPUI
/// clips to rectangles only.
fn call_sheet(theme: Theme) -> Div {
    sheet(theme).mx_3().mt_1().mb_2().p_2()
}

/// A sheet of glass resting on the window: the side column, or a profile
/// beside the conversation. What it holds draws on its fill.
fn sheet(theme: Theme) -> Div {
    div()
        .rounded(px(SHEET_RADIUS))
        .bg(rgb(theme.panel))
        .map(|sheet| theme.glass_low(sheet))
}

/// The room the title strip takes, holding it when there is one.
fn strip_room(strip: Option<AnyElement>) -> Div {
    div().h(TITLE_STRIP_HEIGHT).flex_none().children(strip)
}

/// `body` under the title `strip` across the window, clear of macOS's
/// window buttons.
pub(super) fn under_strip(strip: Option<AnyElement>, body: impl IntoElement) -> Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(strip_room(strip).pl(window_buttons_room()))
        .child(div().flex_1().min_h_0().child(body))
}
