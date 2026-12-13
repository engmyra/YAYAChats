//! Asking for the password: over the whole window while natizap is
//! locked, or in a dialog before the locked chats show.

use gpui::Focusable as _;
use gpui::prelude::*;
use gpui::{
    Context, Div, Entity, EventEmitter, FontWeight, KeyDownEvent, Window, div, px, rgb, svg,
};
use natizap_ui::theme::{ActiveTheme as _, DISPLAY_FONT, Theme};
use natizap_ui::{Button, ButtonVariant, Icon, Tr as _, dialog};

use crate::field::{PasswordEntered, PasswordField};
use crate::keeper::AppLock;

/// What the password is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Guarding {
    /// natizap as a whole, while it is locked: the screen fills the
    /// window and unlocking unlocks natizap.
    App,
    /// The locked chats: a dialog, and natizap stays as it was.
    LockedChats,
}

/// The right password was typed.
#[derive(Debug, Clone, Copy)]
pub struct Unlocked;

/// The user gave up on the locked chats.
#[derive(Debug, Clone, Copy)]
pub struct UnlockDismissed;

/// Asks for natizap's password; emits [`Unlocked`] once it is typed, and
/// [`UnlockDismissed`] when the user gives up on the locked chats.
#[derive(Debug)]
pub struct LockScreen {
    lock: Entity<AppLock>,
    guarding: Guarding,
    field: Entity<PasswordField>,
    /// The last password typed was wrong.
    wrong: bool,
    checking: bool,
}

impl EventEmitter<Unlocked> for LockScreen {}
impl EventEmitter<UnlockDismissed> for LockScreen {}

impl LockScreen {
    /// Asks for `lock`'s password, for what `guarding` says.
    pub fn new(
        lock: Entity<AppLock>,
        guarding: Guarding,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = cx.new(|cx| PasswordField::new("Password", cx));
        cx.subscribe(&field, |screen, _, _: &PasswordEntered, cx| {
            screen.submit(cx);
        })
        .detach();
        window.focus(&field.focus_handle(cx), cx);
        Self {
            lock,
            guarding,
            field,
            wrong: false,
            checking: false,
        }
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let password = self.field.read(cx).text().to_owned();
        if password.is_empty() || self.checking {
            return;
        }
        self.checking = true;
        let checking = self.lock.update(cx, |lock, cx| match self.guarding {
            Guarding::App => lock.unlock(password, cx),
            Guarding::LockedChats => lock.check(password, cx),
        });
        cx.spawn(async move |this, cx| {
            let right = checking.await;
            let _ = this.update(cx, |screen, cx| {
                screen.checking = false;
                screen.wrong = !right;
                screen.field.update(cx, PasswordField::clear);
                if right {
                    cx.emit(Unlocked);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn card(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let (heading, detail) = match self.guarding {
            Guarding::App => (
                cx.tr("YAYAChats is locked"),
                cx.tr("Type your password to open your chats."),
            ),
            Guarding::LockedChats => (
                cx.tr("Locked chats"),
                cx.tr("Type your password to see your locked chats."),
            ),
        };
        let buttons = div().w_full().flex().gap_2().justify_end();
        let buttons = match self.guarding {
            Guarding::App => buttons.child(
                div().flex_1().child(
                    Button::new("unlock")
                        .label(cx.tr("Unlock"))
                        .on_click(cx.listener(|screen, _, _, cx| screen.submit(cx))),
                ),
            ),
            Guarding::LockedChats => buttons
                .child(
                    Button::new("unlock-cancel")
                        .label(cx.tr("Cancel"))
                        .variant(ButtonVariant::Ghost)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(UnlockDismissed))),
                )
                .child(
                    Button::new("unlock")
                        .label(cx.tr("Open"))
                        .on_click(cx.listener(|screen, _, _, cx| screen.submit(cx))),
                ),
        };
        div()
            .w(px(340.0))
            .p_6()
            .flex()
            .flex_col()
            .items_center()
            .gap_3()
            .rounded(px(16.0))
            .bg(rgb(theme.panel))
            .map(|card| theme.glass(card))
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.emit(UnlockDismissed);
                }
            }))
            .child(
                div()
                    .size(px(56.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(rgb(theme.raised))
                    .child(
                        svg()
                            .path(Icon::Lock.path())
                            .size(px(24.0))
                            .text_color(rgb(theme.accent)),
                    ),
            )
            .child(
                div()
                    .font_family(DISPLAY_FONT)
                    .text_size(px(20.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(heading),
            )
            .child(
                div()
                    .text_size(px(13.0))
                    .text_center()
                    .text_color(rgb(theme.muted))
                    .child(detail),
            )
            .child(div().w_full().pt_1().child(self.field.clone()))
            .child(
                div()
                    .h(px(16.0))
                    .text_size(px(12.5))
                    .text_color(rgb(theme.alert))
                    .when(self.wrong, |line| {
                        line.child(cx.tr("Wrong password. Try again."))
                    }),
            )
            .child(buttons)
    }
}

impl Render for LockScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Over the whole window nothing else takes keys, so the field takes
        // them back from whatever closed behind the lock and focused itself.
        let focus = self.field.focus_handle(cx);
        if self.guarding == Guarding::App && !focus.is_focused(window) {
            window.focus(&focus, cx);
        }
        let theme = *cx.theme();
        let card = self.card(theme, cx);
        match self.guarding {
            Guarding::App => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb(theme.pane))
                .child(card)
                .into_any_element(),
            Guarding::LockedChats => {
                let screen = cx.weak_entity();
                dialog(
                    window,
                    card.id("locked-chats-unlock").occlude(),
                    move |_, cx| {
                        let _ = screen.update(cx, |_, cx| cx.emit(UnlockDismissed));
                    },
                    theme,
                )
                .into_any_element()
            }
        }
    }
}
