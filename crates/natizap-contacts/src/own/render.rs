//! How your profile looks: the picture with its menu, and each line with
//! the field it is written in.

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Div, FontWeight, MouseButton, MouseDownEvent, ObjectFit,
    SharedString, Window, anchored, deferred, div, img, px, rgb, svg,
};
use natizap_protocol::Me;
use natizap_ui::theme::{ActiveTheme as _, DISPLAY_FONT, Theme};
use natizap_ui::{Button, ButtonVariant, Icon, Menu, Switch, Tr as _, avatar, separator};

use super::field::Field;
use super::{
    COVER, COVERED_PICTURE, Loaded, OwnProfile, OwnProfileAddAccount, OwnProfileClosed,
    OwnProfileLogOut, PICTURE,
};
use crate::business_view::business_info;

impl Render for OwnProfile {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let picture_error = self
            .error
            .as_ref()
            .filter(|(field, _)| field.is_none())
            .map(|(_, why)| error_line(why.clone(), theme));
        div()
            .id("own-profile")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .flex()
            .flex_col()
            .text_color(rgb(theme.text))
            .child(title_bar(cx))
            .child(
                div()
                    .id("own-profile-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .items_center()
                    .children(self.cover.clone().map(|cover| {
                        img(cover)
                            .w_full()
                            .h(px(COVER))
                            .flex_none()
                            .object_fit(ObjectFit::Cover)
                    }))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_2()
                            .px_6()
                            .pb_8()
                            .when(self.cover.is_none(), Styled::pt_8)
                            .child(self.picture_view(cx))
                            .children(picture_error)
                            .child(div().w_full().py_4().child(separator(theme)))
                            .child(self.line(Field::Name, cx))
                            .child(self.line(Field::About, cx))
                            .child(phone_line(&self.me, theme, cx))
                            // Under Phone, in the body itself: a
                            // footer pinned under the scroll did
                            // not show on his build.
                            .child(div().w_full().pt_4().child(self.log_out_button(cx)))
                            .children(
                                match &self.business {
                                    Loaded::Ready(business) => business.as_ref(),
                                    Loaded::Loading | Loaded::Failed => None,
                                }
                                .map(|business| {
                                    div()
                                        .w_full()
                                        .flex()
                                        .flex_col()
                                        .gap_3()
                                        .child(div().w_full().py_4().child(separator(theme)))
                                        .child(
                                            div()
                                                .font_family(DISPLAY_FONT)
                                                .text_size(px(16.0))
                                                .font_weight(FontWeight::BOLD)
                                                .child(cx.tr("Business info")),
                                        )
                                        .child(business_info(business, theme, cx))
                                        .child(
                                            div()
                                                .text_size(px(12.5))
                                                .text_color(rgb(theme.muted))
                                                .child(
                                                    cx.tr("Change these from WhatsApp Business \
                                                     on your phone."),
                                                ),
                                        )
                                }),
                            ), // Add/Log out live under Phone above;
                               // a second copy here showed twice.
                    ),
            )
            .children(self.picture_menu(cx))
    }
}

impl OwnProfile {
    /// Log out at the foot of the profile, red, asking with a second
    /// click first, as Settings -> Accounts does.
    fn log_out_button(&self, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        let confirming = self.confirming_log_out;
        div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .gap_2()
            .child(
                Button::new("own-profile-add-account")
                    .icon(Icon::Plus)
                    .label(cx.tr("Add account"))
                    .variant(ButtonVariant::Secondary)
                    .tooltip(cx.tr("Link another WhatsApp number"))
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.emit(OwnProfileAddAccount);
                    })),
            )
            .child(
                Button::new("own-profile-log-out")
                    .label(cx.tr(if confirming {
                        "Log out for good"
                    } else {
                        "Log out"
                    }))
                    .variant(ButtonVariant::Danger)
                    .tooltip(cx.tr("Unlink this device from your phone"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.confirming_log_out {
                            this.confirming_log_out = false;
                            let delete_downloads = !this.keep_downloads;
                            let make_backup = this.make_backup;
                            this.keep_downloads = true;
                            this.make_backup = false;
                            cx.emit(OwnProfileLogOut {
                                delete_downloads,
                                make_backup,
                            });
                        } else {
                            this.confirming_log_out = true;
                            this.keep_downloads = true;
                            this.make_backup = false;
                        }
                        cx.notify();
                    })),
            )
            .when(confirming, |slot| {
                let weak = cx.weak_entity();
                let weak_backup = cx.weak_entity();
                slot.child(
                    div()
                        .text_size(px(12.5))
                        .text_color(rgb(theme.muted))
                        .child(cx.tr("Your phone stops listing this device; linking \
                             again is needed to come back.")),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(rgb(theme.muted))
                        .child(cx.tr("Account data is deleted; no backup copy is left behind.")),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            Switch::new("own-profile-log-out-downloads", self.keep_downloads)
                                .on_toggle(move |on, _, cx| {
                                    let _ = weak.update(cx, |this, cx| {
                                        this.keep_downloads = on;
                                        cx.notify();
                                    });
                                }),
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
                            Switch::new("own-profile-log-out-backup", self.make_backup).on_toggle(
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
            })
    }

    /// The picture, or your initials; a click on it offers to change it.
    fn picture_view(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = *cx.theme();
        let initials = self.me.name.clone().unwrap_or_default();
        let size = if self.cover.is_some() {
            COVERED_PICTURE
        } else {
            PICTURE
        };
        let picture = match &self.picture {
            Some(picture) => div().size(px(size)).child(
                img(picture.clone())
                    .size_full()
                    .rounded_full()
                    .object_fit(ObjectFit::Cover),
            ),
            None => avatar(self.me.phone.as_str(), &initials, None, px(size)),
        };
        div()
            .id("own-picture")
            .relative()
            .rounded_full()
            // Over a banner, it overlaps its foot, ringed by the panel.
            .when(self.cover.is_some(), |ring| {
                ring.mt(px(-size / 2.0))
                    .border_4()
                    .border_color(rgb(theme.panel))
            })
            .cursor_pointer()
            .group("own-picture")
            .when(self.uploading, |ring| ring.opacity(0.5))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|profile, event: &MouseDownEvent, _, cx| {
                    profile.picture_menu = Some(event.position);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(picture)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_1()
                    .bg(theme.scrim)
                    .text_size(px(12.5))
                    .invisible()
                    .group_hover("own-picture", Styled::visible)
                    .child(
                        svg()
                            .path(Icon::Camera.path())
                            .size(px(24.0))
                            .text_color(rgb(theme.text)),
                    )
                    .child(cx.tr(if self.uploading {
                        "Updating…"
                    } else {
                        "Change photo"
                    })),
            )
    }

    fn picture_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let position = self.picture_menu?;
        let view = cx.weak_entity();
        let uploading = view.clone();
        let mut menu = Menu::new().action(Icon::Camera, cx.tr("Upload photo"), move |_, cx| {
            let _ = uploading.update(cx, OwnProfile::upload_picture);
        });
        if self.picture.is_some() {
            let removing = view.clone();
            menu = menu.danger(Icon::Trash, cx.tr("Remove photo"), move |_, cx| {
                let _ = removing.update(cx, OwnProfile::remove_picture);
            });
        }
        let menu = menu.on_dismiss(move |_, cx| {
            let _ = view.update(cx, |profile, cx| {
                profile.picture_menu = None;
                cx.notify();
            });
        });
        Some(
            deferred(
                anchored()
                    .position(position)
                    .snap_to_window_with_margin(px(8.0))
                    .child(menu),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    /// A line of the profile: its label and value with a pencil to change
    /// it, or the field it is written in.
    fn line(&self, field: Field, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        let row = div().w_full().flex().flex_col().gap_1().py_2().child(
            div()
                .text_size(px(12.5))
                .text_color(rgb(theme.muted))
                .child(cx.tr(field.label())),
        );
        let error = self
            .error
            .as_ref()
            .filter(|(failed, _)| *failed == Some(field))
            .map(|(_, why)| error_line(why.clone(), theme));
        if let Some(editing) = self
            .editing
            .as_ref()
            .filter(|editing| editing.field == field)
        {
            return row
                .child(
                    div()
                        .flex()
                        .items_end()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .pb_1()
                                .border_b_2()
                                .border_color(rgb(theme.text))
                                .text_size(px(15.0))
                                .child(editing.input.clone()),
                        )
                        .child(
                            Button::new(("save-own", field as usize))
                                .icon(Icon::Check)
                                .variant(ButtonVariant::Ghost)
                                .round()
                                .tooltip(cx.tr("Save (Enter)"))
                                .on_click(cx.listener(move |profile, _, _, cx| {
                                    let Some(editing) = &profile.editing else {
                                        return;
                                    };
                                    let text = editing.input.read(cx).text().to_owned();
                                    profile.save(field, &text, cx);
                                })),
                        ),
                )
                .children(error);
        }
        let saving = self
            .saving
            .as_ref()
            .filter(|(saving, _)| *saving == field)
            .map(|(_, text)| text.clone());
        let (text, dim) = match (&saving, self.value(field)) {
            (Some(text), _) => (text.clone(), true),
            (None, Some(text)) => (text, false),
            (None, None) if field == Field::About && self.about == Loaded::Loading => {
                (cx.tr("Loading…").to_owned(), true)
            }
            (None, None) if field == Field::About && self.about == Loaded::Failed => (
                cx.tr("WhatsApp is busy; it loads next time").to_owned(),
                true,
            ),
            (None, None) => (String::new(), true),
        };
        row.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(15.0))
                        .when(field == Field::Name, |text| {
                            text.font_family(DISPLAY_FONT)
                                .font_weight(FontWeight::MEDIUM)
                        })
                        .when(dim, |text| text.text_color(rgb(theme.muted)))
                        .child(text),
                )
                .child(
                    Button::new(("edit-own", field as usize))
                        .icon(Icon::Edit)
                        .variant(ButtonVariant::Ghost)
                        .round()
                        .tooltip(cx.tr(match field {
                            Field::Name => "Change name",
                            Field::About => "Change about",
                        }))
                        .on_click(cx.listener(move |profile, _, window, cx| {
                            profile.start_editing(field, window, cx);
                        })),
                ),
        )
        .children(error)
    }
}

fn title_bar(cx: &mut Context<OwnProfile>) -> Div {
    let theme = *cx.theme();
    div()
        .h(px(60.0))
        .flex_none()
        .flex()
        .items_center()
        .gap_3()
        .px_4()
        .border_b_1()
        .border_color(rgb(theme.line))
        .child(
            Button::new("close-own-profile")
                .icon(Icon::Back)
                .variant(ButtonVariant::Ghost)
                .round()
                .tooltip(cx.tr("Back to chats"))
                .on_press(cx.listener(|_, _, _, cx| cx.emit(OwnProfileClosed)))
                .on_click(cx.listener(|_, _, _, cx| cx.emit(OwnProfileClosed))),
        )
        .child(
            div()
                .font_family(DISPLAY_FONT)
                .text_size(px(20.0))
                .font_weight(FontWeight::BOLD)
                .child(cx.tr("Profile")),
        )
}

fn phone_line(me: &Me, theme: Theme, cx: &App) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_1()
        .py_2()
        .child(
            div()
                .text_size(px(12.5))
                .text_color(rgb(theme.muted))
                .child(cx.tr("Phone")),
        )
        .child(
            div()
                .text_size(px(15.0))
                .child(me.phone.phone_number().unwrap_or_default()),
        )
}

fn error_line(why: SharedString, theme: Theme) -> Div {
    div()
        .text_size(px(12.5))
        .text_color(rgb(theme.alert))
        .child(why)
}
