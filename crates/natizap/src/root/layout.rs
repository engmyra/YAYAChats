//! The main window's layout: the rail, the side column, the conversation
//! and a profile beside or over it, and what floats above them.

use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Div, PathPromptOptions, Pixels, SharedString, div, px, rgb,
};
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
const DRAWER_LEFT: f32 = 12.0 + RAIL_WIDTH + 8.0;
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

    /// Pairing with no backup but an existing media folder: pick
    /// it before linking and its index relinks the files to their
    /// bubbles as history arrives, expired WhatsApp links or not.
    /// The choice is kept as the download folder, as in Settings.
    fn choose_pairing_media_folder(&mut self, existing: bool, cx: &mut Context<Self>) {
        let messages = self.messages.downgrade();
        let picking = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(
                cx.tr(if existing {
                    "Use this media folder"
                } else {
                    "Use this folder for media"
                })
                .into(),
            ),
        });
        cx.spawn(async move |_, cx| {
            let folder = match picking.await {
                Ok(Ok(Some(mut paths))) if !paths.is_empty() => paths.swap_remove(0),
                _ => return,
            };
            let _ = messages.update(cx, |log, cx| {
                log.set_download_folder(Some(folder), cx);
            });
        })
        .detach();
    }

    /// The pairing screen, or the backups page over it while restoring
    /// before linking, with the way between them at the top.
    fn pairing_or_backup(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let shown = self.backup_shown;
        let media = self
            .messages
            .read(cx)
            .download_folder()
            .map(|folder| folder.display().to_string());
        // The options sit on top, above the QR code, with what
        // they mean above them: choose first, then link.
        let mut bar = div()
            .flex()
            .flex_col()
            .gap_2()
            .px_5()
            .py_3()
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(
                        cx.tr("Before linking, choose first, then scan the QR code. \
                         Restore a backup, use your existing media folder so old \
                         downloads stay linked to their messages, or change the \
                         media folder. Media default: Downloads\\YAYAChats. Change \
                         it before linking if restored and coming media should go \
                         elsewhere."),
                    ),
            )
            .when_some(media, |bar, media| {
                bar.child(
                    div()
                        .text_size(px(12.5))
                        .text_color(rgb(theme.muted))
                        .child(format!("{} {media}", cx.tr("Media folder:"))),
                )
            });
        let mut options = div().flex().flex_wrap().items_center().gap_3();
        if shown {
            options = options.child(
                Button::new("pairing-restore-first")
                    .label(cx.tr("Back to linking"))
                    .variant(ButtonVariant::Secondary)
                    .on_click(cx.listener(|root, _, _, cx| {
                        root.backup_shown = false;
                        cx.notify();
                    })),
            );
        } else {
            options =
                options
                    .child(
                        Button::new("pairing-restore-first")
                            .label(cx.tr("Restore backup"))
                            .on_click(cx.listener(|root, _, _, cx| {
                                root.backup_shown = true;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("pairing-media-folder")
                            .label(cx.tr("Use existing media folder"))
                            .variant(ButtonVariant::Secondary)
                            .on_click(cx.listener(|root, _, _, cx| {
                                root.choose_pairing_media_folder(true, cx)
                            })),
                    )
                    .child(
                        Button::new("pairing-change-media-folder")
                            .label(cx.tr("Change media folder"))
                            .variant(ButtonVariant::Secondary)
                            .on_click(cx.listener(|root, _, _, cx| {
                                root.choose_pairing_media_folder(false, cx)
                            })),
                    );
        }
        bar = bar.child(options);
        let body: AnyElement = if shown {
            let backups = self.shared.backups.clone();
            let settings = self
                .backup_settings
                .get_or_insert_with(|| {
                    cx.new(|cx| natizap_backup::BackupSettings::new_restore_only(backups, cx))
                })
                .clone();
            div()
                .id("backup-restore-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(settings)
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

    /// The window's content, laid out for a window `width` wide, with the
    /// title `strip` where it belongs (its room left empty without one).
    pub(super) fn content(
        &mut self,
        width: Pixels,
        strip: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !self.shows_chats(cx) {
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
                .children(self.profile_sheet(width, *cx.theme(), cx))
                .children(self.picker.clone())
                .into_any_element();
        }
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
            // The azkar pill under the title strip's right end.
            .children(self.azkar_pill(cx))
            .child(self.call_views.picker.clone())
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
            .px_3()
            .pb_3()
            // A handle is let go wherever the pointer is.
            .on_drop(cx.listener(|this, _: &Resizing, _, cx| this.end_resizing(cx)))
            .child(
                div()
                    .h_full()
                    .flex()
                    .gap_2()
                    .pt_3()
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
                    .left(px(12.0 + RAIL_WIDTH + 8.0))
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
