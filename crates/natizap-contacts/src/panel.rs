use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    App, ClipboardItem, Context, Div, Entity, EventEmitter, FontWeight, Hsla, Image, ImageFormat,
    ObjectFit, Pixels, Point, SharedString, Stateful, Window, div, img, linear_color_stop,
    linear_gradient, px, rgb, svg,
};
use std::collections::HashMap;

use natizap_profiles::ProfilePictures;
use natizap_protocol::{Business, ChatId, GroupInfo, PersonName, Profile, Protocol};

use crate::business_view::{business_fields, field};
use crate::encryption::CodeShown;
use crate::hours;
use crate::sections::{ChatSettings, ChatSummary, DisappearingChosen, MuteToggled};
use natizap_ui::theme::{ActiveTheme as _, Theme};
use natizap_ui::{
    Button, ButtonVariant, Icon, Menu, TextInput, Tr as _, avatar, dialog, fill, separator,
    skeleton, verified_seal,
};
use natizap_ui::{PictureSize, pictures};

mod copy;

/// Size of the picture at the top of the panel.
const PICTURE: f32 = 216.0;
/// Size of the picture when it overlaps a banner, as on the phone.
const COVERED_PICTURE: f32 = 140.0;
/// Height of a business's banner.
const COVER: f32 = 150.0;
/// A business profile is compact: its banner, picture and spacing
/// take less room than a contact's, so its details show without
/// scrolling past dead space.
const BUSINESS_COVER: f32 = 96.0;
const BUSINESS_PICTURE: f32 = 120.0;
const BUSINESS_COVERED_PICTURE: f32 = 96.0;

/// The user wants to write to the person whose profile this is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatWanted {
    /// Their address.
    pub chat: ChatId,
    /// Their name, until the chat has one.
    pub title: SharedString,
}

/// The user closed the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProfileClosed;

/// A profile fetch learned the name WhatsApp verified for this
/// business: the panel shows it live, and the app files it under
/// every address the person goes by, so their group bubbles,
/// exports and agent reads name them without a new message or
/// history sync teaching it again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BusinessNamed {
    /// Every address the person is known under here.
    pub addresses: Vec<ChatId>,
    /// The verified business name.
    pub name: String,
    /// WhatsApp vouches for it with a seal.
    pub verified: bool,
}

/// A chat's profile, beside the conversation.
#[derive(Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "verified, own, enlarged and all members listed are independent \
              facts about what the panel shows"
)]
pub struct ProfilePanel {
    pub(crate) chat: ChatId,
    /// The address their small picture is kept under.
    pub(crate) seen_as: ChatId,
    pub(crate) title: SharedString,
    verified: bool,
    /// The chat is this account's own.
    pub(crate) own: bool,
    pub(crate) picture: Option<Arc<Image>>,
    /// A business's banner.
    cover: Option<Arc<Image>>,
    /// The picture is shown full size over the window.
    enlarged: bool,
    profile: Option<Profile>,
    /// A group's details, for a group's profile.
    pub(crate) group: Option<GroupInfo>,
    /// What running the group has under way.
    pub(crate) admin: crate::group_admin::Admin,
    pub(crate) protocol: Entity<Protocol>,
    pub(crate) pictures: Entity<ProfilePictures>,
    /// What people are called, to name a group's members.
    pub(crate) names: Arc<HashMap<ChatId, PersonName>>,
    /// Every member is listed, not only the first.
    pub(crate) all_members: bool,
    /// The group members search field, under the member count.
    pub(crate) member_search: Entity<TextInput>,
    pub(crate) summary: Option<ChatSummary>,
    pub(crate) settings: Option<ChatSettings>,
    /// A status saver favourite, as the binary last told it.
    pub(crate) favourite: bool,
    /// New messages bubble up over the desktop in the
    /// background, as the binary last told it.
    pub(crate) bubble: bool,
    /// Where the disappearing messages choices are open.
    pub(crate) timer_menu: Option<Point<Pixels>>,
    /// The chat's security code, while its dialog is open.
    pub(crate) code: Option<CodeShown>,
    /// The events on the calendar with them.
    pub(crate) upcoming: Vec<crate::Upcoming>,
    /// Notes and follow-ups kept about this contact, on this computer.
    pub(crate) crm: crate::crm::CrmState,
    /// Group tools state, for a group's profile.
    pub(crate) tools: crate::group_tools::ToolsState,
    /// What was last copied from the identity, said under the copy
    /// buttons so the press is seen to have landed.
    copied: Option<SharedString>,
    /// Where the contact header's overflow menu is open.
    header_menu: Option<Point<Pixels>>,
    /// Add to contacts: the form and how the last save went.
    pub(crate) add_contact: crate::add_contact::AddContactState,
    /// The groups shared with this person, when listed.
    pub(crate) shared: crate::groups_in_common::Shared,
}

impl EventEmitter<ProfileClosed> for ProfilePanel {}
impl EventEmitter<BusinessNamed> for ProfilePanel {}
impl EventEmitter<ChatWanted> for ProfilePanel {}
impl EventEmitter<crate::members::PersonOpened> for ProfilePanel {}
impl EventEmitter<crate::sections::TileOpened> for ProfilePanel {}
impl EventEmitter<crate::sections::StarredRequested> for ProfilePanel {}
impl EventEmitter<crate::sections::MediaRequested> for ProfilePanel {}

impl ProfilePanel {
    /// Opens `chat`'s profile, named `title`, with a seal when `verified`,
    /// and fetches its details. `seen_as` is the address their small
    /// picture is kept under, shown until the full one arrives.
    pub fn new(
        protocol: &Entity<Protocol>,
        pictures: &Entity<ProfilePictures>,
        chat: ChatId,
        seen_as: ChatId,
        title: SharedString,
        verified: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(pictures, |_, _, cx| cx.notify()).detach();
        let picture = protocol.read(cx).profile_picture(&chat, true, cx);
        cx.spawn(async move |this, cx| match picture.await {
            Ok(Some(bytes)) => {
                let _ = this.update(cx, |panel, cx| {
                    panel.picture = Some(image(bytes));
                    cx.notify();
                });
            }
            Ok(None) => {}
            Err(error) => tracing::debug!(%error, "no full-size picture"),
        })
        .detach();
        // No usync profile query for a group JID: it can learn
        // nothing there and is one more odd stanza in the
        // minutes before an add (fix332).
        if !chat.is_group() {
            let profile = protocol.read(cx).profile(&chat, cx);
            cx.spawn(async move |this, cx| {
                let profile = profile.await.unwrap_or_else(|error| {
                    tracing::debug!(%error, "profile unavailable");
                    Profile::default()
                });
                let _ = this.update(cx, |panel, cx| {
                    panel.cover = profile
                        .business
                        .as_ref()
                        .and_then(|business| business.cover.clone())
                        .map(image);
                    // The verified name this fetch learned is filed
                    // under both addresses, not only shown here: a
                    // sender known in a group by their LID and here
                    // by their number stayed a raw `@lid` in the
                    // bubble while this panel named them.
                    if !panel.chat.is_group()
                        && let Some(business) = &profile.business
                        && let Some(name) = business
                            .name
                            .as_deref()
                            .map(str::trim)
                            .filter(|name| !name.is_empty())
                    {
                        cx.emit(BusinessNamed {
                            addresses: panel.addresses().into_iter().collect(),
                            name: name.to_owned(),
                            verified: business.verified,
                        });
                    }
                    panel.profile = Some(profile);
                    cx.notify();
                });
            })
            .detach();
        }
        let member_search = cx.new(|cx| TextInput::new("Search members", cx));
        // Typing narrows the list from its first page again, so a
        // search after "View all" never draws a whole large group.
        cx.observe(&member_search, |panel: &mut Self, _, cx| {
            panel.all_members = false;
            cx.notify();
        })
        .detach();
        // A member added, removed, promoted or demoted on the phone shows
        // in an open group's profile at once, without the profile being
        // closed and opened again (fix449): the change WhatsApp reports is
        // applied to the roster this panel holds, as the conversation
        // applies it to its own.
        if chat.is_group() {
            let changes = protocol
                .read(cx)
                .subscribe(natizap_protocol::group_notice::EVENTS);
            cx.spawn(async move |this, cx| {
                while let Ok(event) = changes.recv().await {
                    let Some(notice) = natizap_protocol::group_notice::notice(&event) else {
                        continue;
                    };
                    // The panel is asked on every group change, not only
                    // its own group's: once the profile is closed the
                    // update fails and the following ends, instead of a
                    // detached task holding the subscription for the
                    // life of the app (fix449b).
                    let alive = this.update(cx, |panel, cx| {
                        if notice.chat != panel.chat {
                            return;
                        }
                        let protocol = panel.protocol.clone();
                        let is_own = |address: &ChatId| protocol.read(cx).is_own(address);
                        let Some(group) = panel.group.as_mut() else {
                            return;
                        };
                        if group.apply(&notice, &is_own) {
                            cx.notify();
                        }
                    });
                    if alive.is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
        let mut panel = Self {
            own: protocol.read(cx).is_own(&chat),
            chat,
            seen_as,
            title,
            verified,
            picture: None,
            cover: None,
            enlarged: false,
            code: None,
            profile: None,
            group: None,
            protocol: protocol.clone(),
            pictures: pictures.clone(),
            names: Arc::default(),
            all_members: false,
            member_search,
            summary: None,
            settings: None,
            favourite: false,
            bubble: false,
            timer_menu: None,
            upcoming: Vec::new(),
            admin: crate::group_admin::Admin::default(),
            crm: crate::crm::CrmState::default(),
            tools: crate::group_tools::ToolsState::default(),
            copied: None,
            header_menu: None,
            add_contact: crate::add_contact::AddContactState::default(),
            shared: crate::groups_in_common::Shared::default(),
        };
        if panel.chat.is_group() {
            panel.reload_group(cx);
        }
        panel
    }

    /// The addresses the chat whose profile shows goes by.
    #[must_use]
    pub fn addresses(&self) -> [ChatId; 2] {
        [self.chat.clone(), self.seen_as.clone()]
    }

    /// Names a group's members by `names`, by address.
    pub fn set_names(&mut self, names: Arc<HashMap<ChatId, PersonName>>, cx: &mut Context<Self>) {
        self.names = names;
        cx.notify();
    }

    /// Shows the chat's media and starred messages.
    pub fn set_summary(&mut self, summary: ChatSummary, cx: &mut Context<Self>) {
        self.summary = Some(summary);
        cx.notify();
    }

    /// Shows how the chat is set up: notifications and disappearing
    /// messages.
    pub fn set_settings(&mut self, settings: ChatSettings, cx: &mut Context<Self>) {
        self.settings = Some(settings);
        cx.notify();
    }

    /// Shows whether this chat's new messages bubble up over
    /// the desktop while the app is in the background.
    pub fn set_bubble(&mut self, bubble: bool, cx: &mut Context<Self>) {
        if self.bubble != bubble {
            self.bubble = bubble;
            cx.notify();
        }
    }

    /// Shows whether this contact is a status saver favourite.
    pub fn set_favourite(&mut self, favourite: bool, cx: &mut Context<Self>) {
        if self.favourite != favourite {
            self.favourite = favourite;
            cx.notify();
        }
    }
}

impl EventEmitter<MuteToggled> for ProfilePanel {}
impl EventEmitter<crate::sections::FavouriteToggled> for ProfilePanel {}
impl EventEmitter<crate::sections::BubbleToggled> for ProfilePanel {}
impl EventEmitter<DisappearingChosen> for ProfilePanel {}

impl Render for ProfilePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let business = self.business().is_some() || self.cover.is_some();
        let person = self.is_person();
        div()
            .id("profile-panel")
            .when(person, |panel| panel.bg(rgb(theme.deep)))
            .size_full()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(rgb(theme.line))
            .text_color(rgb(theme.text))
            .child(self.title_bar(cx))
            .child(
                div()
                    .id("profile-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .items_center()
                    .children(self.cover.clone().map(|cover| {
                        img(cover)
                            .w_full()
                            .h(px(if business { BUSINESS_COVER } else { COVER }))
                            .flex_none()
                            .object_fit(ObjectFit::Cover)
                    }))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(if business { 4.0 } else { 8.0 }))
                            .px(px(if business { 16.0 } else { 24.0 }))
                            .pb(px(if business { 16.0 } else { 32.0 }))
                            .when(self.cover.is_none(), |body| {
                                body.pt(px(if business { 16.0 } else { 32.0 }))
                            })
                            .child(self.picture(cx))
                            .child(self.identity(theme, cx))
                            .children(self.group_link_section(cx))
                            .children(self.message_button(cx))
                            .children(self.copy_actions(theme, cx))
                            .children(self.add_contact_section(cx))
                            .children(self.crm.at_top.then(|| self.crm_section(cx)).flatten())
                            .child(
                                div()
                                    .w_full()
                                    .py(px(if business { 8.0 } else { 16.0 }))
                                    .child(separator(theme)),
                            )
                            // Without details, a separator under them would
                            // leave an empty band between two lines.
                            .children(self.details(theme, cx).map(|details| {
                                div().w_full().child(details).child(
                                    div()
                                        .w_full()
                                        .pt(px(if business { 8.0 } else { 16.0 }))
                                        .pb(px(if business { 4.0 } else { 8.0 }))
                                        .child(separator(theme)),
                                )
                            }))
                            .child(self.sections(cx))
                            .children((!self.crm.at_top).then(|| self.crm_section(cx)).flatten())
                            .children(self.group_admin(cx))
                            .children(self.group.clone().map(|group| self.members(&group, cx)))
                            .children(self.group_tools(cx))
                            .children(self.groups_in_common(cx)),
                    ),
            )
            .when(self.enlarged, |panel| {
                panel.children(self.picture.clone().map(|picture| {
                    let side = window
                        .viewport_size()
                        .height
                        .min(window.viewport_size().width)
                        * 0.8;
                    let entity = cx.weak_entity();
                    dialog(
                        window,
                        pictures(PictureSize::Full).size(side).child(
                            img(picture)
                                .size_full()
                                .rounded(px(12.0))
                                .object_fit(ObjectFit::Cover),
                        ),
                        move |_, cx| {
                            let _ = entity.update(cx, |panel, cx| {
                                panel.enlarged = false;
                                cx.notify();
                            });
                        },
                        theme,
                    )
                }))
            })
            .children(self.header_menu(cx))
            .children(self.code_dialog(window, cx))
            .children(self.group_overlays(cx))
            .children(self.bulk_overlay(cx))
    }
}

impl ProfilePanel {
    /// The chat the profile is of.
    pub(crate) fn chat(&self) -> &ChatId {
        &self.chat
    }

    /// What the chat is called.
    pub(crate) fn title(&self) -> &SharedString {
        &self.title
    }

    /// Whether the chat has one security code: a person's, not a group's
    /// nor this account's own.
    pub(crate) fn has_security_code(&self) -> bool {
        self.group.is_none() && !self.own && !self.chat.is_group()
    }

    fn title_bar(&self, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        let heading = cx.tr(if self.chat.is_group() {
            "Group info"
        } else if self.business().is_some() {
            "Business info"
        } else {
            "Contact info"
        });
        div()
            .h(px(if self.business().is_some() {
                48.0
            } else {
                60.0
            }))
            .flex_none()
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .border_b_1()
            .border_color(rgb(theme.line))
            .child(
                Button::new("close-profile")
                    .icon(Icon::Close)
                    .variant(ButtonVariant::Ghost)
                    .round()
                    .tooltip(cx.tr("Close"))
                    // On the press, not the release: the panel
                    // goes at once. The click stays for a click
                    // without a press here; closing twice is
                    // already a no-op in the root.
                    .on_press(cx.listener(|_, _, _, cx| cx.emit(ProfileClosed)))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ProfileClosed))),
            )
            .child(
                div()
                    .flex_1()
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(17.0))
                    .child(heading),
            )
            .when(self.is_person(), |bar| {
                bar.child(
                    Button::new("contact-header-menu")
                        .icon(Icon::More)
                        .variant(ButtonVariant::Ghost)
                        .round()
                        .tooltip(cx.tr("More"))
                        .on_press(cx.listener(|panel, event: &gpui::MouseDownEvent, _, cx| {
                            panel.header_menu = Some(event.position);
                            cx.notify();
                        })),
                )
            })
    }

    /// A person's contact info, not a group's or a business's: the
    /// large ringed picture, name and actions design.
    fn is_person(&self) -> bool {
        !self.chat.is_group() && self.business().is_none() && self.cover.is_none()
    }

    /// The muted line under the name: `@username · +number`, the
    /// username alone, or the number alone; never a raw `@lid`.
    pub(crate) fn identity_line(&self) -> Option<String> {
        match (
            self.username(),
            self.chat
                .phone_number()
                .or_else(|| self.seen_as.phone_number()),
        ) {
            (Some(username), Some(phone)) if self.shown_name() != format!("@{username}") => {
                Some(format!("@{username} · {phone}"))
            }
            (Some(username), None) if self.shown_name() != format!("@{username}") => {
                Some(format!("@{username}"))
            }
            (_, phone) => phone,
        }
    }

    /// The header overflow menu: message and copy actions only.
    /// Renaming lives on the pencil beside the name, nowhere else.
    fn header_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let position = self.header_menu?;
        let panel = cx.weak_entity();
        let dismiss = {
            let panel = panel.clone();
            move |_: &mut Window, cx: &mut App| {
                let _ = panel.update(cx, |panel, cx| {
                    panel.header_menu = None;
                    cx.notify();
                });
            }
        };
        let act = |run: fn(&mut Self, &mut Window, &mut Context<Self>)| {
            let panel = panel.clone();
            move |window: &mut Window, cx: &mut App| {
                let _ = panel.update(cx, |panel, cx| {
                    panel.header_menu = None;
                    run(panel, window, cx);
                    cx.notify();
                });
            }
        };
        let name = self.shown_name();
        let line = self.identity_line();
        let copy = |text: String, said: &'static str| {
            let panel = panel.clone();
            move |_: &mut Window, cx: &mut App| {
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                let _ = panel.update(cx, |panel, cx| {
                    panel.header_menu = None;
                    panel.copied = Some(cx.tr(said).into());
                    cx.notify();
                });
            }
        };
        let mut menu = Menu::new().on_dismiss(dismiss);
        if !self.own {
            // No edit entry here: the pencil beside the name is
            // the one rename entry, as in the design.
            menu = menu.action(
                Icon::Chats,
                cx.tr("Message"),
                act(|panel, _, cx| {
                    cx.emit(ChatWanted {
                        chat: panel.chat.clone(),
                        title: panel.title.clone(),
                    });
                }),
            );
        }
        menu = menu.action(
            Icon::Copy,
            cx.tr("Copy name"),
            copy(name.clone(), "Name copied"),
        );
        if let Some(line) = line {
            menu = menu
                .action(
                    Icon::Copy,
                    cx.tr("Copy number"),
                    copy(line.clone(), "Number copied"),
                )
                .action(
                    Icon::Copy,
                    cx.tr("Copy both"),
                    copy(format!("{name}\n{line}"), "Name and number copied"),
                );
        }
        Some(menu.at(position))
    }

    fn business(&self) -> Option<&Business> {
        self.profile.as_ref()?.business.as_ref()
    }

    /// The picture, ringed and overlapping the banner when there is one;
    /// clicking it shows it full size.
    fn picture(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = *cx.theme();
        let business = self.business().is_some() || self.cover.is_some();
        let size = match (business, self.cover.is_some()) {
            (true, true) => BUSINESS_COVERED_PICTURE,
            (true, false) => BUSINESS_PICTURE,
            (false, true) => COVERED_PICTURE,
            (false, false) => PICTURE,
        };
        let picture = if let Some(picture) = &self.picture {
            div().size(px(size)).child(
                img(picture.clone())
                    .size_full()
                    .rounded_full()
                    .object_fit(ObjectFit::Cover),
            )
        } else {
            // Until the full-size picture arrives, or offline, the small
            // one the chat list shows stands in for it.
            let small = self
                .pictures
                .update(cx, |pictures, cx| pictures.picture(&self.seen_as, cx));
            avatar(self.chat.as_str(), &self.title, small, px(size))
        };
        div()
            .id("profile-picture")
            .rounded_full()
            .when(self.is_person(), |ring| {
                ring.border_2().border_color(rgb(0x22_d3_ee)).shadow_lg()
            })
            .when(self.cover.is_some(), |ring| {
                ring.mt(px(-size / 2.0))
                    .border_4()
                    .border_color(rgb(theme.panel))
            })
            .when(self.picture.is_some(), |ring| {
                ring.cursor_pointer()
                    .hover(|ring| ring.opacity(0.88))
                    .on_click(cx.listener(|panel, _, _, cx| {
                        panel.enlarged = true;
                        cx.notify();
                    }))
            })
            .child(picture)
    }

    /// The name, number, category and opening hours under the picture.
    /// A way to write to the person, unless this is a group or yourself.
    fn message_button(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if self.chat.is_group() || self.own {
            return None;
        }
        let wanted = ChatWanted {
            chat: self.chat.clone(),
            title: self.title.clone(),
        };
        Some(
            div()
                .id("message-person")
                .mt(px(10.0))
                .px(px(34.0))
                .h(px(48.0))
                .flex()
                .items_center()
                .justify_center()
                .gap_2()
                .rounded_full()
                .bg(linear_gradient(
                    90.0,
                    linear_color_stop(Hsla::from(rgb(0x06_b6_d4)), 0.0),
                    linear_color_stop(Hsla::from(rgb(0x25_63_eb)), 1.0),
                ))
                .text_color(rgb(0xff_ff_ff))
                .text_size(px(16.0))
                .font_weight(FontWeight::SEMIBOLD)
                .cursor_pointer()
                .hover(|button| button.opacity(0.92))
                .active(|button| button.opacity(0.75))
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(wanted.clone())))
                .child(
                    svg()
                        .path(Icon::Chats.path())
                        .size(px(19.0))
                        .text_color(rgb(0xff_ff_ff)),
                )
                .child(cx.tr("Message").to_owned()),
        )
    }

    /// The name as shown, without the own-chat suffix: what Copy name
    /// puts on the clipboard. A business shows the name WhatsApp
    /// verified, as the phone does.
    fn shown_name(&self) -> String {
        if let Some(name) = self.business().and_then(|business| business.name.clone()) {
            return name;
        }
        // The names map knows this person under either address
        // even when the title handed over was their raw `@lid`:
        // the panel never heads itself with that address.
        let known = PersonName::among(&self.names, [&self.chat, &self.seen_as]);
        if let Some(saved) = known.saved {
            return saved;
        }
        if let Some(business) = known.business {
            return business;
        }
        let title = self.title.to_string();
        let raw = title.trim().is_empty()
            || title == self.chat.as_str()
            || title == self.seen_as.as_str();
        if !raw {
            return title;
        }
        if let Some(chosen) = known.chosen {
            return format!("~ {chosen}");
        }
        if let Some(username) = self.username() {
            return format!("@{username}");
        }
        self.chat
            .phone_number()
            .or_else(|| self.seen_as.phone_number())
            .unwrap_or_else(|| {
                if self.chat.is_group() {
                    "Group".to_owned()
                } else {
                    "Unknown contact".to_owned()
                }
            })
    }

    /// Their Meta username, from the profile fetch or the names
    /// map, without the `@`.
    fn username(&self) -> Option<String> {
        self.profile
            .as_ref()
            .and_then(|profile| profile.username.clone())
            .or_else(|| PersonName::among(&self.names, [&self.chat, &self.seen_as]).username)
    }

    fn identity(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let business = self.business();
        let mut name: String = self.shown_name();
        if self.own {
            name = fill(cx.tr("{name} (You)"), &[("name", &name)]);
        }
        let verified = self.verified || business.is_some_and(|business| business.verified);
        let today =
            business.and_then(|business| hours::today(&business.hours, &|text| cx.tr(text)));
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(if business.is_some() { 2.0 } else { 4.0 }))
            .pt(px(if business.is_some() { 4.0 } else { 12.0 }))
            .child(
                div()
                    .text_center()
                    .text_size(px(if business.is_some() {
                        19.0
                    } else if self.is_person() {
                        28.0
                    } else {
                        22.0
                    }))
                    // The interface font at medium weight: the display font
                    // and heavier weights draw symbols such as ♥ in their
                    // own monochrome glyphs instead of the emoji font's.
                    .font_weight(if self.is_person() {
                        FontWeight::BOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .items_center()
                    .gap_2()
                    .child(name)
                    .when(verified, |name| name.child(verified_seal(20.0, theme)))
                    .when(self.is_person() && !self.own, |name| {
                        name.child(
                            Button::new("edit-contact-name-pencil")
                                .icon(Icon::Edit)
                                .variant(ButtonVariant::Ghost)
                                .round()
                                .tooltip(cx.tr("Edit contact name"))
                                .on_click(cx.listener(|panel, _, window, cx| {
                                    panel.start_adding_contact(window, cx);
                                })),
                        )
                    }),
            )
            .children(self.identity_line().map(|line| {
                div()
                    .text_center()
                    .text_size(px(if business.is_some() { 13.5 } else { 15.0 }))
                    .text_color(rgb(theme.muted))
                    .child(line)
            }))
            .children(self.group.as_ref().map(|group| {
                let kind = cx.tr(if group.community.is_some() {
                    "Community group"
                } else {
                    "Group"
                });
                div()
                    .text_size(px(15.0))
                    .text_color(rgb(theme.muted))
                    .child(fill(
                        cx.tr("{kind} · {count} members"),
                        &[("kind", kind), ("count", &group.members.len().to_string())],
                    ))
            }))
            .children(
                business
                    .and_then(|business| business.category.clone())
                    .map(|category| {
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(theme.muted))
                            .child(category)
                    }),
            )
            .children(today.map(|today| {
                let status = today.open.map(|open| {
                    let (label, color) = if open {
                        ("Open now", theme.mint)
                    } else {
                        ("Closed now", theme.alert)
                    };
                    div().text_color(rgb(color)).child(cx.tr(label))
                });
                div()
                    .flex()
                    .gap_1p5()
                    .text_size(px(12.5))
                    .children(status)
                    .child(div().text_color(rgb(theme.muted)).child(today.hours))
            }))
    }
}

impl ProfilePanel {
    /// The about line and a business's details, or a group's description,
    /// with placeholders while they load; `None` when there are none, such
    /// as when someone hides their about line.
    fn details(&self, theme: Theme, cx: &App) -> Option<Div> {
        if let Some(group) = &self.group {
            let description = group.description.clone()?;
            return Some(
                div()
                    .w_full()
                    .child(field(cx.tr("Description"), description, theme)),
            );
        }
        let Some(profile) = &self.profile.as_ref().filter(|_| !self.chat.is_group()) else {
            return Some(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(skeleton(
                        "about-label",
                        div().w(px(60.0)).h(px(10.0)).rounded_md(),
                        theme,
                    ))
                    .child(skeleton(
                        "about-text",
                        div().w_full().h(px(14.0)).rounded_md(),
                        theme,
                    )),
            );
        };
        let about = profile
            .about
            .clone()
            .map(|about| field(cx.tr("About"), about, theme));
        let business = profile
            .business
            .as_ref()
            .map_or_else(Vec::new, |business| business_fields(business, theme, cx));
        let shown: Vec<Div> = about.into_iter().chain(business).collect();
        let compact = profile.business.is_some();
        (!shown.is_empty()).then(|| {
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(if compact { 8.0 } else { 16.0 }))
                .children(shown)
        })
    }
}

/// Decodes a picture WhatsApp sent as JPEG, PNG or WebP.
pub(crate) fn image(bytes: Vec<u8>) -> Arc<Image> {
    let format = if bytes.starts_with(b"\x89PNG") {
        ImageFormat::Png
    } else if bytes.get(8..12) == Some(b"WEBP") {
        ImageFormat::Webp
    } else {
        ImageFormat::Jpeg
    };
    Arc::new(Image::from_bytes(format, bytes))
}
