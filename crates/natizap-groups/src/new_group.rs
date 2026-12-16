//! Making a group: its name and picture, once the people in it are chosen.

use std::path::PathBuf;
use std::sync::Arc;

use gpui::Focusable as _;
use gpui::prelude::*;
use gpui::{
    Context, Entity, EventEmitter, FontWeight, Image, ImageFormat, KeyDownEvent, ObjectFit,
    PathPromptOptions, SharedString, Window, div, img, px, rgb, svg,
};
use natizap_protocol::{ChatId, GROUP_NAME_LIMIT as NAME_LIMIT, Protocol};
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{Button, ButtonVariant, Icon, Submitted, TextInput, Tr as _, dialog, fill};

/// The group was made: the app opens its chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupCreated {
    /// The new group's address.
    pub group: ChatId,
    /// Its name, until the chat has messages to name it.
    pub name: SharedString,
    /// The people put in it, this account besides.
    pub members: Vec<ChatId>,
}

/// The user backed out of making a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewGroupDismissed;

/// Names a new group of people already chosen, and gives it a picture if
/// the user wants, over the dimmed window. Emits [`GroupCreated`] or
/// [`NewGroupDismissed`].
pub struct NewGroupForm {
    protocol: Entity<Protocol>,
    members: Vec<ChatId>,
    name: Entity<TextInput>,
    /// The picture chosen, shown and, as JPEG, uploaded.
    picture: Option<(Arc<Image>, Vec<u8>)>,
    creating: bool,
    error: Option<SharedString>,
}

impl std::fmt::Debug for NewGroupForm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewGroupForm")
            .field("members", &self.members.len())
            .finish_non_exhaustive()
    }
}

impl EventEmitter<GroupCreated> for NewGroupForm {}
impl EventEmitter<NewGroupDismissed> for NewGroupForm {}

impl NewGroupForm {
    /// Asks the name of a group of `members`.
    pub fn new(
        protocol: Entity<Protocol>,
        members: Vec<ChatId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = cx.new(|cx| TextInput::new("Group name", cx));
        cx.observe(&name, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&name, |form, _, Submitted(_), cx| form.create(cx))
            .detach();
        window.focus(&name.focus_handle(cx), cx);
        Self {
            protocol,
            members,
            name,
            picture: None,
            creating: false,
            error: None,
        }
    }

    /// The name typed, if it may be a group's.
    fn checked_name(&self, cx: &Context<Self>) -> Option<String> {
        let name = self.name.read(cx).text().trim();
        (!name.is_empty() && name.chars().count() <= NAME_LIMIT).then(|| name.to_owned())
    }

    fn create(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.checked_name(cx).filter(|_| !self.creating) else {
            return;
        };
        self.creating = true;
        self.error = None;
        let creating = self
            .protocol
            .read(cx)
            .create_group(name.clone(), &self.members, cx);
        let picture = self.picture.as_ref().map(|(_, jpeg)| jpeg.clone());
        let members = self.members.clone();
        cx.spawn(async move |this, cx| {
            let group = match creating.await {
                Ok(group) => group,
                Err(error) => {
                    tracing::warn!(%error, "could not make a group");
                    let _ = this.update(cx, |form, cx| {
                        form.creating = false;
                        form.error = Some(
                            fill(
                                cx.tr("Could not make the group: {error}"),
                                &[("error", &error.to_string())],
                            )
                            .into(),
                        );
                        cx.notify();
                    });
                    return;
                }
            };
            if let Some(jpeg) = picture {
                let Ok(setting) = this.update(cx, |form, cx| {
                    form.protocol
                        .read(cx)
                        .set_group_picture(&group, Some(jpeg), cx)
                }) else {
                    return;
                };
                // The group is made either way: a picture can be set
                // again from its profile.
                if let Err(error) = setting.await {
                    tracing::warn!(%error, "could not give the new group its picture");
                }
            }
            let _ = this.update(cx, |_, cx| {
                cx.emit(GroupCreated {
                    group,
                    name: name.into(),
                    members,
                });
            });
        })
        .detach();
        cx.notify();
    }

    /// Asks for a photo and makes it the picture, cut square.
    fn choose_picture(cx: &mut Context<Self>) {
        let picking = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(cx.tr("Choose").into()),
        });
        cx.spawn(async move |this, cx| {
            let path: PathBuf = match picking.await {
                Ok(Ok(Some(mut paths))) if !paths.is_empty() => paths.swap_remove(0),
                Ok(Ok(_)) | Err(_) => return,
                Ok(Err(error)) => {
                    tracing::warn!(%error, "could not ask for a photo");
                    return;
                }
            };
            let made = cx
                .background_spawn(async move {
                    let bytes = std::fs::read(&path).map_err(|error| error.to_string())?;
                    natizap_profiles::square_jpeg(&bytes).map_err(|error| error.to_string())
                })
                .await;
            let _ = this.update(cx, |form, cx| {
                match made {
                    Ok(jpeg) => {
                        let shown = Arc::new(Image::from_bytes(ImageFormat::Jpeg, jpeg.clone()));
                        form.picture = Some((shown, jpeg));
                        form.error = None;
                    }
                    Err(error) => {
                        tracing::warn!(%error, "could not read the chosen photo");
                        form.error =
                            Some(cx.tr("That file is not a photo YAYAChats can read").into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn picture_view(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = *cx.theme();
        let inside = match &self.picture {
            Some((picture, _)) => img(picture.clone())
                .size_full()
                .rounded_full()
                .object_fit(ObjectFit::Cover)
                .into_any_element(),
            None => svg()
                .path(Icon::Camera.path())
                .size(px(28.0))
                .text_color(rgb(theme.muted))
                .into_any_element(),
        };
        div()
            .id("new-group-picture")
            .size(px(96.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(rgb(theme.raised))
            .cursor_pointer()
            .hover(|ring| ring.opacity(0.85))
            .on_click(cx.listener(|_, _, _, cx| Self::choose_picture(cx)))
            .child(inside)
    }
}

impl NewGroupForm {
    /// The name being typed, and how much room is left.
    fn name_field(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = *cx.theme();
        let count = self.name.read(cx).text().trim().chars().count();
        div()
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .px_4()
            .py_2()
            .rounded_full()
            .bg(rgb(theme.raised))
            .child(div().flex_1().min_w_0().child(self.name.clone()))
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(rgb(if count > NAME_LIMIT {
                        theme.alert
                    } else {
                        theme.muted
                    }))
                    .child(format!("{count}/{NAME_LIMIT}")),
            )
    }
}

impl Render for NewGroupForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let ready = self.checked_name(cx).is_some() && !self.creating;
        let panel = div()
            .id("new-group")
            .w(px(400.0))
            .p_5()
            .flex()
            .flex_col()
            .items_center()
            .gap_4()
            .rounded_xl()
            .bg(rgb(theme.panel))
            .map(|surface| theme.glass(surface))
            .occlude()
            .text_color(rgb(theme.text))
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    cx.emit(NewGroupDismissed);
                }
            }))
            .child(
                div()
                    .w_full()
                    .text_size(px(16.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(cx.tr("New group")),
            )
            .child(self.picture_view(cx))
            .child(self.name_field(cx))
            .child(
                div()
                    .w_full()
                    .text_size(px(13.0))
                    .text_color(rgb(theme.muted))
                    .child(fill(
                        cx.tr("{count} people chosen"),
                        &[("count", &self.members.len().to_string())],
                    )),
            )
            .children(self.error.clone().map(|error| {
                div()
                    .w_full()
                    .text_size(px(13.0))
                    .text_color(rgb(theme.alert))
                    .child(error)
            }))
            .child(
                div()
                    .w_full()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("new-group-cancel")
                            .label(cx.tr("Cancel"))
                            .variant(ButtonVariant::Ghost)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(NewGroupDismissed))),
                    )
                    .when(self.creating, |actions| {
                        actions.child(
                            div()
                                .px_3()
                                .text_size(px(13.5))
                                .text_color(rgb(theme.muted))
                                .child(cx.tr("Creating…")),
                        )
                    })
                    .when(ready, |actions| {
                        actions.child(
                            Button::new("new-group-create")
                                .icon(Icon::Check)
                                .label(cx.tr("Create"))
                                .on_click(cx.listener(|form, _, _, cx| form.create(cx))),
                        )
                    }),
            );
        let form = cx.weak_entity();
        dialog(
            window,
            panel,
            move |_, cx| {
                let _ = form.update(cx, |_, cx| cx.emit(NewGroupDismissed));
            },
            theme,
        )
    }
}
