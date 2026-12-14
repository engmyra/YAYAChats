//! The notification settings page: whether chats and groups chime, with
//! which tone, whether other chats chime while natizap is in use, and
//! the alert words.

mod alert_words;

use gpui::prelude::*;
use gpui::{
    App, Context, Div, Entity, FontWeight, SharedString, Stateful, Window, div, px, rgb, svg,
};
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{Icon, Submitted, Switch, TextInput, Tr as _, separator};

use crate::{Alert, Notifier, Preferences, Tone};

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
            .child(
                Switch::new(setting.text().0, on).on_toggle(move |on, _, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.change(|preferences| *setting.value(preferences) = on, cx);
                    });
                }),
            )
    }
}

/// The settings that are only on or off.
#[derive(Debug, Clone, Copy)]
enum Setting {
    OtherChats,
    Popups,
    Previews,
    ArchivedMentions,
}

impl Setting {
    /// Its name and what it does.
    fn text(self) -> (&'static str, &'static str) {
        match self {
            Self::OtherChats => (
                "Sounds for other chats",
                "While YAYAChats is in use, chime for chats other than the one open.",
            ),
            Self::Popups => (
                "System notifications",
                "While YAYAChats is in the background, show new messages in the \
                 system's notifications. Alert words and muted or archived \
                 mentions show one even while it is in use.",
            ),
            Self::Previews => (
                "Show message preview",
                "Show what the message says in the notification, not just who sent it.",
            ),
            Self::ArchivedMentions => (
                "Muted and archived chats: notify only when mentioned",
                "Muted and archived chats stay silent, except a group that                  mentions you or replies to your message, which shows a                  notification and chimes. One-to-one chats stay silent.",
            ),
        }
    }

    fn value(self, preferences: &mut Preferences) -> &mut bool {
        match self {
            Self::OtherChats => &mut preferences.other_chats,
            Self::Popups => &mut preferences.popups,
            Self::Previews => &mut preferences.previews,
            Self::ArchivedMentions => &mut preferences.archived_mentions,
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
            .child(Self::alert(Kind::Messages, preferences.messages, cx))
            .child(Self::alert(Kind::Groups, preferences.groups, cx))
            .child(div().px_5().py_1().child(separator(theme)))
            .child(Self::switch_row(
                Setting::OtherChats,
                preferences.other_chats,
                cx,
            ))
            .child(div().px_5().py_1().child(separator(theme)))
            .child(Self::switch_row(Setting::Popups, preferences.popups, cx))
            .when(preferences.popups, |panel| {
                panel.child(Self::switch_row(
                    Setting::Previews,
                    preferences.previews,
                    cx,
                ))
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
