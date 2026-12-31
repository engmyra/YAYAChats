use std::sync::Arc;
use std::time::Duration;

use gpui::{Context, Entity, Task};
use natizap_protocol::whatsapp_rust::prelude::{Event, EventKind};
use natizap_protocol::{Protocol, StartError};

use crate::QrMatrix;

/// Protocol events that move the session through its lifecycle.
const LIFECYCLE_EVENTS: &[EventKind] = &[
    EventKind::PairingQrCode,
    EventKind::PairingQrCodesExhausted,
    EventKind::PairingCode,
    EventKind::PairingCodeRefresh,
    EventKind::PairingCodeError,
    EventKind::PairSuccess,
    EventKind::PairError,
    EventKind::QrScannedWithoutMultidevice,
    EventKind::Connected,
    EventKind::Disconnected,
    EventKind::LoggedOut,
    EventKind::StreamReplaced,
    EventKind::ClientOutdated,
    EventKind::ConnectFailure,
    EventKind::TemporaryBan,
];

/// Where the session is in its lifecycle.
#[derive(Debug)]
pub enum SessionState {
    /// Opening the local store and connecting to WhatsApp.
    Starting,
    /// Not linked yet: the phone must scan this QR code. WhatsApp rotates the
    /// code periodically, so the state is replaced on each rotation.
    AwaitingPairing(QrMatrix),
    /// WhatsApp stopped issuing QR codes because none was scanned in time;
    /// [`Session::restart`] asks for new ones.
    PairingExpired,
    /// The phone accepted the link; the first connection is being set up.
    Paired,
    /// Linked and authenticated.
    Connected,
    /// The connection dropped after being established; the client is
    /// reconnecting on its own.
    Reconnecting,
    /// The phone unlinked this device; [`Session::restart`] starts a new
    /// pairing.
    LoggedOut,
    /// The session stopped and needs the user's attention.
    Failed(SessionError),
}

/// Why a session stopped.
#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    /// The protocol client could not start.
    #[error(transparent)]
    Start(Arc<StartError>),
    /// WhatsApp issued a pairing payload that does not fit in a QR code.
    #[error("received a pairing code that cannot be shown as a QR code")]
    Qr(#[source] qrcode::types::QrError),
    /// The phone scanned the code but linking failed.
    #[error("linking failed: {0}")]
    Pairing(String),
    /// The phone that scanned the code does not support linked devices.
    #[error("the phone's WhatsApp does not support linked devices; update it and try again")]
    NoMultiDevice,
    /// Another client took over this device's connection, usually a second
    /// natizap window or process.
    #[error("this account was opened in another YAYAChats instance")]
    Replaced,
    /// WhatsApp rejected this client's protocol version.
    #[error("WhatsApp rejected this client version; YAYAChats needs an update")]
    Outdated,
    /// WhatsApp refused the connection.
    #[error("WhatsApp refused the connection: {0}")]
    Refused(String),
    /// The account is temporarily banned from linked devices.
    #[error("the account is temporarily banned for {}s", .expires_in.as_secs())]
    TemporarilyBanned {
        /// Time left until the ban expires.
        expires_in: Duration,
    },
}

/// Messages from the protocol client (on Tokio) to the session (on the UI
/// thread).
enum Update {
    Pairing(QrMatrix),
    PairingExpired,
    PhoneCode(String, Duration),
    PhoneCodeRefresh(bool),
    PhoneCodeError(String),
    Paired,
    Connected,
    Disconnected,
    LoggedOut(String),
    Failed(SessionError),
}

/// One attribute of a raw stanza, for the unlink log line:
/// only the named keys are ever read, so an appeal token or
/// address in the same stanza never reaches the log.
fn raw_attr(
    raw: Option<&natizap_protocol::whatsapp_rust::wacore_binary::Node>,
    key: &str,
) -> String {
    raw.and_then(|raw| {
        raw.attrs
            .iter()
            .find(|(name, _)| name.as_ref() == key)
            .map(|(_, value)| format!("{value:?}"))
    })
    .unwrap_or_else(|| "none".to_owned())
}

impl Update {
    fn from_event(event: &Event) -> Option<Self> {
        let update = match event {
            Event::PairingQrCode(qr) => match QrMatrix::encode(&qr.code) {
                Ok(qr) => Self::Pairing(qr),
                Err(error) => Self::Failed(SessionError::Qr(error)),
            },
            Event::PairingQrCodesExhausted(_) => Self::PairingExpired,
            Event::PairingCode(code) => Self::PhoneCode(code.code.clone(), code.timeout),
            Event::PairingCodeRefresh(refresh) => Self::PhoneCodeRefresh(refresh.force_manual),
            Event::PairingCodeError(error) => Self::PhoneCodeError(error.error.clone()),
            Event::PairSuccess(_) => Self::Paired,
            Event::PairError(e) => Self::Failed(SessionError::Pairing(e.error.clone())),
            Event::QrScannedWithoutMultidevice(_) => Self::Failed(SessionError::NoMultiDevice),
            Event::Connected(_) => Self::Connected,
            Event::Disconnected(_) => Self::Disconnected,
            Event::LoggedOut(out) => Self::LoggedOut(format!(
                "reason={:?} on_connect={} raw_tag={} code={} conflict={} violation_reason={} logout_message={}",
                out.reason,
                out.on_connect,
                out.raw.as_ref().map_or("none", |raw| &*raw.tag),
                raw_attr(out.raw.as_ref(), "code"),
                out.raw
                    .as_ref()
                    .and_then(|raw| raw.get_optional_child("conflict"))
                    .map_or_else(
                        || "none".to_owned(),
                        |conflict| raw_attr(Some(conflict), "type")
                    ),
                raw_attr(out.raw.as_ref(), "violation_reason"),
                if out.logout_message.is_some() {
                    "present"
                } else {
                    "none"
                }
            )),
            Event::StreamReplaced(_) => Self::Failed(SessionError::Replaced),
            Event::ClientOutdated(_) => Self::Failed(SessionError::Outdated),
            Event::ConnectFailure(f) => Self::Failed(SessionError::Refused(
                f.message
                    .clone()
                    .unwrap_or_else(|| format!("{:?}", f.reason)),
            )),
            Event::TemporaryBan(ban) => Self::Failed(SessionError::TemporarilyBanned {
                expires_in: ban.expire,
            }),
            _ => return None,
        };
        Some(update)
    }
}

/// Where the link between natizap and the user's phone stands.
///
/// Create it with [`Session::new`] inside `cx.new`; it notifies observers on
/// every state change.
#[derive(Debug)]
pub struct Session {
    protocol: Entity<Protocol>,
    state: SessionState,
    /// The phone number a pairing code was last asked for, kept so
    /// WhatsApp asking for a refresh can mint the next code for the
    /// same number without the user typing it again.
    phone_number: Option<String>,
    /// The pairing code to type on the phone, and how long WhatsApp
    /// said it stands. QR rotations never clear it: the two clocks
    /// are unrelated, and a code being typed outlives several QRs.
    phone_code: Option<(String, Duration)>,
    /// Why the last pairing-code ask failed, as the user reads it.
    phone_error: Option<String>,
    /// A pairing-code ask is in flight.
    phone_asking: bool,
    _phone_task: Option<Task<()>>,
    /// This session was connected once, so a later drop is a
    /// reconnect to watch, never a pairing to leave alone.
    was_connected: bool,
    /// Restarts the client while a reconnect drags (fix549).
    _watchdog: Option<Task<()>>,
    _events: Task<()>,
}

impl Session {
    /// Follows the lifecycle of `protocol`'s client.
    pub fn new(protocol: Entity<Protocol>, cx: &mut Context<Self>) -> Self {
        let events = protocol.read(cx).subscribe(LIFECYCLE_EVENTS);
        let events = cx.spawn(async move |this, cx| {
            while let Ok(event) = events.recv().await {
                let Some(update) = Update::from_event(&event) else {
                    continue;
                };
                let applied = this.update(cx, |session, cx| {
                    session.apply(update, cx);
                    cx.notify();
                });
                if applied.is_err() {
                    break;
                }
            }
        });
        cx.subscribe(&protocol, |session, _, error: &Arc<StartError>, cx| {
            session.apply(Update::Failed(SessionError::Start(error.clone())), cx);
            cx.notify();
        })
        .detach();
        Self {
            protocol,
            state: SessionState::Starting,
            phone_number: None,
            phone_code: None,
            phone_error: None,
            phone_asking: false,
            _phone_task: None,
            was_connected: false,
            _watchdog: None,
            _events: events,
        }
    }

    /// The current state.
    #[must_use]
    pub fn state(&self) -> &SessionState {
        &self.state
    }

    /// Whether the phone has linked this device, even if the connection is
    /// momentarily down.
    #[must_use]
    pub fn is_linked(&self) -> bool {
        matches!(
            self.state,
            SessionState::Paired | SessionState::Connected | SessionState::Reconnecting
        )
    }

    /// Restarts the protocol client from scratch, e.g. to get fresh QR codes
    /// after [`SessionState::PairingExpired`].
    pub fn restart(&mut self, cx: &mut Context<Self>) {
        self.protocol.update(cx, Protocol::restart);
        self.state = SessionState::Starting;
        self.phone_number = None;
        self.phone_code = None;
        self.phone_error = None;
        self.phone_asking = false;
        self._phone_task = None;
        self._watchdog = None;
        cx.notify();
    }

    /// A reconnect that drags past 45 seconds is a dead socket
    /// the client keeps retrying inside itself (fix549): the
    /// banner stood for minutes after the internet was back
    /// and unsent messages hung with it. Restart the client
    /// from scratch (keys kept, no new pairing) and keep
    /// restarting every 45 seconds until it connects, fails
    /// for a named reason, or is unlinked.
    fn start_watchdog(&mut self, cx: &mut Context<Self>) {
        if self._watchdog.is_some() || !self.was_connected {
            return;
        }
        self._watchdog = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(45))
                    .await;
                let keep = this.update(cx, |session, cx| {
                    if matches!(session.state, SessionState::Reconnecting) {
                        tracing::warn!("reconnect dragging; restarting the client");
                        natizap_ui::log_note(
                            "session: reconnect over 45s, restarting the client",
                        );
                        session.protocol.update(cx, Protocol::restart);
                        cx.notify();
                        true
                    } else {
                        false
                    }
                });
                if !matches!(keep, Ok(true)) {
                    break;
                }
            }
        }));
    }

    /// The pairing code to type on the phone, while one stands.
    #[must_use]
    pub fn phone_code(&self) -> Option<(&str, Duration)> {
        self.phone_code
            .as_ref()
            .map(|(code, timeout)| (code.as_str(), *timeout))
    }

    /// Why the last pairing-code ask failed, while that stands.
    #[must_use]
    pub fn phone_error(&self) -> Option<&str> {
        self.phone_error.as_deref()
    }

    /// Whether a pairing-code ask is in flight.
    #[must_use]
    pub fn phone_asking(&self) -> bool {
        self.phone_asking
    }

    /// Asks WhatsApp for a pairing code for `phone_number` as typed
    /// (a plus sign, spaces and brackets are forgiven). A code
    /// already standing for another number is withdrawn first, so
    /// the phone never holds two live codes for this computer.
    pub fn ask_phone_code(&mut self, typed: &str, cx: &mut Context<Self>) {
        if self.phone_asking {
            return;
        }
        let Some(phone_number) = phone_digits(typed) else {
            self.phone_error = Some(
                "Enter the full phone number with its country code, like +260 97 123 4567."
                    .to_owned(),
            );
            cx.notify();
            return;
        };
        self.phone_code = None;
        self.phone_number = Some(phone_number.clone());
        self.phone_error = None;
        self.phone_asking = true;
        let asking = self
            .protocol
            .read(cx)
            .pair_with_phone_number(phone_number, cx);
        self._phone_task = Some(cx.spawn(async move |this, cx| {
            let result = asking.await;
            let _ = this.update(cx, |session, cx| {
                session.phone_asking = false;
                match result {
                    Ok(code) => {
                        // The PairingCode event carries the timeout;
                        // this only covers it arriving after the ask.
                        if session.phone_code.is_none() {
                            session.phone_code = Some((code, Duration::from_secs(180)));
                        }
                        session.phone_error = None;
                    }
                    Err(error) => {
                        // The PairingCodeError event says the same;
                        // keep whichever landed, never both.
                        if session.phone_error.is_none() {
                            session.phone_error = Some(error.to_string());
                        }
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Withdraws the standing pairing code, back to the QR code.
    pub fn cancel_phone_code(&mut self, cx: &mut Context<Self>) {
        self.phone_number = None;
        self.phone_code = None;
        self.phone_error = None;
        self.phone_asking = false;
        self._phone_task = None;
        let cancel = self.protocol.read(cx).cancel_phone_pairing(cx);
        cx.spawn(async move |_, _| {
            let _ = cancel.await;
        })
        .detach();
        cx.notify();
    }

    fn apply(&mut self, update: Update, cx: &mut Context<Self>) {
        self.state = match update {
            Update::Pairing(qr) => {
                tracing::info!("pairing QR code issued");
                SessionState::AwaitingPairing(qr)
            }
            Update::PairingExpired => {
                tracing::info!("pairing QR codes expired");
                SessionState::PairingExpired
            }
            Update::PhoneCode(code, timeout) => {
                if self.phone_number.is_none() {
                    // Back to QR already withdrew this ask; a late
                    // code must not reappear when the form reopens.
                    return;
                }
                tracing::info!("phone pairing code issued");
                self.phone_code = Some((code, timeout));
                self.phone_error = None;
                self.phone_asking = false;
                return;
            }
            Update::PhoneCodeRefresh(force_manual) => {
                tracing::info!(force_manual, "phone pairing code refresh asked");
                self.phone_code = None;
                self.phone_asking = false;
                if force_manual {
                    self.phone_error = Some("That code is finished. Ask for a new one.".to_owned());
                } else if let Some(phone_number) = self.phone_number.clone() {
                    // WhatsApp asked for the next code itself; mint
                    // it for the same number without another tap.
                    self.ask_phone_code(&phone_number, cx);
                }
                return;
            }
            Update::PhoneCodeError(error) => {
                if self.phone_number.is_none() {
                    return;
                }
                tracing::warn!(%error, "phone pairing code failed");
                self.phone_code = None;
                self.phone_error = Some(error);
                self.phone_asking = false;
                return;
            }
            Update::Paired => {
                tracing::info!("device linked");
                self.phone_number = None;
                self.phone_code = None;
                self.phone_error = None;
                self.phone_asking = false;
                SessionState::Paired
            }
            Update::Connected => {
                tracing::info!("session connected");
                self.was_connected = true;
                self._watchdog = None;
                SessionState::Connected
            }
            Update::Disconnected => {
                tracing::info!("session disconnected");
                match self.state {
                    // Pairing reconnects as part of the flow; only a dropped
                    // live connection is worth showing.
                    SessionState::Connected => {
                        self.start_watchdog(cx);
                        SessionState::Reconnecting
                    }
                    _ => return,
                }
            }
            Update::LoggedOut(detail) => {
                tracing::warn!(%detail, "device was unlinked by WhatsApp");
                natizap_ui::log_note(&format!("device was unlinked by WhatsApp {detail}"));
                self._watchdog = None;
                SessionState::LoggedOut
            }
            Update::Failed(error) => {
                tracing::error!(%error, "session failed");
                self._watchdog = None;
                SessionState::Failed(error)
            }
        };
    }
}

/// The digits WhatsApp wants for a typed phone number: country
/// code first, no plus sign, spaces or brackets, and a leading
/// `00` read as the plus it stands for. `None` when what was typed
/// cannot be a full international number.
fn phone_digits(typed: &str) -> Option<String> {
    let mut digits: String = typed.chars().filter(char::is_ascii_digit).collect();
    if let Some(rest) = digits.strip_prefix("00") {
        digits = rest.to_owned();
    }
    ((7..=15).contains(&digits.len()) && !digits.starts_with('0')).then_some(digits)
}

#[cfg(test)]
mod tests {
    use super::phone_digits;

    #[test]
    fn a_typed_number_becomes_country_code_and_digits() {
        assert_eq!(
            phone_digits("+260 97 123 4567").as_deref(),
            Some("260971234567")
        );
        assert_eq!(
            phone_digits("00260 (97) 123-4567").as_deref(),
            Some("260971234567")
        );
        assert_eq!(
            phone_digits("260971234567").as_deref(),
            Some("260971234567")
        );
    }

    #[test]
    fn a_number_without_its_country_code_is_refused() {
        assert_eq!(phone_digits("097 123 4567"), None);
        assert_eq!(phone_digits("12345"), None);
        assert_eq!(phone_digits(""), None);
        assert_eq!(phone_digits("+260 97 123 4567 8901 2"), None);
    }
}
