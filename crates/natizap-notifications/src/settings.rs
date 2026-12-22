//! The notification settings page: whether chats and groups chime, with
//! which tone, whether other chats chime while natizap is in use, and
//! the alert words.

mod alert_words;

use gpui::prelude::*;
use gpui::{
    App, Context, Div, Entity, FontWeight, PathPromptOptions, SharedString, Stateful, Window, div,
    px, rgb, svg,
};
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{Button, ButtonVariant, Icon, Submitted, Switch, TextInput, Tr as _, separator};

use crate::{Alert, Notifier, PopupStyle, Preferences, Tone};

/// Changes a [`Notifier`]'s preferences: the notifications page of the
/// settings window.
#[derive(Debug)]
pub struct NotificationSettings {
    notifier: Entity<Notifier>,
    /// Where an alert word is typed.
    new_word: Entity<TextInput>,
    /// A word was just added: the field empties when next drawn, where
    /// there is a window to do it with.
    added: bool,
}

impl NotificationSettings {
    /// Shows and changes `notifier`'s preferences.
    pub fn new(notifier: Entity<Notifier>, cx: &mut Context<Self>) -> Self {
        cx.observe(&notifier, |_, _, cx| cx.notify()).detach();
        let new_word = cx.new(|cx| TextInput::new("Add a word or phrase", cx));
        cx.subscribe(&new_word, |this, _, Submitted(word), cx| {
            this.change_words(|words| _ = words.add(word), cx);
            this.added = true;
            cx.notify();
        })
        .detach();
        Self {
            notifier,
            new_word,
            added: false,
        }
    }

    /// Applies `change` to the preferences.
    fn change(&self, change: impl FnOnce(&mut Preferences), cx: &mut App) {
        self.notifier.update(cx, |notifier, cx| {
            let mut preferences = notifier.preferences();
            change(&mut preferences);
            notifier.set_preferences(preferences, cx);
        });
    }

    /// One kind of message's sound: whether it plays, and its tone.
    fn alert(kind: Kind, alert: Alert, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        let this = cx.weak_entity();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .px_5()
            .py_3()
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.muted))
                    .child(cx.tr(kind.heading())),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().flex_1().child(cx.tr("Play a sound")))
                    .child(Switch::new(kind.id("sound"), alert.sound).on_toggle(
                        move |sound, _, cx| {
                            let _ = this.update(cx, |this, cx| {
                                this.change(
                                    |preferences| kind.alert(preferences).sound = sound,
                                    cx,
                                );
                            });
                        },
                    )),
            )
            .when(alert.sound, |section| {
                section.child(
                    div().flex().flex_wrap().gap_2().children(
                        Tone::ALL.map(|tone| Self::tone_chip(kind, tone, alert.tone, cx)),
                    ),
                )
            })
    }

    /// A tone to choose; choosing it plays it.
    fn tone_chip(kind: Kind, tone: Tone, chosen: Tone, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = *cx.theme();
        let selected = tone == chosen;
        let tint = if selected { theme.accent } else { theme.text };
        div()
            .id(SharedString::from(format!(
                "{}-{}",
                kind.id("tone"),
                tone.name()
            )))
            .flex()
            .items_center()
            .gap_1p5()
            .px_3()
            .py_1p5()
            .rounded_full()
            .border_1()
            .border_color(rgb(if selected { theme.accent } else { theme.line }))
            .text_size(px(13.0))
            .text_color(rgb(tint))
            .cursor_pointer()
            .hover(|chip| chip.bg(rgb(theme.raised)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.change(|preferences| kind.alert(preferences).tone = tone, cx);
                this.notifier.read(cx).preview(tone);
            }))
            .child(
                svg()
                    .path(Icon::Play.path())
                    .size(px(11.0))
                    .text_color(rgb(tint)),
            )
            .child(cx.tr(tone.name()))
    }
}

impl NotificationSettings {
    /// The user's own sound file, instead of the built-in tones.
    fn custom_sound(&self, preferences: &Preferences, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        let detail: SharedString = match &preferences.custom_sound {
            Some(file) => file
                .file_name()
                .map_or_else(
                    || file.display().to_string(),
                    |name| name.to_string_lossy().into_owned(),
                )
                .into(),
            None => cx.tr("Built-in tones").into(),
        };
        div()
            .flex()
            .items_center()
            .gap_3()
            .px_5()
            .py_3()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(cx.tr("Custom sound"))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.5))
                            .text_color(rgb(theme.muted))
                            .child(detail),
                    ),
            )
            .children(preferences.custom_sound.is_some().then(|| {
                Button::new("remove-custom-sound")
                    .label(cx.tr("Remove"))
                    .variant(ButtonVariant::Ghost)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.change(|preferences| preferences.custom_sound = None, cx);
                    }))
            }))
            .child(
                Button::new("choose-custom-sound")
                    .label(cx.tr("Choose file…"))
                    .variant(ButtonVariant::Secondary)
                    .on_click(cx.listener(|this, _, _, cx| this.choose_custom_sound(cx))),
            )
    }

    fn choose_custom_sound(&mut self, cx: &mut Context<Self>) {
        let picking = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(cx.tr("Choose notification sound").into()),
        });
        cx.spawn(async move |this, cx| {
            let file = match picking.await {
                Ok(Ok(Some(mut paths))) if !paths.is_empty() => paths.swap_remove(0),
                _ => return,
            };
            let _ = this.update(cx, |this, cx| {
                this.change(|preferences| preferences.custom_sound = Some(file), cx);
                this.notifier.read(cx).preview_custom();
            });
        })
        .detach();
    }

    /// The chats whose notification preview is hidden from their
    /// menu, each liftable here.
    fn preview_hidden(&self, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        let hidden = self.notifier.read(cx).preview_hidden_titles();
        let mut section = div().flex().flex_col().px_5().py_3().gap_2().child(
            div()
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme.muted))
                .child(cx.tr("Preview hidden for")),
        );
        if hidden.is_empty() {
            section = section.child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("None yet")),
            );
        }
        for (chat, title) in hidden {
            section = section.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().flex_1().min_w_0().truncate().child(title))
                    .child(
                        Button::new(SharedString::from(format!(
                            "show-preview-{}",
                            chat.as_str()
                        )))
                        .label(cx.tr("Remove"))
                        .variant(ButtonVariant::Ghost)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.change(
                                |preferences| {
                                    preferences.preview_hidden.retain(|kept| kept != &chat);
                                },
                                cx,
                            );
                        })),
                    ),
            );
        }
        section
    }

    /// Where popups show: YAYAChats' floating cards instead of the
    /// system's toast, the system's notifications, or nowhere; and
    /// whether the floating stack may be dragged from its corner.
    fn popup_style(&self, preferences: &Preferences, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        let chip = |style: PopupStyle, label: &'static str, cx: &mut Context<Self>| {
            let selected = preferences.popup_style == style;
            let tint = if selected { theme.accent } else { theme.text };
            div()
                .id(SharedString::from(format!("popup-style-{}", style.key())))
                .px_3()
                .py_1p5()
                .rounded_full()
                .border_1()
                .border_color(rgb(if selected { theme.accent } else { theme.line }))
                .when(selected, |chip| {
                    chip.bg(rgb(theme.accent)).text_color(rgb(theme.accent_ink))
                })
                .text_size(px(13.0))
                .text_color(rgb(tint))
                .cursor_pointer()
                .hover(|chip| chip.bg(rgb(theme.raised)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change(|preferences| preferences.popup_style = style, cx);
                }))
                .child(cx.tr(label))
        };
        let mut section = div()
            .flex()
            .flex_col()
            .gap_2()
            .px_5()
            .py_3()
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("Notifications show as")),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(chip(PopupStyle::Floating, "Floating cards", cx))
                    .child(chip(PopupStyle::System, "System notifications", cx))
                    .child(chip(PopupStyle::Off, "Off", cx)),
            );
        {
            section = section
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .child(cx.tr("Movable"))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .text_color(rgb(theme.muted))
                                        .child(
                                            cx.tr("Drag the cards; off keeps them bottom-right"),
                                        ),
                                ),
                        )
                        .child(
                            Switch::new("float-movable", preferences.float_movable).on_toggle({
                                let this = cx.weak_entity();
                                move |on, _, cx| {
                                    let _ = this.update(cx, |this, cx| {
                                        this.change(
                                            |preferences| preferences.float_movable = on,
                                            cx,
                                        );
                                    });
                                }
                            }),
                        ),
                )
                .child(
                    Button::new("float-place-reset")
                        .label(cx.tr("Back to bottom-right"))
                        .variant(ButtonVariant::Ghost)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.change(|preferences| preferences.float_place = None, cx);
                        })),
                );
        }
        section
    }

    /// A setting that is on or off, with what it does below its name.
    fn switch_row(setting: Setting, on: bool, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        let this = cx.weak_entity();
        let (label, description) = setting.text();
        div()
            .flex()
            .items_center()
            .gap_3()
            .px_5()
            .py_3()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(cx.tr(label))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(theme.muted))
                            .child(cx.tr(description)),
                    ),
            )
            .child(Switch::new(setting.id(), on).on_toggle(move |on, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.change(|preferences| *setting.value(preferences) = on, cx);
                });
            }))
    }
}

/// The settings that are only on or off.
#[derive(Debug, Clone, Copy)]
enum Setting {
    OtherChats,
    ContactsText,
    ContactsImage,
    GroupsText,
    GroupsImage,
    ArchivedMentions,
}

impl Setting {
    /// Its name and what it does.
    fn text(self) -> (&'static str, &'static str) {
        match self {
            Self::OtherChats => ("Sounds for other chats", "Chime for other chats"),
            Self::ContactsText => ("Contacts: show message text", "In notifications"),
            Self::ContactsImage => (
                "Contacts: show image preview",
                "Photo and caption in notifications",
            ),
            Self::GroupsText => ("Groups: show message text", "In notifications"),
            Self::GroupsImage => (
                "Groups: show image preview",
                "Photo and caption in notifications",
            ),
            Self::ArchivedMentions => (
                "Muted and archived chats: notify only when mentioned",
                "Group mentions/replies only",
            ),
        }
    }

    fn value(self, preferences: &mut Preferences) -> &mut bool {
        match self {
            Self::OtherChats => &mut preferences.other_chats,
            Self::ContactsText => &mut preferences.contacts_preview.text,
            Self::ContactsImage => &mut preferences.contacts_preview.image,
            Self::GroupsText => &mut preferences.groups_preview.text,
            Self::GroupsImage => &mut preferences.groups_preview.image,
            Self::ArchivedMentions => &mut preferences.archived_mentions,
        }
    }

    /// Its switch's name, apart from the others'.
    fn id(self) -> &'static str {
        match self {
            Self::OtherChats => "other-chats",
            Self::ContactsText => "contacts-text",
            Self::ContactsImage => "contacts-image",
            Self::GroupsText => "groups-text",
            Self::GroupsImage => "groups-image",
            Self::ArchivedMentions => "archived-mentions",
        }
    }
}

/// The kinds of message with a sound of their own.
#[derive(Debug, Clone, Copy)]
enum Kind {
    Messages,
    Groups,
}

impl Kind {
    fn heading(self) -> &'static str {
        match self {
            Self::Messages => "Messages",
            Self::Groups => "Groups",
        }
    }

    fn id(self, part: &str) -> SharedString {
        format!("{}-{part}", self.heading().to_lowercase()).into()
    }

    fn alert(self, preferences: &mut Preferences) -> &mut Alert {
        match self {
            Self::Messages => &mut preferences.messages,
            Self::Groups => &mut preferences.groups,
        }
    }
}

impl Render for NotificationSettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.added) {
            self.new_word
                .update(cx, |field, cx| field.clear(window, cx));
        }
        let theme = *cx.theme();
        let preferences = self.notifier.read(cx).preferences();
        let words = self.notifier.read(cx).alert_words().clone();
        div()
            .flex()
            .flex_col()
            // First on the page, where it is found: fix250 buried it
            // below the sounds and Boss's live test could not see it.
            .child(self.popup_style(&preferences, cx))
            .child(div().px_5().py_1().child(separator(theme)))
            .child(Self::alert(Kind::Messages, preferences.messages, cx))
            .child(Self::alert(Kind::Groups, preferences.groups, cx))
            .child(self.custom_sound(&preferences, cx))
            .child(div().px_5().py_1().child(separator(theme)))
            .child(Self::switch_row(
                Setting::OtherChats,
                preferences.other_chats,
                cx,
            ))
            .when(preferences.popup_style != PopupStyle::Off, |panel| {
                panel
                    .child(Self::switch_row(
                        Setting::ContactsText,
                        preferences.contacts_preview.text,
                        cx,
                    ))
                    .child(Self::switch_row(
                        Setting::ContactsImage,
                        preferences.contacts_preview.image,
                        cx,
                    ))
                    .child(Self::switch_row(
                        Setting::GroupsText,
                        preferences.groups_preview.text,
                        cx,
                    ))
                    .child(Self::switch_row(
                        Setting::GroupsImage,
                        preferences.groups_preview.image,
                        cx,
                    ))
                    .child(self.preview_hidden(cx))
            })
            .child(div().px_5().py_1().child(separator(theme)))
            .child(Self::switch_row(
                Setting::ArchivedMentions,
                preferences.archived_mentions,
                cx,
            ))
            .child(div().px_5().py_1().child(separator(theme)))
            .child(Self::alert_words(&words, &self.new_word, cx))
    }
}
