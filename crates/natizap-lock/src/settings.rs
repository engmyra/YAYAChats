//! The privacy page of the settings: turning the lock on or off, its
//! password, and how soon it locks.

use gpui::Focusable as _;
use gpui::prelude::*;
use gpui::{Context, Div, Entity, FontWeight, SharedString, Task, Window, div, px, rgb};
use natizap_ui::theme::{ActiveTheme as _, Theme};
use natizap_ui::{BlurMode, Button, ButtonVariant, Switch, Tr as _, separator};

use crate::field::{PasswordEntered, PasswordField};
use crate::keeper::{AppLock, LockAfter, SHORTEST_PASSWORD};

/// What the page is in the middle of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Editing {
    None,
    /// Choosing the first password.
    Setting,
    /// Changing it, the current one asked first.
    Changing,
    /// Turning the lock off, the current password asked first.
    Removing,
}

/// Turns [`AppLock`] on or off and changes it: the privacy page of the
/// settings window.
#[derive(Debug)]
pub struct LockSettings {
    lock: Entity<AppLock>,
    editing: Editing,
    current: Entity<PasswordField>,
    new: Entity<PasswordField>,
    repeat: Entity<PasswordField>,
    /// Why the last attempt was refused, in English.
    problem: Option<&'static str>,
    busy: bool,
    /// A field had the keyboard when the editor closed: it is let go on
    /// the next frame, or the keys would go to a field no longer drawn.
    release_focus: bool,
}

impl LockSettings {
    /// Shows and changes `lock`.
    pub fn new(lock: Entity<AppLock>, cx: &mut Context<Self>) -> Self {
        cx.observe(&lock, |_, _, cx| cx.notify()).detach();
        let [current, new, repeat] =
            ["Current password", "New password", "Repeat it"].map(|placeholder| {
                let field = cx.new(|cx| PasswordField::new(placeholder, cx));
                cx.subscribe(&field, |settings, _, _: &PasswordEntered, cx| {
                    settings.confirm(cx);
                })
                .detach();
                field
            });
        Self {
            lock,
            editing: Editing::None,
            current,
            new,
            repeat,
            problem: None,
            busy: false,
            release_focus: false,
        }
    }

    fn start(&mut self, editing: Editing, window: &mut Window, cx: &mut Context<Self>) {
        for field in [&self.current, &self.new, &self.repeat] {
            field.update(cx, PasswordField::clear);
        }
        self.editing = editing;
        self.problem = None;
        let first = match editing {
            Editing::Setting => Some(&self.new),
            Editing::Changing | Editing::Removing => Some(&self.current),
            Editing::None => None,
        };
        match first {
            Some(first) => window.focus(&first.focus_handle(cx), cx),
            None => window.blur(cx),
        }
        cx.notify();
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let current = self.current.read(cx).text().to_owned();
        let new = self.new.read(cx).text().to_owned();
        let task: Task<bool> = match self.editing {
            Editing::None => return,
            Editing::Removing => self
                .lock
                .update(cx, |lock, cx| lock.remove_password(current, cx)),
            Editing::Setting | Editing::Changing => {
                if new.chars().count() < SHORTEST_PASSWORD {
                    self.problem = Some("Use at least 4 characters.");
                    cx.notify();
                    return;
                }
                if new != self.repeat.read(cx).text() {
                    self.problem = Some("The passwords do not match.");
                    cx.notify();
                    return;
                }
                let current = (self.editing == Editing::Changing).then_some(current);
                self.lock
                    .update(cx, |lock, cx| lock.set_password(current, new, cx))
            }
        };
        self.busy = true;
        cx.spawn(async move |this, cx| {
            let done = task.await;
            let _ = this.update(cx, |settings, cx| {
                settings.busy = false;
                if done {
                    settings.editing = Editing::None;
                    settings.problem = None;
                    settings.release_focus = true;
                } else {
                    settings.problem = Some("Wrong current password.");
                    settings.current.update(cx, PasswordField::clear);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn editor(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let fields: Vec<Entity<PasswordField>> = match self.editing {
            Editing::None => Vec::new(),
            Editing::Setting => vec![self.new.clone(), self.repeat.clone()],
            Editing::Changing => vec![self.current.clone(), self.new.clone(), self.repeat.clone()],
            Editing::Removing => vec![self.current.clone()],
        };
        let (confirm, variant) = match self.editing {
            Editing::Removing => (cx.tr("Turn off"), ButtonVariant::Danger),
            _ => (cx.tr("Save"), ButtonVariant::Primary),
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .children(fields)
            .children(self.problem.map(|problem| {
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.alert))
                    .child(cx.tr(problem))
            }))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("lock-cancel")
                            .label(cx.tr("Cancel"))
                            .variant(ButtonVariant::Ghost)
                            .on_click(cx.listener(|settings, _, window, cx| {
                                settings.start(Editing::None, window, cx);
                            })),
                    )
                    .child(
                        Button::new("lock-confirm")
                            .label(confirm)
                            .variant(variant)
                            .on_click(cx.listener(|settings, _, _, cx| settings.confirm(cx))),
                    ),
            )
    }

    /// How much of the chats is blurred until hovered, and the panic
    /// shortcut that blurs everything at once.
    fn blur_section(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let chosen = self.lock.read(cx).blur_mode();
        section(theme, cx.tr("Privacy blur"))
            .child(row(
                cx.tr("Blur chats until you hover them"),
                cx.tr(
                    "Names, previews and messages hide behind soft bars and return                      while the pointer rests on them. Ctrl+Shift+H blurs everything                      at once, and again to show it.",
                ),
                theme,
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .children(BlurMode::ALL.into_iter().map(|mode| {
                        Button::new(SharedString::from(format!("blur-{mode:?}")))
                            .label(cx.tr(mode.label()))
                            .variant(ButtonVariant::Secondary)
                            .selected(mode == chosen)
                            .on_click(cx.listener(move |settings, _, _, cx| {
                                settings
                                    .lock
                                    .update(cx, |lock, cx| lock.set_blur_mode(mode, cx));
                            }))
                    })),
            )
    }

    fn when_section(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let chosen = self.lock.read(cx).lock_after();
        section(theme, cx.tr("Lock when YAYAChats is in the background"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .children(LockAfter::ALL.into_iter().map(|after| {
                        Button::new(SharedString::from(format!("lock-after-{after:?}")))
                            .label(cx.tr(after.label()))
                            .variant(ButtonVariant::Secondary)
                            .selected(after == chosen)
                            .on_click(cx.listener(move |settings, _, _, cx| {
                                settings
                                    .lock
                                    .update(cx, |lock, cx| lock.set_lock_after(after, cx));
                            }))
                    })),
            )
            .child(
                row(
                    cx.tr("Password"),
                    cx.tr("Asked when YAYAChats opens, and to see locked chats."),
                    theme,
                )
                .child(
                    Button::new("lock-change")
                        .label(cx.tr("Change password"))
                        .variant(ButtonVariant::Secondary)
                        .on_click(cx.listener(|settings, _, window, cx| {
                            settings.start(Editing::Changing, window, cx);
                        })),
                ),
            )
    }
}

impl Render for LockSettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.release_focus) {
            window.blur(cx);
        }
        let theme = *cx.theme();
        let set = self.lock.read(cx).is_set();
        let on = match self.editing {
            Editing::Setting => true,
            Editing::Removing => false,
            Editing::None | Editing::Changing => set,
        };
        div()
            .flex()
            .flex_col()
            .child(
                section(theme, cx.tr("App lock"))
                    .child(
                        row(
                            cx.tr("Lock YAYAChats with a password"),
                            cx.tr(
                                "Keeps others using this computer out of your chats. It does \
                                 not encrypt them.",
                            ),
                            theme,
                        )
                        .child(Switch::new("app-lock", on).on_toggle({
                            let settings = cx.weak_entity();
                            move |on, window, cx| {
                                let _ = settings.update(cx, |settings, cx| {
                                    let editing = match (on, set) {
                                        (true, false) => Editing::Setting,
                                        (false, true) => Editing::Removing,
                                        _ => Editing::None,
                                    };
                                    settings.start(editing, window, cx);
                                });
                            }
                        })),
                    )
                    .when(self.editing != Editing::None, |section| {
                        section.child(self.editor(theme, cx))
                    }),
            )
            .when(set && self.editing == Editing::None, |page| {
                page.child(div().px_5().py_1().child(separator(theme)))
                    .child(self.when_section(theme, cx))
            })
            .child(div().px_5().py_1().child(separator(theme)))
            .child(self.blur_section(theme, cx))
    }
}

/// A part of the page under its heading.
fn section(theme: Theme, heading: &str) -> Div {
    div().flex().flex_col().gap_3().px_5().py_3().child(
        div()
            .text_size(px(13.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(theme.muted))
            .child(heading.to_owned()),
    )
}

/// A setting's name and what it means, with room for its control after.
fn row(label: &str, detail: &str, theme: Theme) -> Div {
    div().flex().items_center().gap_3().child(
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_0p5()
            .child(label.to_owned())
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(detail.to_owned()),
            ),
    )
}
