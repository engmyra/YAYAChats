use gpui::prelude::*;
use gpui::Focusable as _;
use gpui::{
    App, Context, Div, Entity, FontWeight, SharedString, Stateful, Window, div, px, relative,
    rgb, svg,
};
use natizap_ui::theme::{ActiveTheme as _, DISPLAY_FONT, Theme};
use natizap_ui::{Icon, Submitted, TextInput, Tr as _, fill};

use crate::{QrMatrix, Session, SessionError, SessionState};

/// Side length of the rendered QR code, quiet zone excluded.
const QR_SIZE: f32 = 264.0;
/// Light border around the code; scanners need it to find the edges.
const QR_QUIET_ZONE: f32 = 20.0;

/// The screen shown until the session is connected: progress, the pairing QR
/// code, or why the session stopped with a way to try again.
#[derive(Debug)]
pub struct PairingView {
    session: Entity<Session>,
    /// The phone-number form stands instead of the QR code.
    by_phone: bool,
    phone: Entity<TextInput>,
}

impl PairingView {
    /// Creates a view that re-renders whenever `session` changes.
    pub fn new(session: Entity<Session>, cx: &mut Context<Self>) -> Self {
        cx.observe(&session, |_, _, cx| cx.notify()).detach();
        let phone = cx.new(|cx| TextInput::new("Phone number with country code", cx));
        cx.observe(&phone, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&phone, |view, phone, Submitted(_), cx| {
            let typed = phone.read(cx).text().to_owned();
            view.session
                .update(cx, |session, cx| session.ask_phone_code(&typed, cx));
        })
        .detach();
        Self {
            session,
            by_phone: false,
            phone,
        }
    }

    /// Link again by QR code, asked from the relink banner over
    /// the chats: the phone form stands down and the session
    /// restarts, discarding the dead keys, so a fresh QR code is
    /// waiting behind the media-folder choice.
    pub fn link_by_qr(&mut self, cx: &mut Context<Self>) {
        self.by_phone = false;
        self.session.update(cx, Session::restart);
        cx.notify();
    }

    /// Link again with a phone number, asked from the relink
    /// banner over the chats: the phone form stands when the
    /// pairing screen returns, behind the media-folder choice.
    pub fn link_by_phone(&mut self, cx: &mut Context<Self>) {
        self.by_phone = true;
        self.session.update(cx, Session::restart);
        cx.notify();
    }

    fn show_phone_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.by_phone = true;
        window.focus(&self.phone.focus_handle(cx), cx);
        cx.notify();
    }
}

impl Render for PairingView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let body = match self.session.read(cx).state() {
            SessionState::AwaitingPairing(qr) if !self.by_phone => {
                let qr = qr.clone();
                pairing(&qr, theme, self.phone_link(cx), cx)
            }
            SessionState::AwaitingPairing(_) => self.phone_form(theme, cx),
            SessionState::PairingExpired if self.by_phone => self.phone_form(theme, cx),
            SessionState::Starting => notice(cx.tr("Connecting…"), cx.tr("Reaching WhatsApp."), theme),
            SessionState::Paired => notice(
                cx.tr("Linked"),
                cx.tr("Bringing your chats over from your phone…"),
                theme,
            ),
            SessionState::Connected => notice(cx.tr("Connected"), cx.tr("Opening your chats…"), theme),
            SessionState::Reconnecting => notice(
                cx.tr("Reconnecting…"),
                cx.tr("The connection dropped. YAYAChats keeps trying."),
                theme,
            ),
            SessionState::PairingExpired => notice(
                cx.tr("The code expired"),
                cx.tr("Codes refresh for a few minutes, then stop until you ask for a new one."),
                theme,
            )
            .child(Self::restart_button(cx.tr("Show a new code"), cx))
            .child(self.phone_link(cx)),
            SessionState::LoggedOut => notice(
                cx.tr("This computer was unlinked"),
                cx.tr(
                    "It was removed from Linked devices on your phone. Link it again to keep using YAYAChats.",
                ),
                theme,
            )
            .child(Self::restart_button(cx.tr("Link again"), cx))
            .child(self.phone_link(cx)),
            SessionState::Failed(error) => notice(
                cx.tr("YAYAChats could not connect"),
                failure(error, cx),
                theme,
            )
            .child(Self::restart_button(cx.tr("Try again"), cx)),
        };
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p_8()
            .bg(rgb(theme.pane))
            .text_color(rgb(theme.text))
            .child(
                // One sheet of glass in the middle of the window.
                div()
                    .px_10()
                    .py_8()
                    .rounded(px(28.0))
                    .bg(rgb(theme.panel))
                    .map(|sheet| theme.glass(sheet))
                    .child(body),
            )
    }
}

impl PairingView {
    fn restart_button(label: &'static str, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        div()
            .id("restart")
            .mt_2()
            .px_5()
            .py_2p5()
            .rounded_full()
            .bg(rgb(theme.accent))
            .text_color(rgb(theme.accent_ink))
            .font_weight(FontWeight::SEMIBOLD)
            .cursor_pointer()
            .hover(|style| style.opacity(0.9))
            .on_click(cx.listener(|this, _, _, cx| {
                this.session.update(cx, Session::restart);
            }))
            .child(label)
    }
    /// "Link with phone number instead", as WhatsApp Web words it.
    fn phone_link(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = *cx.theme();
        div()
            .id("link-with-phone")
            .mt_2()
            .text_color(rgb(theme.accent))
            .font_weight(FontWeight::SEMIBOLD)
            .cursor_pointer()
            .hover(|style| style.opacity(0.85))
            .on_click(cx.listener(|this, _, window, cx| {
                // An expired or unlinked session has no live
                // connection to ask on; restart first, and the form
                // is standing when the QR code returns.
                if matches!(
                    this.session.read(cx).state(),
                    SessionState::PairingExpired | SessionState::LoggedOut
                ) {
                    this.session.update(cx, Session::restart);
                }
                this.show_phone_form(window, cx);
            }))
            .child(cx.tr("Link with phone number instead"))
    }

    /// The phone-number form: type the number, get the code, type
    /// the code on the phone. The QR code keeps rotating behind
    /// it; whichever the phone completes first links.
    fn phone_form(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let session = self.session.read(cx);
        let code = session
            .phone_code()
            .map(|(code, timeout)| (code.to_owned(), timeout.as_secs().div_ceil(60).max(1)));
        let error = session.phone_error().map(str::to_owned);
        let asking = session.phone_asking();
        let steps = [
            cx.tr("Open WhatsApp on your phone"),
            cx.tr("Go to Settings, then Linked devices"),
            cx.tr("Tap Link a device, then Link with phone number instead"),
            cx.tr("Type the code shown here"),
        ];
        let mut form = div()
            .w(px(420.0))
            .flex()
            .flex_col()
            .gap_4()
            .child(
                heading(cx.tr("Link with phone number"))
                    .text_size(px(28.0))
                    .line_height(relative(1.1)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .children(steps.iter().enumerate().map(|(index, step)| {
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .size(px(26.0))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_full()
                                    .bg(rgb(theme.raised))
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme.accent))
                                    .child((index + 1).to_string()),
                            )
                            .child(div().flex_1().min_w_0().child(*step))
                    })),
            )
            .child(self.phone.clone());
        if let Some((code, minutes)) = code {
            let shown = if code.len() == 8 {
                format!("{}-{}", &code[..4], &code[4..])
            } else {
                code
            };
            form = form
                .child(
                    div()
                        .flex()
                        .justify_center()
                        .py_3()
                        .rounded_2xl()
                        .bg(rgb(theme.raised))
                        .text_size(px(36.0))
                        .font_weight(FontWeight::BOLD)
                        .child(shown),
                )
                .child(
                    div()
                        .text_center()
                        .text_size(px(13.0))
                        .text_color(rgb(theme.muted))
                        .child(fill(
                            cx.tr("The code stands for about {minutes} minutes."),
                            &[("minutes", &minutes.to_string())],
                        )),
                );
        }
        if let Some(error) = error {
            form = form.child(
                div()
                    .text_size(px(13.0))
                    .text_color(rgb(theme.alert))
                    .child(error),
            );
        }
        form.child(
            div()
                .flex()
                .items_center()
                .gap_4()
                .child(
                    div()
                        .id("get-phone-code")
                        .px_5()
                        .py_2p5()
                        .rounded_full()
                        .bg(rgb(theme.accent))
                        .text_color(rgb(theme.accent_ink))
                        .font_weight(FontWeight::SEMIBOLD)
                        .cursor_pointer()
                        .hover(|style| style.opacity(0.9))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let typed = this.phone.read(cx).text().to_owned();
                            this.session
                                .update(cx, |session, cx| session.ask_phone_code(&typed, cx));
                        }))
                        .child(if asking {
                            cx.tr("Asking WhatsApp…")
                        } else if self.session.read(cx).phone_code().is_some() {
                            cx.tr("Get a new code")
                        } else {
                            cx.tr("Get code")
                        }),
                )
                .child(
                    div()
                        .id("back-to-qr")
                        .text_color(rgb(theme.accent))
                        .font_weight(FontWeight::SEMIBOLD)
                        .cursor_pointer()
                        .hover(|style| style.opacity(0.85))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.by_phone = false;
                            this.session.update(cx, Session::cancel_phone_code);
                            cx.notify();
                        }))
                        .child(cx.tr("Back to QR code")),
                ),
        )
    }
}

fn notice(title: &'static str, detail: impl Into<SharedString>, theme: Theme) -> Div {
    div()
        .max_w(px(420.0))
        .flex()
        .flex_col()
        .items_center()
        .gap_2()
        .text_center()
        .child(heading(title).text_size(px(24.0)))
        .child(div().text_color(rgb(theme.muted)).child(detail.into()))
}

fn heading(text: &'static str) -> Div {
    div()
        .font_family(DISPLAY_FONT)
        .font_weight(FontWeight::BOLD)
        .child(text)
}

/// Why the session stopped, as the user reads it.
fn failure(error: &SessionError, cx: &App) -> String {
    match error {
        SessionError::Start(_) => error.to_string(),
        SessionError::Qr(_) => cx
            .tr("WhatsApp sent a pairing code that cannot be shown as a QR code.")
            .to_owned(),
        SessionError::Pairing(reason) => {
            fill(cx.tr("Linking failed: {reason}"), &[("reason", reason)])
        }
        SessionError::NoMultiDevice => cx
            .tr("The phone's WhatsApp does not support linked devices. Update it and try again.")
            .to_owned(),
        SessionError::Replaced => cx
            .tr("This account was opened in another YAYAChats instance.")
            .to_owned(),
        SessionError::Outdated => cx
            .tr("WhatsApp rejected this client version. YAYAChats needs an update.")
            .to_owned(),
        SessionError::Refused(reason) => fill(
            cx.tr("WhatsApp refused the connection: {reason}"),
            &[("reason", reason)],
        ),
        SessionError::TemporarilyBanned { expires_in } => fill(
            cx.tr("The account is temporarily banned for {minutes} min."),
            &[("minutes", &expires_in.as_secs().div_ceil(60).to_string())],
        ),
    }
}

fn pairing(qr: &QrMatrix, theme: Theme, phone_link: Stateful<Div>, cx: &App) -> Div {
    let steps = [
        cx.tr("Open WhatsApp on your phone"),
        cx.tr("Go to Settings, then Linked devices"),
        cx.tr("Tap Link a device and point the camera here"),
    ];
    div()
        .flex()
        .items_center()
        .gap(px(56.0))
        .child(
            // Free to shrink and wrap: the text runs longer in some
            // languages than in English, and must not slide under the code.
            div()
                .flex_1()
                .min_w_0()
                .max_w(px(380.0))
                .flex()
                .flex_col()
                .gap_6()
                .child(
                    heading(cx.tr("Link YAYAChats to your phone"))
                        .text_size(px(32.0))
                        .line_height(relative(1.1)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_4()
                        .children(steps.iter().enumerate().map(|(index, step)| {
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .child(
                                    div()
                                        .size(px(26.0))
                                        .flex_none()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded_full()
                                        .bg(rgb(theme.raised))
                                        .text_size(px(13.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme.accent))
                                        .child((index + 1).to_string()),
                                )
                                .child(div().flex_1().min_w_0().child(*step))
                        })),
                )
                .child(phone_link)
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap_2()
                        .pt_2()
                        .text_size(px(13.0))
                        .text_color(rgb(theme.muted))
                        .child(
                            svg()
                                .path(Icon::Lock.path())
                                .size(px(14.0))
                                .flex_none()
                                .mt(px(2.0))
                                .text_color(rgb(theme.muted)),
                        )
                        .child(div().flex_1().min_w_0().child(cx.tr(
                            "Messages stay end-to-end encrypted and are kept on this computer.",
                        ))),
                ),
        )
        .child(qr_code(qr, theme))
}

#[expect(
    clippy::cast_precision_loss,
    reason = "QR codes are at most 177 modules wide, exactly representable in f32"
)]
fn qr_code(qr: &QrMatrix, theme: Theme) -> Div {
    let module = px(QR_SIZE / qr.width() as f32);
    // The code is always dark on white, whatever the theme: a light
    // theme's deepest surface is a pale grey phones cannot read.
    let ink = if theme.is_light() {
        theme.text
    } else {
        theme.deep
    };
    div()
        .flex_none()
        .p(px(QR_QUIET_ZONE))
        .bg(rgb(0xff_ff_ff))
        .rounded_2xl()
        .children(qr.rows().map(|row| {
            div().flex().children(
                row.iter()
                    .map(|&dark| div().size(module).when(dark, |m| m.bg(rgb(ink)))),
            )
        }))
}
