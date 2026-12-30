use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use gpui::{App, AppContext as _, Task};
use gpui_tokio::Tokio;
use whatsapp_rust::prelude::{Client, MessageBuilderExt as _, MessageExt as _, MessageField, wa};
use whatsapp_rust::wacore::iq::groups::ParticipantType;
use whatsapp_rust::wacore_binary::JidExt as _;
use whatsapp_rust::{Freshness, Jid, MessageId, MessageRef, PinDuration, SendOptions, SendRequest};

use crate::ChatId;
use crate::content::{Card, ContentKind, Extra, ScheduledCall};

/// The client of the current connection, while there is one.
#[derive(Clone, Default)]
pub(crate) struct Connection(Arc<Mutex<Option<Arc<Client>>>>);

impl std::fmt::Debug for Connection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Connection").finish_non_exhaustive()
    }
}

impl Connection {
    pub(crate) fn set(&self, client: Option<Arc<Client>>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = client;
    }

    pub(crate) fn is_set(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }

    pub(crate) fn client(&self) -> Result<Arc<Client>, ActionError> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or(ActionError::Offline)
    }

    /// Runs `action` with the client on Tokio.
    pub(crate) fn run<R, F>(
        &self,
        cx: &App,
        action: impl FnOnce(Arc<Client>) -> F,
    ) -> Task<Result<R, ActionError>>
    where
        F: Future<Output = Result<R, ActionError>> + Send + 'static,
        R: Send + 'static,
    {
        match self.client() {
            Ok(client) => on_tokio(cx, action(client)),
            Err(error) => Task::ready(Err(error)),
        }
    }
}

/// Runs `work` on Tokio, where the client's own work runs.
pub(crate) fn on_tokio<R, F>(cx: &App, work: F) -> Task<Result<R, ActionError>>
where
    F: Future<Output = Result<R, ActionError>> + Send + 'static,
    R: Send + 'static,
{
    let task = Tokio::spawn(cx, work);
    cx.background_spawn(async move { task.await.map_err(|_| ActionError::Interrupted)? })
}

/// This account's own addresses: its phone number and its LID.
pub(crate) fn own_addresses(client: &Client) -> Vec<ChatId> {
    [client.pn(), client.lid()]
        .into_iter()
        .flatten()
        .map(|jid| ChatId::new(&jid.to_string()))
        .collect()
}

/// Why an action on WhatsApp did not happen.
#[derive(Debug, Clone, thiserror::Error)]
pub enum ActionError {
    /// There is no connection to WhatsApp right now.
    #[error("not connected to WhatsApp")]
    Offline,
    /// The client stopped before the action finished.
    #[error("the connection closed before WhatsApp answered")]
    Interrupted,
    /// The chat address is not a valid JID.
    #[error("{} is not a valid WhatsApp address", .0.as_str())]
    InvalidAddress(ChatId),
    /// WhatsApp refused the action.
    #[error("WhatsApp refused: {0}")]
    Rejected(String),
    /// WhatsApp refused for being asked too often; asking again a little
    /// later works.
    #[error("WhatsApp is busy: asked too often")]
    Busy,
}

impl ActionError {
    /// What a refusal from the client means: [`ActionError::Busy`] for
    /// WhatsApp's rate limit, else [`ActionError::Rejected`].
    pub(crate) fn refused(error: &dyn std::fmt::Display) -> Self {
        let said = error.to_string();
        // The client reports the server's error code only in its message:
        // "received a server error response: code=429, text='rate-overlimit'".
        if said.contains("code=429") || said.contains("rate-overlimit") {
            Self::Busy
        } else {
            Self::Rejected(said)
        }
    }
}

/// A message this account just sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sent {
    /// WhatsApp's id for the message.
    pub id: String,
    /// The secret votes on a poll are sealed with; only polls have one.
    pub secret: Option<Vec<u8>>,
    /// One decisive line for `yayachats.log` about what was sent
    /// (fix394, scheduled-call invitations): the message layer
    /// notes it beside the accepted line, because `tracing`
    /// here goes to stderr and a Windows window has no console
    /// to keep it. `None` for ordinary sends.
    pub note: Option<String>,
}

/// An incoming message to acknowledge as read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unread {
    /// WhatsApp's id for the message.
    pub id: String,
    /// Who sent it; required in groups, where receipts go to each sender.
    pub sender: Option<ChatId>,
}

pub(crate) fn jid(chat: &ChatId) -> Result<Jid, ActionError> {
    chat.as_str()
        .parse()
        .map_err(|_| ActionError::InvalidAddress(chat.clone()))
}

/// A message history is counted back from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Anchor {
    /// The message's id.
    pub id: String,
    /// This account sent it.
    pub from_me: bool,
    /// When it was sent, in Unix seconds.
    pub sent_at: i64,
}

/// A message to quote when replying.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    /// WhatsApp's id of the quoted message.
    pub id: String,
    /// Who wrote it; `None` for this account's own messages.
    pub sender: Option<ChatId>,
    /// Its text, shown inside the reply on every device.
    pub text: String,
    /// It is a status update: the reply goes to its poster's chat, quoting
    /// it from their status.
    pub from_status: bool,
    /// The group the quoted message lives in, when replying
    /// privately to its author: the quote names that group
    /// as its chat while the reply goes to the author alone
    /// (fix347).
    pub quoted_chat: Option<ChatId>,
}

pub(crate) async fn send_text(
    client: Arc<Client>,
    to: Jid,
    text: String,
    reply: Option<Reply>,
    mentions: Vec<String>,
    mention_all: bool,
) -> Result<Sent, ActionError> {
    // A slow or refused send names itself in the log (group or
    // one-to-one, how long WhatsApp took to answer): a group send
    // that stalls in sender-key distribution otherwise looks the
    // same as one the screen was slow to show.
    let group = to.is_group();
    let started = std::time::Instant::now();
    let sent = send_quoted(&client, to, reply, |context| {
        let mut message = wa::Message::text(text.clone());
        let context = match context {
            Some(context) => Some(context),
            None => (!mentions.is_empty() || mention_all).then(wa::ContextInfo::default),
        };
        if let Some(mut context) = context {
            context.mentioned_jid = mentions.clone();
            // WhatsApp's `@all`: no JID names the whole group, this flag
            // does, and the text carries the `@all` itself.
            context.non_jid_mentions = mention_all.then_some(1);
            message.set_context_info(context);
        }
        message
    })
    .await;
    let took_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    if took_ms > 2_000 || sent.is_err() {
        tracing::warn!(
            group,
            took_ms,
            ok = sent.is_ok(),
            "text send answered slowly"
        );
    }
    Ok(Sent {
        id: sent?,
        secret: None,
        note: None,
    })
}

/// Sends shared contacts or a poll to `to`; buttons cannot be sent.
pub(crate) async fn send_extra(
    client: Arc<Client>,
    to: Jid,
    extra: Extra,
) -> Result<Sent, ActionError> {
    let rejected = |error: &dyn std::fmt::Display| ActionError::Rejected(error.to_string());
    let message = match extra {
        // Only WhatsApp's business platform may send these; people's
        // clients, this one included, only receive them.
        Extra::Buttons(_) => {
            return Err(ActionError::Rejected(
                "messages with buttons come only from businesses".into(),
            ));
        }
        // A computer has no reliable way to tell where it is, so natizap
        // only shows the places others share.
        Extra::Place(_) => {
            return Err(ActionError::Rejected(
                "YAYAChats does not share locations".into(),
            ));
        }
        // A call in a chat is natizap's record of it, not a message.
        Extra::Call(_) => {
            return Err(ActionError::Rejected(
                "a call is not a message to send".into(),
            ));
        }
        // An invitation to a group is the group's own, sent from the
        // phone (fix445); this app only receives one and offers Join.
        Extra::GroupInvite(_) => {
            return Err(ActionError::Rejected(
                "a group invitation is sent from the phone".into(),
            ));
        }
        Extra::Poll(poll) => {
            // How many answers one person may choose: all of them, or one.
            let selectable = if poll.multiple {
                u32::try_from(poll.options.len()).unwrap_or(u32::MAX)
            } else {
                1
            };
            let (sent, _, secret) = client
                .polls()
                .create(to, &poll.question, &poll.options, selectable)
                .await
                .map_err(|error| rejected(&error))?
                .into_parts();
            return Ok(Sent {
                id: sent.message_id.into_string(),
                secret: Some(secret.into_bytes().to_vec()),
                note: None,
            });
        }
        // A scheduled call (fix382): a call link to join by, made
        // here when the invitation does not carry one yet, inside
        // WhatsApp's event message with `isScheduleCall`, which is
        // what the phone shows as the invitation card and in its
        // Calls Upcoming list.
        Extra::ScheduledCall(call) => {
            // The invitation is the event message itself, never a
            // text carrying its title (fix389): a blank title or a
            // start already past is refused here, where the bubble
            // shows the failure, instead of going out as something
            // the phone can only show as plain words.
            if call.title.trim().is_empty() || call.start <= 0 {
                return Err(ActionError::Rejected(
                    "a scheduled call needs a title and a start time".into(),
                ));
            }
            // A link of the other kind (a voice link on a video
            // call, or the reverse) makes the phone drop the card's
            // Join and its Upcoming row, so only a link naming this
            // call's own kind is kept; anything else is replaced
            // with a fresh link of the right kind.
            let kept = call.join_link.clone().filter(|link| {
                let segment = if call.video { "/video/" } else { "/voice/" };
                link.contains("call.whatsapp.com") && link.contains(segment)
            });
            let link_owner = if kept.is_some() {
                "carried-on-card"
            } else {
                "fresh-this-send"
            };
            let join_link = match kept {
                Some(link) => link,
                None => {
                    use whatsapp_rust::wacore::types::group_call::CallLinkMedia;
                    let media = if call.video {
                        CallLinkMedia::Video
                    } else {
                        CallLinkMedia::Audio
                    };
                    match client.voip().create_call_link(media).await {
                        Ok(link) => link.url(),
                        Err(error) => {
                            // Decisive in the log (fix394): the
                            // invitation died at the join link,
                            // before any event went out. The
                            // bubble shows Not sent with Send
                            // again on the card itself.
                            tracing::warn!(
                                chat = %to,
                                stage = "rejected",
                                step = "create_call_link",
                                %error,
                                "scheduled-call invitation not sent"
                            );
                            return Err(rejected(&error));
                        }
                    }
                }
            };
            // fix424: remember what this invitation says, by
            // link, so the call-started message can carry the
            // same details instead of a bare link. In memory
            // only: an invitation made before a restart starts
            // with the plain started text again.
            crate::live_call::remember_invite(&join_link, &call);
            // fix416: approval guard armed BEFORE the
            // invitation goes out. It only ever turned on when
            // the organiser joined, so an invitee joining first
            // entered unguarded and was in the call without
            // permission when the organiser arrived (Boss live,
            // fix415). Arming joins the link low-level, toggles
            // approval, reads preview back; the result rides
            // the send log fields. A guard that would not arm
            // does not eat the invitation (fix394) -- it is
            // named guard_armed=false in the log instead.
            let guard = if call.approval_required {
                Some(crate::live_call::arm_approval_guard(&client, &join_link, call.video).await)
            } else {
                None
            };
            // The exact shape and fields going out, for the
            // one log line Boss sends back after the next
            // build (fix394, shape named fix402): a group
            // event message with its message secret, or a
            // direct event invite with its context info.
            let mut fields = format!(
                "scheduled_event shape={} context_info={} message_context_info={} \
                 is_schedule_call=true join_link_kind={} join_link_owner={link_owner} \
                 start={} end={} extra_guests_allowed=false \
                 description_present={} name_len={}",
                if to.is_group() {
                    "event_message"
                } else {
                    "event_invite_message"
                },
                if to.is_group() { "absent" } else { "present" },
                "secret",
                if call.video { "video" } else { "voice" },
                call.start,
                call.end
                    .filter(|end| *end > call.start)
                    .map_or_else(|| "none".to_owned(), |end| end.to_string()),
                call.description.is_some(),
                call.title.chars().count(),
            );
            if let Some(guard) = &guard {
                fields.push_str(&format!(
                    " approval_required=true guard_armed={} guard_admin={} \
                     guard_toggle_ok={} guard_preview_enabled={} guard_waiting_users={}",
                    guard.preview_enabled,
                    guard.admin,
                    guard.toggle_ok,
                    guard.preview_enabled,
                    guard.waiting_users,
                ));
            }
            // A group invitation goes through `send_stanza`
            // (fix399), the recovery every group text uses.
            // The event is built by hand with the per-message
            // secret WA Web requires, and only an explicit
            // group 400 is resent, so no duplicate.
            if to.is_group() {
                let mut secret = vec![0u8; 32];
                getrandom::fill(&mut secret)
                    .map_err(|error| ActionError::Rejected(format!("event secret: {error}")))?;
                let message = scheduled_event_message(&call, &join_link, &secret);
                let id = send_stanza(&client, to.clone(), || message.clone())
                    .await
                    .map_err(|error| {
                        ActionError::Rejected(format!("group event: {error} [{fields}]"))
                    })?;
                return Ok(Sent {
                    id,
                    secret: Some(secret),
                    note: Some(fields),
                });
            }
            // A direct invitation goes as the phone's own
            // invitation shape (fix402): `eventInviteMessage`
            // with the call link and ACTIVE status, through
            // the ordinary send stanza every text uses. But
            // fix402's invite named an invented hash as its
            // event id and carried no message secret, and the
            // invited phone showed null (Boss, fix404 build):
            // an event invite references an existing event --
            // its event id is that event message's id -- and
            // the event creation carries the per-message
            // secret WA Web requires. So first create the
            // event itself in this account's own chat, as the
            // organiser's phone holds it, then send the invite
            // naming that event, with the same secret under
            // message_context_info (fix405). Groups keep the
            // event message above, their RSVP shape.
            let own = client
                .pn()
                .map(|jid| jid.to_non_ad())
                .ok_or_else(|| ActionError::Rejected("event invite: own address unknown".into()))?;
            let mut params = whatsapp_rust::EventCreationParams::builder()
                .name(call.title.clone())
                .build();
            params.description = call.description.clone();
            params.start_time = Some(call.start);
            params.end_time = call.end.filter(|end| *end > call.start);
            params.join_link = Some(join_link.clone());
            params.is_scheduled_call = Some(true);
            params.extra_guests_allowed = Some(false);
            let created = client.events().create(own, params).await.map_err(|error| {
                ActionError::Rejected(format!("event create: {error} [{fields}]"))
            })?;
            let (event_sent, _, secret) = created.into_parts();
            let created_id = event_sent.message_id.into_string();
            // The phone's event id is a 16-digit numeric server
            // id (fix407, Boss's fresh inbound log:
            // event_id_len=16, broadcast), not the 22-char
            // message id of an event created in the organiser's
            // own chat, which the invited phone could not
            // resolve and dropped. Name a numeric id of the
            // phone's shape, derived from the creation secret
            // so resends of one invitation agree.
            let event_id = numeric_event_id(secret.as_bytes());
            let fields = format!(
                "{fields} event_id_source=numeric16 event_id_len={}                  created_event_id_len={} participants=1 organiser=self                  is_canceled=none last_updated=true caption={}                  context_stanza=absent context_participant=absent                  context_remote=absent forwarding=none                  announcement=text-same-path",
                event_id.len(),
                created_id.len(),
                call.description
                    .as_deref()
                    .is_some_and(|text| !text.is_empty()),
            );
            let message = scheduled_invite_message(&call, &join_link, &event_id, secret.as_bytes());
            let id = send_stanza(&client, to.clone(), || message.clone())
                .await
                .map_err(|error| {
                    ActionError::Rejected(format!("event invite: {error} [{fields}]"))
                })?;
            // The same delivery that reaches the other end when
            // Join is pressed (fix407, Boss's insight): the
            // meeting-started message is an ordinary text
            // through send_text, same addressing and device
            // fanout, and it arrives -- while the event invite
            // alone, accepted by the server, showed nothing on
            // the invited phone. So the invitation itself also
            // goes that way at create/forward time, before any
            // Join: title and join link as a text the phone
            // certainly shows, beside the native invite above.
            let organiser = organiser_line(&client);
            let announcement = scheduled_invite_text(&call, &join_link, organiser.as_deref());
            send_text(
                client.clone(),
                to.clone(),
                announcement,
                None,
                Vec::new(),
                false,
            )
            .await
            .map_err(|error| {
                ActionError::Rejected(format!("event invite announcement: {error} [{fields}]"))
            })?;
            return Ok(Sent {
                id,
                secret: Some(secret.into_bytes().to_vec()),
                note: Some(fields),
            });
        }
        Extra::Cards(cards) => {
            let contact = |card: &Card| {
                let mut contact = wa::message::ContactMessage::default();
                contact.display_name = Some(card.name.clone());
                contact.vcard = Some(vcard(card));
                contact
            };
            let mut message = wa::Message::default();
            match cards.as_slice() {
                [card] => message.contact_message = MessageField::some(contact(card)),
                cards => {
                    let mut array = wa::message::ContactsArrayMessage::default();
                    array.display_name = Some(format!("{} contacts", cards.len()));
                    array.contacts = cards.iter().map(contact).collect();
                    message.contacts_array_message = MessageField::some(array);
                }
            }
            message
        }
    };
    let id = send_stanza(&client, to, || message.clone()).await?;
    Ok(Sent {
        id,
        secret: None,
        note: None,
    })
}

/// The invitation a direct scheduled call goes out as
/// (fix402): WhatsApp's `eventInviteMessage`, the shape a
/// phone-made invitation arrives in -- title, start and end,
/// the call link, ACTIVE status and the update stamp, under
/// the created event's own message id as its event id -- an
/// invented id references no event and the invited phone
/// shows null (fix405) -- and the creation's message secret
/// under `message_context_info`. The description rides as
/// the caption, where the phone puts the sender's words.
fn scheduled_invite_message(
    call: &ScheduledCall,
    join_link: &str,
    event_id: &str,
    secret: &[u8],
) -> wa::Message {
    let mut invite = wa::message::EventInviteMessage::default();
    invite.context_info = MessageField::some(wa::ContextInfo::default());
    invite.event_id = Some(event_id.to_owned());
    invite.event_title = Some(call.title.clone());
    invite.start_time = Some(call.start);
    invite.caption = call.description.clone().filter(|text| !text.is_empty());
    // Absent, as the phone sends it (fix407): inbound
    // is_canceled=None, caption=false on a plain invitation.
    invite.is_canceled = None;
    invite.end_time = call.end.filter(|end| *end > call.start);
    invite.call_link = Some(join_link.to_owned());
    invite.last_updated_ts_usec = Some(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(call.start.saturating_mul(1_000_000), |since| {
                i64::try_from(since.as_micros()).unwrap_or(i64::MAX)
            }),
    );
    invite.status = Some(wa::message::event_invite_message::EventStatus::ACTIVE);
    let mut message = wa::Message::default();
    message.event_invite_message = MessageField::some(invite);
    let mut context = wa::MessageContextInfo::default();
    context.message_secret = Some(secret.to_vec());
    message.message_context_info = MessageField::some(context);
    message
}

/// A 16-digit numeric event id of the phone's shape (fix407),
/// derived from the creation secret: same invitation, same id,
/// on every resend.
fn numeric_event_id(secret: &[u8]) -> String {
    let mut bytes = [0u8; 8];
    let take = secret.len().min(8);
    bytes[..take].copy_from_slice(&secret[..take]);
    let value = u64::from_le_bytes(bytes) % 9_000_000_000_000_000 + 1_000_000_000_000_000;
    value.to_string()
}

/// The invitation as the text that certainly arrives (fix407):
/// the Join-started message's own mechanism, sent at
/// create/forward time instead of only when Join is pressed.
/// It carries the whole card (fix424) -- title, when, video or
/// voice, approval, organiser, description -- because on the
/// invited phone this text is what shows: the native invite
/// beside it rendered nothing there, so a title and a link left
/// the invitee not knowing when, how long, or that approval is
/// needed (Boss screenshots, Dec 29).
fn scheduled_invite_text(call: &ScheduledCall, join_link: &str, organiser: Option<&str>) -> String {
    let title = if call.title.trim().is_empty() {
        "Scheduled call"
    } else {
        call.title.trim()
    };
    let mut text = format!("\u{1f4de} Scheduled call invitation: {title}");
    for line in scheduled_detail_lines(call, organiser) {
        text.push('\n');
        text.push_str(&line);
    }
    text.push_str(&format!("\nJoin here: {join_link}"));
    text
}

/// The card's detail lines as plain text (fix424), shared by
/// the invitation text and the call-started text so the other
/// side reads the same details either way: when (with how
/// long), WhatsApp video/voice call, approval when it is
/// needed, the organiser when known, and the description.
/// Local time, as the organiser's card shows it.
pub(crate) fn scheduled_detail_lines(call: &ScheduledCall, organiser: Option<&str>) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(when) = scheduled_when_text(call) {
        lines.push(format!("\u{1f5d3} {when}"));
    }
    lines.push(
        if call.video {
            "\u{1f3a5} WhatsApp video call"
        } else {
            "\u{1f4de} WhatsApp voice call"
        }
        .to_owned(),
    );
    if call.approval_required {
        lines.push("\u{1f512} Need approval to join".to_owned());
    }
    if let Some(organiser) = organiser.filter(|name| !name.trim().is_empty()) {
        lines.push(format!("\u{1f464} Organiser: {}", organiser.trim()));
    }
    if let Some(description) = call
        .description
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
    {
        lines.push(format!("\u{1f4dd} {description}"));
    }
    lines
}

/// When a scheduled call is, as its card writes it (fix424):
/// "Today, Dec 29 \u{b7} 11:15 - 11:45 PM (30 min)", tomorrow and
/// other days named the same way. `None` with no start to name.
fn scheduled_when_text(call: &ScheduledCall) -> Option<String> {
    use chrono::TimeZone as _;
    if call.start <= 0 {
        return None;
    }
    let start = chrono::Local.timestamp_opt(call.start, 0).single()?;
    let today = chrono::Local::now().date_naive();
    let day = if start.date_naive() == today {
        format!("Today, {}", start.format("%b %-d"))
    } else if start.date_naive() == today + chrono::Duration::days(1) {
        format!("Tomorrow, {}", start.format("%b %-d"))
    } else {
        start.format("%a, %b %-d").to_string()
    };
    let end = call
        .end
        .filter(|end| *end > call.start)
        .and_then(|end| chrono::Local.timestamp_opt(end, 0).single());
    Some(match end {
        Some(end) if end.date_naive() == start.date_naive() => format!(
            "{day} \u{b7} {} - {} ({})",
            start.format("%-I:%M"),
            end.format("%-I:%M %p"),
            duration_text(end.timestamp() - call.start),
        ),
        Some(end) => format!(
            "{day} \u{b7} {} - {} ({})",
            start.format("%-I:%M %p"),
            end.format("%b %-d, %-I:%M %p"),
            duration_text(end.timestamp() - call.start),
        ),
        None => format!("{day} \u{b7} {}", start.format("%-I:%M %p")),
    })
}

/// How long a scheduled call runs, short (fix424): "30 min",
/// "1 h", "1 h 30 min".
fn duration_text(seconds: i64) -> String {
    let minutes = (seconds / 60).max(1);
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

/// Who organised a scheduled call, for its invitation text
/// (fix424): this account's name and number, either alone, or
/// nothing when neither is known yet.
fn organiser_line(client: &Client) -> Option<String> {
    let name = Some(client.push_name()).filter(|name| !name.trim().is_empty());
    let number = client.pn().map(|jid| {
        jid.to_non_ad()
            .to_string()
            .split('@')
            .next()
            .unwrap_or_default()
            .to_owned()
    });
    match (name, number) {
        (Some(name), Some(number)) if !number.is_empty() => {
            Some(format!("{} (+{number})", name.trim()))
        }
        (Some(name), _) => Some(name.trim().to_owned()),
        (None, Some(number)) if !number.is_empty() => Some(format!("+{number}")),
        _ => None,
    }
}

/// The event message a group scheduled call goes out as
/// (fix399): the group event fields, plus
/// the 32-byte message secret under `message_context_info`.
fn scheduled_event_message(call: &ScheduledCall, join_link: &str, secret: &[u8]) -> wa::Message {
    let mut event = wa::message::EventMessage::default();
    event.name = Some(call.title.clone());
    event.description = call.description.clone();
    event.join_link = Some(join_link.to_owned());
    event.start_time = Some(call.start);
    event.end_time = call.end.filter(|end| *end > call.start);
    event.extra_guests_allowed = Some(false);
    event.is_schedule_call = Some(true);
    let mut message = wa::Message::default();
    message.event_message = MessageField::some(event);
    let mut context = wa::MessageContextInfo::default();
    context.message_secret = Some(secret.to_vec());
    message.message_context_info = MessageField::some(context);
    message
}

/// The vCard WhatsApp sends for a contact: its name and number, with the
/// `waid` that makes the number open a chat.
fn vcard(card: &Card) -> String {
    let name = card.name.replace(['\n', '\r', ';'], " ");
    let phone = card.phone.as_deref().map_or_else(String::new, |digits| {
        format!("TEL;type=CELL;waid={digits}:+{digits}\n")
    });
    format!("BEGIN:VCARD\nVERSION:3.0\nN:;{name};;;\nFN:{name}\n{phone}END:VCARD")
}

/// Deletes a message for everyone in the chat: this account's own, or
/// another member's where this account is a group admin (fix353b). The
/// library picks the revoke scope from the reference, and the server is
/// what enforces admin rights.
pub(crate) async fn delete_for_everyone(
    client: Arc<Client>,
    chat: Jid,
    message_id: String,
    sender: Option<Jid>,
    from_me: bool,
) -> Result<(), ActionError> {
    let target = message_ref(&chat, &message_id, sender.as_ref(), from_me)?;
    client
        .revoke_message(&target)
        .await
        .map(drop)
        .map_err(|error| ActionError::Rejected(error.to_string()))
}

/// The client's handle on a message: its chat, id and author.
pub(crate) fn message_ref<'a>(
    chat: &'a Jid,
    message_id: &str,
    sender: Option<&'a Jid>,
    from_me: bool,
) -> Result<MessageRef<'a>, ActionError> {
    MessageId::new(message_id)
        .and_then(|id| MessageRef::new(chat, id, sender, from_me))
        .map_err(|error| ActionError::Rejected(error.to_string()))
}

/// Deletes a message from this account's devices only. `sender` wrote it,
/// in groups; `None` for this account's own and in one-to-one chats.
/// `from_me` says this account wrote it.
pub(crate) async fn delete_for_me(
    client: Arc<Client>,
    chat: Jid,
    message_id: String,
    sender: Option<Jid>,
    from_me: bool,
) -> Result<(), ActionError> {
    let target = message_ref(&chat, &message_id, sender.as_ref(), from_me)?;
    client
        .chat_actions()
        .delete_message_for_me(&target, true, None)
        .await
        .map_err(|error| ActionError::Rejected(error.to_string()))
}

/// Stars or unstars a message on all of this account's devices. `sender`
/// wrote it, in groups; `None` for this account's own and in one-to-one
/// chats.
pub(crate) async fn star(
    client: Arc<Client>,
    chat: Jid,
    message_id: String,
    sender: Option<Jid>,
    from_me: bool,
    starred: bool,
) -> Result<(), ActionError> {
    let target = message_ref(&chat, &message_id, sender.as_ref(), from_me)?;
    let actions = client.chat_actions();
    let result = if starred {
        actions.star_message(&target).await
    } else {
        actions.unstar_message(&target).await
    };
    result.map_err(|error| ActionError::Rejected(error.to_string()))
}

/// How long new messages last before they disappear, as WhatsApp offers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Disappearing {
    /// 24 hours.
    Day,
    /// 7 days.
    Week,
    /// 90 days.
    Quarter,
}

impl Disappearing {
    /// Every choice, shortest first.
    pub const ALL: [Self; 3] = [Self::Day, Self::Week, Self::Quarter];

    /// The timer in seconds, as WhatsApp stores it.
    #[must_use]
    pub fn seconds(self) -> u32 {
        match self {
            Self::Day => 86_400,
            Self::Week => 7 * 86_400,
            Self::Quarter => 90 * 86_400,
        }
    }

    /// The choice a stored timer stands for, if any.
    #[must_use]
    pub fn from_seconds(seconds: u32) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|choice| choice.seconds() == seconds)
    }

    /// How the choice reads.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Day => "24 hours",
            Self::Week => "7 days",
            Self::Quarter => "90 days",
        }
    }
}

/// How long a chat stays muted, as the user chose it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MuteFor {
    /// Until unmuted by hand.
    Forever,
    /// Until this Unix time, in seconds.
    Until(i64),
}

/// Mutes `chat` for as long as `mute` says, or unmutes it with
/// `None`, on all of this account's devices.
pub(crate) async fn mute(
    client: Arc<Client>,
    chat: Jid,
    mute: Option<MuteFor>,
) -> Result<(), ActionError> {
    let actions = client.chat_actions();
    let result = match mute {
        Some(MuteFor::Forever) => actions.mute_chat(&chat).await,
        // WhatsApp's app-state stamp is in milliseconds.
        Some(MuteFor::Until(until)) => {
            actions
                .mute_chat_until(&chat, until.saturating_mul(1000))
                .await
        }
        None => actions.unmute_chat(&chat).await,
    };
    result.map_err(|error| ActionError::Rejected(error.to_string()))
}

/// Makes new messages in `chat` disappear after `timer`, or stops it.
pub(crate) async fn set_disappearing(
    client: Arc<Client>,
    chat: Jid,
    timer: Option<Disappearing>,
) -> Result<(), ActionError> {
    let seconds = timer.map_or(0, Disappearing::seconds);
    let rejected = |error: &dyn std::fmt::Display| ActionError::Rejected(error.to_string());
    // Groups keep their timer on the server; one-to-one chats announce it
    // in a message.
    if chat.to_string().ends_with("@g.us") {
        client
            .groups()
            .set_ephemeral(chat, seconds)
            .await
            .map_err(|error| rejected(&error))
    } else {
        client
            .set_chat_disappearing_timer(chat, seconds)
            .await
            .map(|_| ())
            .map_err(|error| rejected(&error))
    }
}

/// How long a pinned message stays pinned, as WhatsApp offers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinFor {
    /// 24 hours.
    Day,
    /// 7 days.
    Week,
    /// 30 days.
    Month,
}

impl PinFor {
    /// Every choice, shortest first, as the pin question lists them.
    pub const ALL: [Self; 3] = [Self::Day, Self::Week, Self::Month];

    /// How the choice reads.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Day => "24 hours",
            Self::Week => "7 days",
            Self::Month => "30 days",
        }
    }

    /// The length in seconds.
    #[must_use]
    pub fn seconds(self) -> i64 {
        match self {
            Self::Day => 86_400,
            Self::Week => 7 * 86_400,
            Self::Month => 30 * 86_400,
        }
    }
}

/// Pins a message for everyone in the chat for `pin`, or unpins it when
/// `pin` is `None`. `sender` wrote it, in groups; `None` for this account's
/// own and in one-to-one chats.
pub(crate) async fn pin(
    client: Arc<Client>,
    chat: Jid,
    message_id: String,
    sender: Option<Jid>,
    from_me: bool,
    pin: Option<PinFor>,
) -> Result<(), ActionError> {
    let mut key = wa::MessageKey::default();
    key.remote_jid = Some(chat.to_string());
    key.from_me = Some(from_me);
    key.id = Some(message_id);
    key.participant = sender.map(|sender| sender.to_string());
    let result = match pin {
        Some(pin) => {
            let duration = match pin {
                PinFor::Day => PinDuration::Hours24,
                PinFor::Week => PinDuration::Days7,
                PinFor::Month => PinDuration::Days30,
            };
            client.pin_message_raw(chat, key, duration).await
        }
        None => client.unpin_message_raw(chat, key).await,
    };
    result
        .map(drop)
        .map_err(|error| ActionError::Rejected(error.to_string()))
}

/// The quoted author as WhatsApp accepts it in a context: a person,
/// without a device suffix. A group, broadcast, channel or bot
/// address is never an author — it reached here when a group
/// message's sender was unknown and the chat itself was put in its
/// place — and quoting it drew a server 400 bad-request, the whole
/// reply refused. Unknown stays unknown instead. This account's
/// own address likewise goes bare: `client.pn()` carries the device
/// suffix other paths strip with `to_non_ad`, and a participant
/// naming a device is not the author WhatsApp recorded.
fn quoted_participant(
    sender: Option<&ChatId>,
    own: Option<Jid>,
) -> Result<Option<String>, ActionError> {
    let participant = match sender {
        Some(sender) => Some(jid(sender)?),
        None => own,
    };
    Ok(participant
        .map(|jid| jid.to_non_ad().to_string())
        .filter(|address| {
            !address.ends_with("@g.us")
                && !address.ends_with("@broadcast")
                && !address.ends_with("@newsletter")
                && !address.ends_with("@bot")
        }))
}

/// Whether `id` can be quoted: a message WhatsApp has. A local id
/// (still sending, or failed) names nothing on the server, and
/// quoting it drew the same 400 as a bad participant.
fn quotable(id: &str) -> bool {
    !id.is_empty() && !id.starts_with("local-")
}

/// What makes a message a reply to `reply`, with the participant
/// and remote chat as given: `None` participant keeps the quoted
/// author as written, `Some` replaces it (the fallback below).
fn reply_context_as(
    client: &Client,
    reply: Reply,
    participant: Option<Option<String>>,
    remote: Option<String>,
) -> Result<wa::ContextInfo, ActionError> {
    let mut context = wa::ContextInfo::default();
    if !quotable(&reply.id) {
        // Nothing on the server to quote: the message goes plain
        // rather than refused whole for its quote.
        tracing::warn!("reply quote dropped: quoted message has no WhatsApp id yet");
        return Ok(context);
    }
    context.stanza_id = Some(reply.id);
    context.participant = match participant {
        Some(participant) => participant,
        None => quoted_participant(reply.sender.as_ref(), client.pn())?,
    };
    context.quoted_message = MessageField::some(wa::Message::text(reply.text));
    // A status is quoted from the status chat, not the reply's own.
    context.remote_jid = if reply.from_status {
        Some(Jid::status_broadcast().to_string())
    } else {
        remote.or_else(|| {
            reply
                .quoted_chat
                .as_ref()
                .map(|chat| chat.as_str().to_owned())
        })
    };
    Ok(context)
}

/// What makes a message a reply to `reply`.
pub(crate) fn reply_context(client: &Client, reply: Reply) -> Result<wa::ContextInfo, ActionError> {
    reply_context_as(client, reply, None, None)
}

/// Whether WhatsApp's refusal is its explicit 400 bad-request: the
/// stanza was rejected whole, nothing was delivered, so sending
/// again in another shape cannot duplicate the message. Any other
/// failure may have landed and is never retried here.
fn bad_request(error: &dyn std::fmt::Display) -> bool {
    let said = error.to_string();
    said.contains("code=400") || said.contains("bad-request")
}

/// The quoted author under their other address — LID for phone
/// number, phone number for LID — when the pairing is known. A
/// group that goes by LID records its authors by LID; quoting the
/// phone-number form (or the reverse) is refused 400 in some
/// groups while the same reply lands in others, which is the
/// some-groups-only shape Boss saw.
async fn other_participant(client: &Client, participant: &str) -> Option<String> {
    let bare = participant.parse::<Jid>().ok()?.to_non_ad();
    let own = [client.pn(), client.lid()]
        .into_iter()
        .flatten()
        .map(|jid| jid.to_non_ad())
        .collect::<Vec<_>>();
    if own.contains(&bare) {
        return own
            .into_iter()
            .find(|address| *address != bare)
            .map(|address| address.to_string());
    }
    let mapping = client.get_lid_pn_entry(&bare).await.ok()??;
    let other = if bare.to_string().ends_with("@lid") {
        Jid::pn(&*mapping.phone_number)
    } else {
        Jid::lid(&*mapping.lid)
    };
    Some(other.to_non_ad().to_string())
}

/// Sends one stanza, answering an explicit group 400 with one
/// resend built from fresh group metadata and fresh device lists.
///
/// A plain group text (no reply, no mentions) was still refused
/// 400 in some groups while landing in others (Boss, build
/// 4d2fc231): the stanza itself is built by the client from its
/// cached group routing — participants, their LID/PN addressing
/// mode and their devices, for sender-key distribution. A stale
/// snapshot (members or addressing changed since it was cached,
/// fix215's prewarm reads the same cache) names participants
/// WhatsApp no longer accepts for that group, and the whole
/// stanza is rejected. `Freshness::Refresh` re-queries the group
/// and the devices and replaces the snapshot before rebuilding,
/// which is the shape WhatsApp accepts. Only an explicit 400 is
/// retried — rejected whole, nothing delivered, so the resend
/// cannot duplicate — and only for groups; any other failure may
/// have landed and is returned as it stands.
pub(crate) async fn send_stanza(
    client: &Client,
    to: Jid,
    mut build: impl FnMut() -> wa::Message,
) -> Result<String, ActionError> {
    // A stored group id can carry a device/agent suffix other
    // paths strip; the stanza's `to` goes bare.
    let to = if to.is_group() { to.to_non_ad() } else { to };
    let first = client.send_message(to.clone(), build()).await;
    let error = match first {
        Ok(sent) => return Ok(sent.message_id.into_string()),
        Err(error) => error,
    };
    if !to.is_group() || !bad_request(&error) {
        return Err(ActionError::Rejected(format!("send stanza: {error}")));
    }
    // Name the cached shape that was refused, so a shared log
    // shows the addressing mode and participant count behind a
    // 400 that survives the refresh too. No addresses, no text.
    let cached = match client.groups().routing_info(&to).await {
        Ok(routing) => {
            tracing::warn!(
                participants = routing.participants.len(),
                addressing_mode = ?routing.addressing_mode,
                "group stanza refused 400; resending with fresh group metadata and devices"
            );
            format!(
                "cached_participants={} cached_addressing_mode={:?}",
                routing.participants.len(),
                routing.addressing_mode,
            )
        }
        Err(_) => "cached_participants=unknown cached_addressing_mode=unknown".to_owned(),
    };
    let fresh = || {
        SendOptions::default()
            .with_group_metadata_freshness(Freshness::Refresh)
            .with_device_freshness(Freshness::Refresh)
    };
    let resent = client
        .send(SendRequest::new(&to, build()).with_options(fresh()))
        .await;
    let error = match resent {
        Ok(sent) => return Ok(sent.message_id.into_string()),
        Err(error) => error,
    };
    if !bad_request(&error) {
        // The fresh resend can fail before any stanza is built
        // (its own metadata/device refresh refused); that error
        // is not a 400, but it is still the evidence, so name
        // it with the audit instead of returning it bare.
        let audit = match client.groups().fetch_metadata(&to).await {
            Ok(metadata) => format!(
                "group audit: {cached} addressing_mode={:?} participants={} \
                 announcement={} suspended={} \
                 missing_identification={} server_id_differs={}",
                metadata.addressing_mode,
                metadata.participants.len(),
                metadata.is_announcement,
                metadata.is_suspended,
                metadata.has_missing_participant_identification,
                metadata.id.to_non_ad() != to.to_non_ad(),
            ),
            Err(fetch_error) => {
                format!("group audit: metadata fetch failed: {fetch_error}")
            }
        };
        return Err(ActionError::Rejected(format!(
            "send stanza (fresh group metadata): {error}; {audit}"
        )));
    }
    // Still 400 with fresh routing/devices (Boss, build
    // c6afd50): ask the server for the group itself and read
    // what it says — addressing mode, who is in it and under
    // which address, whether only admins may write, whether
    // it is suspended, and the group id the server itself
    // names. Some of those are not stanza faults at all and
    // no resend shape lands; those answer plainly instead of
    // another silent Not sent. The rest get one last shape:
    // the server's own group id (a stored legacy/new-form id
    // can differ from it), fresh again. Every attempt here
    // follows an explicit 400 — rejected whole, nothing
    // delivered — so none of them can duplicate.
    let metadata = match client.groups().fetch_metadata(&to).await {
        Ok(metadata) => metadata,
        Err(fetch) => {
            // The resend's 400 hid this: with no group there is nothing to
            // refresh, so name the real failure. The group and the error
            // only — no addresses, no text.
            tracing::warn!(
                group = ?to,
                error = ?fetch,
                "group metadata fetch failed after a 400: the resend could not be refreshed"
            );
            return Err(ActionError::Rejected(format!(
                "send stanza (fresh group metadata): {error}"
            )));
        }
    };
    let own: Vec<String> = [client.pn(), client.lid()]
        .into_iter()
        .flatten()
        .map(|jid| jid.to_non_ad().to_string())
        .collect();
    let mine = metadata.participants.iter().find(|participant| {
        [
            Some(&participant.jid),
            participant.phone_number.as_ref(),
            participant.lid.as_ref(),
        ]
        .into_iter()
        .flatten()
        .any(|jid| own.contains(&jid.to_non_ad().to_string()))
    });
    let lid_participants = metadata
        .participants
        .iter()
        .filter(|participant| participant.jid.to_string().ends_with("@lid"))
        .count();
    tracing::warn!(
        addressing_mode = ?metadata.addressing_mode,
        participants = metadata.participants.len(),
        lid_participants,
        own_present = mine.is_some(),
        own_admin = mine.is_some_and(|participant| matches!(
            participant.participant_type,
            ParticipantType::Admin | ParticipantType::SuperAdmin
        )),
        announcement = metadata.is_announcement,
        suspended = metadata.is_suspended,
        missing_identification = metadata.has_missing_participant_identification,
        server_id_differs = metadata.id.to_non_ad() != to.to_non_ad(),
        legacy_id = metadata.id.to_string().contains('-'),
        "group stanza still refused 400 with fresh metadata; server group audit"
    );
    if metadata.is_suspended {
        return Err(ActionError::Rejected(
            "send stanza: WhatsApp has suspended this group".to_owned(),
        ));
    }
    if mine.is_none() {
        return Err(ActionError::Rejected(
            "send stanza: this account is not a participant of this group".to_owned(),
        ));
    }
    if metadata.is_announcement
        && !mine.is_some_and(|participant| {
            matches!(
                participant.participant_type,
                ParticipantType::Admin | ParticipantType::SuperAdmin
            )
        })
    {
        return Err(ActionError::Rejected(
            "send stanza: only admins can send messages in this group".to_owned(),
        ));
    }
    let server_id = metadata.id.to_non_ad();
    if server_id == to.to_non_ad() {
        return Err(ActionError::Rejected(format!(
            "send stanza (fresh group metadata): {error}"
        )));
    }
    tracing::warn!("group stanza refused 400; resending to the server-named group id");
    client
        .send(SendRequest::new(&server_id, build()).with_options(fresh()))
        .await
        .map(|sent| sent.message_id.into_string())
        .map_err(|error| ActionError::Rejected(format!("send stanza (server group id): {error}")))
}

/// Sends the message `build` makes for each context, quoting
/// `reply` when there is one. WhatsApp refusing the quote with an
/// explicit 400 is answered in other shapes before giving up: the
/// author under their other address, the group named as the
/// quote's chat, and last the message plain with its mentions kept
/// — a reply that lands unquoted over one refused whole. Only a
/// 400 is retried, so nothing here can send twice.
pub(crate) async fn send_quoted(
    client: &Arc<Client>,
    to: Jid,
    reply: Option<Reply>,
    mut build: impl FnMut(Option<wa::ContextInfo>) -> wa::Message,
) -> Result<String, ActionError> {
    let Some(reply) = reply else {
        return send_stanza(client, to, || build(None)).await;
    };
    let context = reply_context(client, reply.clone())
        .map_err(|error| ActionError::Rejected(format!("reply context: {error}")))?;
    if context.stanza_id.is_none() {
        // Unquotable (no WhatsApp id yet): plain from the start.
        return send_stanza(client, to, || build(None)).await;
    }
    let mut attempts: Vec<(&str, Option<wa::ContextInfo>)> = Vec::new();
    if let Some(participant) = &context.participant
        && let Some(other) = other_participant(client, participant).await
        && other != *participant
    {
        attempts.push((
            "author under other address",
            Some(reply_context_as(
                client,
                reply.clone(),
                Some(Some(other)),
                None,
            )?),
        ));
    }
    if to.is_group() && !reply.from_status && reply.quoted_chat.is_none() {
        attempts.push((
            "group named as quote chat",
            Some(reply_context_as(
                client,
                reply.clone(),
                None,
                Some(to.to_string()),
            )?),
        ));
    }
    // Plain last: mentions are the caller's, added in `build`.
    attempts.push(("without the quote", None));
    let mut result = send_stanza(client, to.clone(), || build(Some(context.clone()))).await;
    for (shape, context) in attempts {
        match &result {
            Ok(_) => break,
            Err(ActionError::Rejected(said)) if bad_request(said) => {
                tracing::warn!(
                    shape,
                    "WhatsApp refused the reply quote (400); sending again"
                );
                result = send_stanza(client, to.clone(), || build(context.clone())).await;
            }
            Err(_) => break,
        }
    }
    result
}

pub(crate) async fn react(
    client: Arc<Client>,
    chat: Jid,
    message_id: String,
    sender: Option<ChatId>,
    emoji: Option<String>,
) -> Result<(), ActionError> {
    let from_me = sender.is_none();
    // Only group messages name their author in the key.
    let participant = match &sender {
        Some(sender) if chat.to_string().ends_with("@g.us") => Some(jid(sender)?.to_string()),
        _ => None,
    };
    let mut key = wa::MessageKey::default();
    key.remote_jid = Some(chat.to_string());
    key.from_me = Some(from_me);
    key.id = Some(message_id);
    key.participant = participant;
    let mut reaction_message = wa::message::ReactionMessage::default();
    reaction_message.key = MessageField::some(key);
    // An empty reaction removes the previous one.
    reaction_message.text = Some(emoji.unwrap_or_default());
    reaction_message.sender_timestamp_ms = Some(now_ms());
    let mut reaction = wa::Message::default();
    reaction.reaction_message = MessageField::some(reaction_message);
    send_stanza(&client, chat, || reaction.clone()).await?;
    Ok(())
}

/// Now, in Unix milliseconds, as WhatsApp stamps actions.
pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}

pub(crate) async fn mark_read(
    client: Arc<Client>,
    chat: Jid,
    messages: Vec<Unread>,
) -> Result<(), ActionError> {
    // One receipt per sender: WhatsApp attributes each to whoever wrote the
    // messages it covers.
    let mut by_sender: BTreeMap<Option<ChatId>, Vec<String>> = BTreeMap::new();
    for message in messages {
        by_sender
            .entry(message.sender)
            .or_default()
            .push(message.id);
    }
    for (sender, ids) in by_sender {
        let sender = sender.as_ref().map(jid).transpose()?;
        let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
        client
            .mark_as_read(&chat, sender.as_ref(), &ids)
            .await
            .map_err(|error| ActionError::Rejected(error.to_string()))?;
    }
    Ok(())
}

/// Asks the account's phone for the content behind a placeholder
/// stub (a view-once message fanned out without its ciphertext).
/// Explicit, on the user's click only: the phone may answer with
/// nothing for view-once, and an unasked request would also surface
/// a spurious sync notice on the phone for every stub received.
pub(crate) async fn request_placeholder(
    client: Arc<Client>,
    chat: Jid,
    id: String,
    sender: Option<Jid>,
    sent_at: i64,
    kind: ContentKind,
) -> Result<(), ActionError> {
    use whatsapp_rust::types::message::{MessageInfo, MessageSource};
    use whatsapp_rust::wacore::types::wire_enums::EncMediaType;
    use whatsapp_rust::wacore_binary::JidExt as _;

    MessageId::new(&id).map_err(|error| ActionError::Rejected(error.to_string()))?;
    let is_group = chat.is_group();
    let info = MessageInfo {
        source: MessageSource {
            sender: sender.unwrap_or_else(|| chat.clone()),
            chat,
            is_from_me: false,
            is_group,
            ..MessageSource::default()
        },
        id: id.into(),
        timestamp: whatsapp_rust::time::from_secs_or_now(sent_at),
        media_type: Some(match kind {
            ContentKind::Video => EncMediaType::Video,
            ContentKind::VoiceMessage | ContentKind::Audio => EncMediaType::Ptt,
            _ => EncMediaType::Image,
        }),
        ..MessageInfo::default()
    };
    client
        .retry_pdo_placeholder_resend_request(&Arc::new(info))
        .await
        .map(|_| ())
        .map_err(|error| ActionError::Rejected(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_group_is_never_the_quoted_author() {
        // Unknown group sender fell back to the group address and
        // WhatsApp refused the whole reply 400 (fix271).
        let group = ChatId::new("120363000000000000@g.us");
        assert_eq!(quoted_participant(Some(&group), None).unwrap(), None);
        let person = ChatId::new("5511999:3@s.whatsapp.net");
        assert_eq!(
            quoted_participant(Some(&person), None).unwrap().as_deref(),
            Some("5511999@s.whatsapp.net")
        );
        // This account's own address goes without its device.
        let own: Jid = "5511888:2@s.whatsapp.net".parse().unwrap();
        assert_eq!(
            quoted_participant(None, Some(own)).unwrap().as_deref(),
            Some("5511888@s.whatsapp.net")
        );
    }

    #[test]
    fn only_a_whatsapp_id_can_be_quoted_and_only_400_retries() {
        assert!(quotable("3EB0CCB8968B97EA7CB9CD"));
        assert!(!quotable("local-123-1"));
        assert!(!quotable(""));
        assert!(bad_request(
            &"received a server error response: code=400, text=bad-request"
        ));
        assert!(!bad_request(&"code=429, text=rate-overlimit"));
        assert!(!bad_request(&"connection closed"));
    }

    #[test]
    fn a_direct_scheduled_call_goes_as_an_event_invite() {
        // fix402: the phone's invitation shape, field by
        // field, so a refactor cannot quietly return to the
        // event-creation shape the invited phone dropped.
        let call = ScheduledCall {
            title: "Planning".into(),
            description: Some("agenda".into()),
            start: 1_800_000_000,
            end: Some(1_800_001_800),
            video: true,
            join_link: None,
            canceled: false,
            approval_required: false,
        };
        let message = scheduled_invite_message(
            &call,
            "https://call.whatsapp.com/video/abc",
            "3EB0EVENTID",
            &[7u8; 32],
        );
        let invite = message.event_invite_message.as_option().unwrap();
        assert!(invite.context_info.as_option().is_some());
        // fix405: the event id is the created event's message
        // id, never an invented hash.
        assert_eq!(invite.event_id.as_deref(), Some("3EB0EVENTID"));
        assert_eq!(invite.event_title.as_deref(), Some("Planning"));
        assert_eq!(invite.caption.as_deref(), Some("agenda"));
        assert_eq!(invite.start_time, Some(1_800_000_000));
        assert_eq!(invite.end_time, Some(1_800_001_800));
        assert_eq!(
            invite.call_link.as_deref(),
            Some("https://call.whatsapp.com/video/abc")
        );
        assert_eq!(invite.is_canceled, None);
        assert_eq!(
            invite.status,
            Some(wa::message::event_invite_message::EventStatus::ACTIVE)
        );
        assert!(invite.last_updated_ts_usec.is_some());
        assert!(message.event_message.as_option().is_none());
        // fix405: the creation secret rides along.
        assert_eq!(
            message
                .message_context_info
                .as_option()
                .and_then(|context| context.message_secret.as_deref()),
            Some(&[7u8; 32][..])
        );
    }

    #[test]
    fn a_numeric_event_id_has_the_phones_shape() {
        let id = numeric_event_id(&[7u8; 32]);
        assert_eq!(id.len(), 16);
        assert!(id.bytes().all(|byte| byte.is_ascii_digit()));
        assert_eq!(id, numeric_event_id(&[7u8; 32]));
        assert_ne!(id, numeric_event_id(&[8u8; 32]));
        let call = ScheduledCall {
            title: "Planning".into(),
            description: None,
            start: 1_800_000_000,
            end: None,
            video: true,
            join_link: None,
            canceled: false,
            approval_required: false,
        };
        // fix424: the text carries the card, not only the
        // title and link the invited phone used to get.
        let text = scheduled_invite_text(
            &call,
            "https://call.whatsapp.com/video/abc",
            Some("Boss (+260000000000)"),
        );
        assert!(text.starts_with("\u{1f4de} Scheduled call invitation: Planning\n"));
        assert!(text.contains("\u{1f3a5} WhatsApp video call\n"), "{text}");
        assert!(
            text.contains("\u{1f464} Organiser: Boss (+260000000000)\n"),
            "{text}"
        );
        assert!(
            text.ends_with("Join here: https://call.whatsapp.com/video/abc"),
            "{text}"
        );
        assert!(!text.contains("Need approval"), "{text}");
    }

    #[test]
    fn an_invitation_text_names_approval_voice_and_duration() {
        // fix424: every line the organiser's card shows, in
        // the text the other side actually receives.
        let call = ScheduledCall {
            title: "hello".into(),
            description: Some("bring notes".into()),
            start: 1_800_000_000,
            end: Some(1_800_001_800),
            video: false,
            join_link: None,
            canceled: false,
            approval_required: true,
        };
        let text = scheduled_invite_text(&call, "https://call.whatsapp.com/voice/abc", None);
        assert!(text.contains("(30 min)"), "{text}");
        assert!(text.contains("\u{1f4de} WhatsApp voice call"), "{text}");
        assert!(text.contains("\u{1f512} Need approval to join"), "{text}");
        assert!(text.contains("\u{1f4dd} bring notes"), "{text}");
        assert!(!text.contains("Organiser:"), "{text}");
        assert_eq!(duration_text(1800), "30 min");
        assert_eq!(duration_text(3600), "1 h");
        assert_eq!(duration_text(5400), "1 h 30 min");
    }

    #[test]
    fn reads_back_every_disappearing_timer() {
        for timer in Disappearing::ALL {
            assert_eq!(Disappearing::from_seconds(timer.seconds()), Some(timer));
        }
        assert_eq!(Disappearing::from_seconds(0), None);
    }
}
