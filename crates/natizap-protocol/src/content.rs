use whatsapp_rust::prelude::{MessageExt as _, wa};

use crate::LinkPreview;
use crate::call_log::CallOutcome;

use crate::ChatId;
use crate::buttons::{self, Buttons};
use crate::media::Media;
use crate::place::Place;

/// What a message carries, as far as the interface needs to know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentKind {
    /// Plain or formatted text.
    Text,
    /// An image.
    Photo,
    /// A video or GIF.
    Video,
    /// A recorded voice note.
    VoiceMessage,
    /// An audio file.
    Audio,
    /// A file.
    Document,
    /// A sticker.
    Sticker,
    /// A shared or live location.
    Location,
    /// A shared contact card.
    Contact,
    /// A poll.
    Poll,
    /// A voice call nobody answered.
    MissedVoiceCall,
    /// A video call nobody answered.
    MissedVideoCall,
    /// A voice call, how it went in [`Extra::Call`].
    VoiceCall,
    /// A video call, how it went in [`Extra::Call`].
    VideoCall,
}

impl ContentKind {
    /// Every kind, e.g. to read a stored [`ContentKind::label`] back.
    pub const ALL: [Self; 14] = [
        Self::Text,
        Self::Photo,
        Self::Video,
        Self::VoiceMessage,
        Self::Audio,
        Self::Document,
        Self::Sticker,
        Self::Location,
        Self::Contact,
        Self::Poll,
        Self::MissedVoiceCall,
        Self::MissedVideoCall,
        Self::VoiceCall,
        Self::VideoCall,
    ];

    /// The kind whose [`ContentKind::label`] is `label`.
    #[must_use]
    pub fn from_label(label: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.label() == label)
    }

    /// Short name, shown where the content itself cannot be.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Text => "Message",
            Self::Photo => "Photo",
            Self::Video => "Video",
            Self::VoiceMessage => "Voice message",
            Self::Audio => "Audio",
            Self::Document => "Document",
            Self::Sticker => "Sticker",
            Self::Location => "Location",
            Self::Contact => "Contact",
            Self::Poll => "Poll",
            Self::MissedVoiceCall => "Missed voice call",
            Self::MissedVideoCall => "Missed video call",
            Self::VoiceCall => "Voice call",
            Self::VideoCall => "Video call",
        }
    }
}

/// The visible content of a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Content {
    /// What kind of message it is.
    pub kind: ContentKind,
    /// The text, or a media caption.
    pub text: Option<String>,
    /// The message this one replies to.
    pub quote: Option<Quote>,
    /// Everyone the message mentions by address, as WhatsApp lists them.
    pub mentions: Vec<ChatId>,
    /// The attached photo, video, audio, document or sticker.
    pub media: Option<Media>,
    /// Shared contacts, or a poll.
    pub extra: Option<Extra>,
    /// The message was forwarded, and how often.
    pub forwarding: Option<Forwarding>,
    /// The preview of a link in the text.
    pub link: Option<LinkPreview>,
    /// The secret votes on a poll are sealed with.
    pub secret: Option<Vec<u8>>,
    /// The photo, video or voice message opens only once.
    pub view_once: bool,
}

/// How far a forwarded message has travelled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Forwarding {
    /// Forwarded.
    Once,
    /// Forwarded through a chain of at least five chats: "Forwarded many
    /// times".
    Often,
}

impl Forwarding {
    fn of(message: &wa::Message) -> Option<Self> {
        let context = context_info(message)?;
        let score = context.forwarding_score.unwrap_or_default();
        // Some senders carry only the score; either mark means forwarded.
        if context.is_forwarded != Some(true) && score == 0 {
            return None;
        }
        // WhatsApp counts each forward and warns from the fifth on.
        Some(if score >= 5 { Self::Often } else { Self::Once })
    }
}

/// What a contact or poll message carries besides text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Extra {
    /// Shared contacts.
    Cards(Vec<Card>),
    /// A poll.
    Poll(Poll),
    /// Buttons a business put under its text.
    Buttons(Buttons),
    /// How a call in the chat went.
    Call(CallDetails),
    /// A location, fixed or live.
    Place(Place),
    /// A scheduled-call invitation (fix382).
    ScheduledCall(ScheduledCall),
    /// A private group invitation (fix445).
    GroupInvite(GroupInvite),
}

/// A scheduled call someone invited this account to, or this account
/// invited others to: WhatsApp's event message with `isScheduleCall`,
/// the older scheduled-call creation message, or a sharable event
/// invite, read into one shape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledCall {
    /// What the call is called; empty when WhatsApp did not say.
    pub title: String,
    /// What it is about, when the invitation says.
    pub description: Option<String>,
    /// When it starts, in Unix seconds.
    pub start: i64,
    /// When it ends, in Unix seconds, when the invitation says.
    pub end: Option<i64>,
    /// With the camera on.
    pub video: bool,
    /// The call link joining it, when the invitation carries one.
    /// The older creation message carries none: joining that one is
    /// the phone's, and no Join is offered for it here.
    pub join_link: Option<String>,
    /// The organiser called it off.
    pub canceled: bool,
    /// People joining by the link wait for the organiser to let
    /// them in (fix400). Local only: WhatsApp's invitation carries
    /// no such field -- approval is a property of the live call's
    /// waiting room, turned on when the organiser starts it -- so
    /// an invitation read from WhatsApp always has this `false`,
    /// and only the organiser's own copy remembers the choice.
    pub approval_required: bool,
}

/// A start/end as Unix seconds, whether the sender wrote
/// seconds, milliseconds or microseconds.
fn seconds(at: i64) -> i64 {
    if at > 100_000_000_000_000 {
        at / 1_000_000
    } else if at > 100_000_000_000 {
        at / 1_000
    } else {
        at
    }
}

impl ScheduledCall {
    /// Reads a scheduled-call invitation out of `message`, in any of
    /// the shapes WhatsApp sends one.
    fn of(message: &wa::Message) -> Option<Self> {
        // A phone-made invitation does not always carry every
        // field our own sends set (fix397): `is_schedule_call`
        // may be absent while the call link is there, an event
        // invite may carry no call link, and a start time may
        // be missing or in milliseconds. Gating on any one of
        // them dropped the whole message -- Content::of found
        // no text either, so the chat showed nothing at all.
        // Any of the shapes, with whatever fields it carries,
        // is an invitation card; Join shows only with a link.
        if let Some(event) = message.event_message.as_option() {
            let join_link = event.join_link.clone().filter(|link| !link.is_empty());
            let call_link = join_link.as_deref().is_some_and(|link| {
                link.contains("call.whatsapp.com")
                    || link.contains("/video/")
                    || link.contains("/voice/")
            });
            if event.is_schedule_call == Some(true) || call_link {
                return Some(Self {
                    title: event.name.clone().unwrap_or_default(),
                    description: event.description.clone().filter(|text| !text.is_empty()),
                    start: event.start_time.map_or(0, seconds),
                    end: event.end_time.map(seconds),
                    video: join_link
                        .as_deref()
                        .is_some_and(|link| link.contains("/video/")),
                    join_link,
                    canceled: event.is_canceled == Some(true),
                    approval_required: false,
                });
            }
        }
        if let Some(invite) = message.event_invite_message.as_option() {
            let join_link = invite.call_link.clone().filter(|link| !link.is_empty());
            return Some(Self {
                title: invite.event_title.clone().unwrap_or_default(),
                description: invite.caption.clone().filter(|text| !text.is_empty()),
                start: invite.start_time.map_or(0, seconds),
                end: invite.end_time.map(seconds),
                video: join_link
                    .as_deref()
                    .is_some_and(|link| link.contains("/video/")),
                join_link,
                canceled: invite.is_canceled == Some(true)
                    || invite.status
                        == Some(wa::message::event_invite_message::EventStatus::CANCELED),
                approval_required: false,
            });
        }
        let creation = message.scheduled_call_creation_message.as_option()?;
        Some(Self {
            title: creation.title.clone().unwrap_or_default(),
            description: None,
            start: creation.scheduled_timestamp_ms.map_or(0, seconds),
            end: None,
            video: matches!(
                creation.call_type,
                Some(wa::message::scheduled_call_creation_message::CallType::VIDEO)
            ),
            join_link: None,
            canceled: false,
            approval_required: false,
        })
    }
}

/// A private group invitation (fix445): WhatsApp's group invite message,
/// which someone sends from the group's own screen, naming the group and
/// carrying the code that joins it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupInvite {
    /// The group's address, when the invitation names it.
    pub group: Option<ChatId>,
    /// The code joining the group, as WhatsApp sent it.
    pub code: String,
    /// When the code stops working, in Unix seconds, when it says.
    pub expiration: Option<i64>,
    /// The group's name.
    pub name: String,
    /// What the inviter wrote with it.
    pub caption: Option<String>,
    /// The group belongs to a community, so joining it joins the
    /// community too.
    pub community: bool,
}

impl GroupInvite {
    /// Reads a group invitation out of `message`: `None` when it is not
    /// one, or carries no code to join with -- the card is the code.
    fn of(message: &wa::Message) -> Option<Self> {
        let invite = message.group_invite_message.as_option()?;
        let code = invite
            .invite_code
            .clone()
            .map(|code| code.trim().to_owned())
            .filter(|code| !code.is_empty())?;
        Some(Self {
            // Only a group address joins by V4; anything else the
            // field carried is no group, and the code joins alone.
            group: invite
                .group_jid
                .as_deref()
                .map(str::trim)
                .filter(|group| group.ends_with("@g.us"))
                .map(ChatId::new),
            code,
            expiration: invite.invite_expiration.filter(|when| *when > 0),
            name: invite.group_name.clone().unwrap_or_default(),
            caption: invite.caption.clone().filter(|text| !text.is_empty()),
            community: invite.group_type
                == Some(wa::message::group_invite_message::GroupType::PARENT),
        })
    }
}

/// How a call went, as its chat shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CallDetails {
    /// It came in, rather than being made by the account.
    pub incoming: bool,
    pub outcome: CallOutcome,
    /// How long it lasted, when answered here.
    pub seconds: Option<u32>,
}

/// A shared contact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    /// The name it was shared under.
    pub name: String,
    /// Its WhatsApp number, digits only, when it has one.
    pub phone: Option<String>,
}

impl Card {
    fn of(contact: &wa::message::ContactMessage) -> Self {
        let vcard = contact.vcard.as_deref().unwrap_or_default();
        Self {
            name: contact
                .display_name
                .clone()
                .or_else(|| vcard_field(vcard, "FN"))
                .unwrap_or_default(),
            phone: vcard_phone(vcard),
        }
    }
}

/// A vCard property's value, e.g. `FN:Ana` for `FN`.
fn vcard_field(vcard: &str, name: &str) -> Option<String> {
    vcard.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        let key = key.split(';').next()?;
        key.eq_ignore_ascii_case(name)
            .then(|| value.trim().to_owned())
    })
}

/// The WhatsApp number in a vCard: the `waid` WhatsApp adds to a phone
/// line, else the first phone line's digits.
fn vcard_phone(vcard: &str) -> Option<String> {
    let phones = || {
        vcard.lines().filter(|line| {
            line.split([';', ':'])
                .next()
                // Grouped lines name the property after a dot: `item1.TEL`.
                .and_then(|key| key.rsplit('.').next())
                .is_some_and(|key| key.eq_ignore_ascii_case("TEL"))
        })
    };
    let waid = phones().find_map(|line| {
        let start = line.find("waid=")? + "waid=".len();
        let digits: String = line[start..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        Some(digits).filter(|digits| !digits.is_empty())
    });
    waid.or_else(|| {
        let line = phones().next()?;
        let digits: String = line
            .rsplit(':')
            .next()?
            .chars()
            .filter(char::is_ascii_digit)
            .collect();
        Some(digits).filter(|digits| digits.len() >= 8)
    })
}

/// A poll's question and choices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Poll {
    /// What it asks.
    pub question: String,
    /// The answers to choose from.
    pub options: Vec<String>,
    /// More than one answer may be chosen.
    pub multiple: bool,
}

impl Extra {
    fn of(message: &wa::Message) -> Option<Self> {
        if let Some((_, buttons)) = buttons::of(message) {
            return Some(Self::Buttons(buttons));
        }
        if let Some((place, _)) = Place::of(message) {
            return Some(Self::Place(place));
        }
        if let Some(contact) = message.contact_message.as_option() {
            return Some(Self::Cards(vec![Card::of(contact)]));
        }
        if let Some(contacts) = message.contacts_array_message.as_option() {
            return Some(Self::Cards(
                contacts.contacts.iter().map(Card::of).collect(),
            ));
        }
        if let Some(scheduled) = ScheduledCall::of(message) {
            return Some(Self::ScheduledCall(scheduled));
        }
        if let Some(invite) = GroupInvite::of(message) {
            return Some(Self::GroupInvite(invite));
        }
        let poll = [
            &message.poll_creation_message,
            &message.poll_creation_message_v2,
            &message.poll_creation_message_v3,
        ]
        .into_iter()
        .find_map(|poll| poll.as_option())?;
        Some(Self::Poll(Poll {
            question: poll.name.clone().unwrap_or_default(),
            options: poll
                .options
                .iter()
                .filter_map(|option| option.option_name.clone())
                .collect(),
            multiple: poll.selectable_options_count.is_none_or(|count| count != 1),
        }))
    }
}

/// A message being replied to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quote {
    /// WhatsApp's id of the quoted message.
    pub id: String,
    /// Who wrote it, when WhatsApp says.
    pub sender: Option<ChatId>,
    /// One line describing it, as the replier's phone saw it.
    pub summary: Option<String>,
}

impl Quote {
    fn of(message: &wa::Message) -> Option<Self> {
        let context = context_info(message)?;
        Some(Self {
            id: context.stanza_id.clone()?,
            sender: context.participant.as_deref().map(ChatId::new),
            summary: context
                .quoted_message
                .as_option()
                .and_then(Content::of)
                .map(|c| c.summary()),
        })
    }
}

/// The reply metadata, wherever the message kind keeps it.
pub(crate) fn context_info(message: &wa::Message) -> Option<&wa::ContextInfo> {
    let infos = [
        message
            .extended_text_message
            .as_option()
            .map(|m| &m.context_info),
        message.image_message.as_option().map(|m| &m.context_info),
        message.video_message.as_option().map(|m| &m.context_info),
        message.ptv_message.as_option().map(|m| &m.context_info),
        message.audio_message.as_option().map(|m| &m.context_info),
        message
            .document_message
            .as_option()
            .map(|m| &m.context_info),
        message.sticker_message.as_option().map(|m| &m.context_info),
        message
            .location_message
            .as_option()
            .map(|m| &m.context_info),
        message.contact_message.as_option().map(|m| &m.context_info),
        message
            .contacts_array_message
            .as_option()
            .map(|m| &m.context_info),
        message
            .live_location_message
            .as_option()
            .map(|m| &m.context_info),
        message.event_message.as_option().map(|m| &m.context_info),
        message
            .event_invite_message
            .as_option()
            .map(|m| &m.context_info),
        message
            .group_invite_message
            .as_option()
            .map(|m| &m.context_info),
        message
            .poll_creation_message
            .as_option()
            .map(|m| &m.context_info),
        message
            .poll_creation_message_v2
            .as_option()
            .map(|m| &m.context_info),
        message
            .poll_creation_message_v3
            .as_option()
            .map(|m| &m.context_info),
    ];
    infos
        .into_iter()
        .flatten()
        .find_map(|info| info.as_option())
        .or_else(|| buttons::context_info(message))
}

/// `message` with its wrappers peeled: the ones `get_base_message`
/// knows, and the sticker wrappers it may not — a sticker with sound
/// arrives inside `audio_sticker_message`, a lottie sticker inside
/// `lottie_sticker_message`, and unpeeled neither shows at all.
fn unwrapped(message: &wa::Message) -> &wa::Message {
    let mut message = message.get_base_message();
    loop {
        let inner = message
            .audio_sticker_message
            .as_option()
            .or_else(|| message.lottie_sticker_message.as_option())
            .and_then(|wrapper| wrapper.message.as_option());
        match inner {
            Some(inner) => message = inner.get_base_message(),
            None => return message,
        }
    }
}

impl Content {
    /// Reads the content of `message`, or `None` for messages that are not
    /// shown on their own (reactions, edits, protocol housekeeping).
    #[must_use]
    pub fn of(message: &wa::Message) -> Option<Self> {
        let outer = message;
        let message = unwrapped(message);
        let scheduled = ScheduledCall::of(message);
        let invite = GroupInvite::of(message);
        let text = scheduled
            .as_ref()
            .map(|call| call.title.clone())
            .filter(|title| !title.is_empty())
            // A group invitation's card is the whole bubble (fix445),
            // but its line is kept as its text, as a scheduled call's
            // title is: search, export, the quote and the preview
            // name the group instead of an empty message. What the
            // inviter wrote rides under it.
            .or_else(|| {
                invite.as_ref().map(|invite| {
                    let line = if invite.name.is_empty() {
                        "Group invite".to_owned()
                    } else {
                        format!("Group invite: {}", invite.name)
                    };
                    match &invite.caption {
                        Some(caption) => format!("{line}\n{caption}"),
                        None => line,
                    }
                })
            })
            .or_else(|| {
                message
                    .text_content()
                    .or_else(|| message.get_caption())
                    .map(str::to_owned)
            })
            // A plain event (not a scheduled call) still shows
            // its name rather than vanishing (fix397).
            .or_else(|| {
                message
                    .event_message
                    .as_option()
                    .and_then(|event| event.name.clone())
                    .filter(|name| !name.is_empty())
            })
            .or_else(|| buttons::of(message).and_then(|(text, _)| text))
            .or_else(|| buttons::reply_text(message))
            .or_else(|| Place::of(message).and_then(|(_, caption)| caption));
        // A message with buttons may carry its picture in its header.
        let header = buttons::header(message);
        let attached = header.as_ref().unwrap_or(message);
        let kind = if attached.image_message.is_set() {
            ContentKind::Photo
        } else if attached.video_message.is_set() || attached.ptv_message.is_set() {
            ContentKind::Video
        } else if let Some(audio) = attached.audio_message.as_option() {
            if audio.ptt.unwrap_or(false) {
                ContentKind::VoiceMessage
            } else {
                ContentKind::Audio
            }
        } else if attached.document_message.is_set()
            || attached.document_with_caption_message.is_set()
        {
            ContentKind::Document
        } else if attached.sticker_message.is_set() {
            ContentKind::Sticker
        } else if attached.location_message.is_set() || attached.live_location_message.is_set() {
            ContentKind::Location
        } else if attached.contact_message.is_set() || attached.contacts_array_message.is_set() {
            ContentKind::Contact
        } else if attached.poll_creation_message.is_set()
            || attached.poll_creation_message_v2.is_set()
            || attached.poll_creation_message_v3.is_set()
        {
            ContentKind::Poll
        } else if text.is_some() || scheduled.is_some() || invite.is_some() {
            ContentKind::Text
        } else {
            return None;
        };
        Some(Self {
            kind,
            text,
            quote: Quote::of(message),
            mentions: context_info(message)
                .map(|context| {
                    context
                        .mentioned_jid
                        .iter()
                        .map(|jid| ChatId::new(jid))
                        .collect()
                })
                .unwrap_or_default(),
            media: Media::of(attached),
            extra: Extra::of(message),
            forwarding: Forwarding::of(message),
            link: LinkPreview::of(message),
            // Wrapped messages may keep it on either layer.
            secret: crate::polls::secret(outer).or_else(|| crate::polls::secret(message)),
            view_once: outer.is_view_once(),
        })
    }

    /// One line describing the content: its text, or what kind it is.
    #[must_use]
    pub fn summary(&self) -> String {
        if let Some(Extra::GroupInvite(invite)) = &self.extra {
            return if invite.name.is_empty() {
                "Group invite".to_owned()
            } else {
                format!("Group invite: {}", invite.name)
            };
        }
        if let Some(Extra::ScheduledCall(call)) = &self.extra {
            let kind = if call.video {
                "Scheduled video call"
            } else {
                "Scheduled voice call"
            };
            return if call.title.is_empty() {
                kind.to_owned()
            } else {
                format!("{kind}: {}", call.title)
            };
        }
        match (&self.text, self.kind) {
            (Some(text), ContentKind::Text) => text.clone(),
            (Some(caption), kind) => format!("{}: {caption}", kind.label()),
            (None, kind) => kind.label().to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use whatsapp_rust::prelude::{MessageBuilderExt as _, MessageField};

    use super::*;

    #[test]
    fn reads_the_whatsapp_number_of_a_shared_contact() {
        let vcard = "BEGIN:VCARD\nVERSION:3.0\nFN:Ana Souza\nitem1.TEL;waid=5511912345678:+55 11 91234-5678\nEND:VCARD";
        assert_eq!(vcard_phone(vcard).as_deref(), Some("5511912345678"));
        assert_eq!(vcard_field(vcard, "FN").as_deref(), Some("Ana Souza"));
        let plain = "BEGIN:VCARD\nTEL;TYPE=CELL:+1 (555) 010-9999\nEND:VCARD";
        assert_eq!(vcard_phone(plain).as_deref(), Some("15550109999"));
    }

    #[test]
    fn sends_a_video_note_as_one_and_reads_it_back_round() {
        let note = Media {
            round: true,
            direct_path: "/v/note".into(),
            ..Media::default()
        };
        let sent = crate::outgoing::media_message(ContentKind::Video, &note, None, None);
        assert!(sent.ptv_message.is_set() && !sent.video_message.is_set());
        let read = Content::of(&sent);
        assert_eq!(read.as_ref().map(|c| c.kind), Some(ContentKind::Video));
        assert!(read.and_then(|c| c.media).is_some_and(|media| media.round));
    }

    #[test]
    fn reads_a_sticker_with_sound_inside_its_wrapper() {
        let media = Media {
            mime: Some("image/webp".into()),
            direct_path: "/v/sticker".into(),
            media_key: vec![1],
            file_sha256: vec![2],
            file_enc_sha256: vec![3],
            sound: Some(Box::new(Media {
                mime: Some("audio/ogg; codecs=opus".into()),
                seconds: Some(3),
                direct_path: "/v/sound".into(),
                media_key: vec![4],
                file_sha256: vec![5],
                file_enc_sha256: vec![6],
                ..Media::default()
            })),
            ..Media::default()
        };
        let sent = crate::outgoing::media_message(ContentKind::Sticker, &media, None, None);
        assert!(sent.audio_sticker_message.is_set());
        let read = Content::of(&sent).expect("the wrapped sticker shows");
        assert_eq!(read.kind, ContentKind::Sticker);
        let sound = read
            .media
            .and_then(|media| media.sound)
            .expect("its sound is read with it");
        assert_eq!(sound.direct_path, "/v/sound");
        assert_eq!(sound.seconds, Some(3));
    }

    #[test]
    fn reads_text_and_describes_media() {
        let text = Content::of(&wa::Message::text("hello"));
        assert_eq!(
            text.as_ref().map(Content::summary).as_deref(),
            Some("hello")
        );

        let mut image = wa::message::ImageMessage::default();
        image.caption = Some("beach".into());
        let mut photo = wa::Message::default();
        photo.image_message = MessageField::some(image);
        let photo = Content::of(&photo);
        assert_eq!(photo.as_ref().map(|c| c.kind), Some(ContentKind::Photo));
        assert_eq!(photo.map(|c| c.summary()).as_deref(), Some("Photo: beach"));
    }

    #[test]
    fn reads_the_picture_in_a_templates_header_with_its_text_and_buttons() {
        use wa::hydrated_template_button::HydratedButton;
        use wa::message::template_message::Format;
        use wa::message::template_message::HydratedFourRowTemplate;
        use wa::message::template_message::hydrated_four_row_template::Title;

        let mut picture = wa::message::ImageMessage::default();
        picture.direct_path = Some("/v/picture".into());
        picture.media_key = Some(vec![1]);
        picture.file_sha256 = Some(vec![2]);
        picture.file_enc_sha256 = Some(vec![3]);
        let mut link = wa::hydrated_template_button::HydratedURLButton::default();
        link.display_text = Some("Verify".into());
        link.url = Some("https://example.com".into());
        let mut button = wa::HydratedTemplateButton::default();
        button.hydrated_button = Some(HydratedButton::UrlButton(Box::new(link)));
        let mut hydrated = HydratedFourRowTemplate::default();
        hydrated.hydrated_content_text = Some("Your wallet was updated".into());
        hydrated.title = Some(Title::ImageMessage(Box::new(picture)));
        hydrated.hydrated_buttons = vec![button];
        let mut template_message = wa::message::TemplateMessage::default();
        template_message.format = Some(Format::HydratedFourRowTemplate(Box::new(hydrated)));
        let mut template = wa::Message::default();
        template.template_message = MessageField::some(template_message);

        let content = Content::of(&template);
        assert_eq!(content.as_ref().map(|c| c.kind), Some(ContentKind::Photo));
        assert_eq!(
            content.as_ref().and_then(|c| c.text.as_deref()),
            Some("Your wallet was updated")
        );
        assert_eq!(
            content
                .as_ref()
                .and_then(|c| c.media.as_ref())
                .map(|m| m.direct_path.as_str()),
            Some("/v/picture")
        );
        assert!(matches!(
            content.and_then(|c| c.extra),
            Some(Extra::Buttons(buttons)) if buttons.buttons.len() == 1
        ));
    }

    #[test]
    fn reads_forwarded_mark_on_poll_and_by_score_alone() {
        let mut context = wa::ContextInfo::default();
        context.is_forwarded = Some(true);
        context.forwarding_score = Some(6);
        let mut poll = wa::message::PollCreationMessage::default();
        poll.name = Some("Lunch?".into());
        poll.context_info = MessageField::some(context);
        let mut message = wa::Message::default();
        message.poll_creation_message_v3 = MessageField::some(poll);
        assert_eq!(
            Content::of(&message).and_then(|content| content.forwarding),
            Some(Forwarding::Often)
        );

        let mut context = wa::ContextInfo::default();
        context.forwarding_score = Some(1);
        let mut text = wa::message::ExtendedTextMessage::default();
        text.text = Some("again".into());
        text.context_info = MessageField::some(context);
        let mut message = wa::Message::default();
        message.extended_text_message = MessageField::some(text);
        assert_eq!(
            Content::of(&message).and_then(|content| content.forwarding),
            Some(Forwarding::Once)
        );
    }

    #[test]
    fn every_kind_has_a_distinct_label() {
        for kind in ContentKind::ALL {
            assert_eq!(ContentKind::from_label(kind.label()), Some(kind));
        }
    }

    #[test]
    fn reads_the_quoted_message_of_a_reply() {
        let mut context = wa::ContextInfo::default();
        context.stanza_id = Some("3EB0".into());
        context.participant = Some("5511:2@s.whatsapp.net".into());
        context.quoted_message = MessageField::some(wa::Message::text("lunch?"));
        let mut text = wa::message::ExtendedTextMessage::default();
        text.text = Some("agreed".into());
        text.context_info = MessageField::some(context);
        let mut reply = wa::Message::default();
        reply.extended_text_message = MessageField::some(text);
        let quote = Content::of(&reply).and_then(|content| content.quote);
        assert_eq!(
            quote,
            Some(Quote {
                id: "3EB0".into(),
                sender: Some(ChatId::new("5511@s.whatsapp.net")),
                summary: Some("lunch?".into()),
            })
        );
    }

    #[test]
    fn carries_what_is_needed_to_show_and_download_a_photo() {
        let image = |direct_path: Option<&str>| {
            let mut image = wa::message::ImageMessage::default();
            image.direct_path = direct_path.map(str::to_owned);
            image.media_key = Some(vec![1]);
            image.file_sha256 = Some(vec![2]);
            image.file_enc_sha256 = Some(vec![3]);
            image.width = Some(800);
            image.height = Some(600);
            image.jpeg_thumbnail = Some(vec![0xff, 0xd8]);
            let mut message = wa::Message::default();
            message.image_message = MessageField::some(image);
            message
        };

        let media = Content::of(&image(Some("/v/t62/abc"))).and_then(|content| content.media);
        let media = media.unwrap_or_else(|| panic!("a complete photo carries media"));
        assert_eq!((media.width, media.height), (Some(800), Some(600)));
        assert_eq!(media.thumbnail.as_deref(), Some(&[0xff, 0xd8][..]));

        // Without a location the file cannot be fetched, but the photo is
        // still shown by kind.
        let unreachable = Content::of(&image(None));
        assert_eq!(
            unreachable.as_ref().map(|content| content.kind),
            Some(ContentKind::Photo)
        );
        assert_eq!(unreachable.and_then(|content| content.media), None);
    }

    #[test]
    fn tells_a_photo_that_opens_only_once() {
        let mut photo = wa::Message::default();
        photo.image_message = MessageField::some(wa::message::ImageMessage::default());
        let mut sealed = wa::Message::default();
        sealed.view_once_message = MessageField::some({
            let mut wrapper = wa::message::FutureProofMessage::default();
            wrapper.message = MessageField::some(photo.clone());
            wrapper
        });

        let content = Content::of(&sealed);
        assert_eq!(
            content.map(|content| (content.kind, content.view_once)),
            Some((ContentKind::Photo, true))
        );
        assert_eq!(
            Content::of(&photo).map(|content| content.view_once),
            Some(false)
        );
    }

    #[test]
    fn reads_a_scheduled_call_invitation() {
        let mut event = wa::message::EventMessage::default();
        event.name = Some("Ya's call".into());
        event.start_time = Some(1_767_000_000);
        event.end_time = Some(1_767_001_800);
        event.join_link = Some("https://call.whatsapp.com/video/abc".into());
        event.is_schedule_call = Some(true);
        let mut message = wa::Message::default();
        message.event_message = MessageField::some(event);
        let content = Content::of(&message).expect("the invitation shows");
        assert_eq!(content.text.as_deref(), Some("Ya's call"));
        assert_eq!(content.summary(), "Scheduled video call: Ya's call");
        assert!(matches!(
            content.extra,
            Some(Extra::ScheduledCall(call))
                if call.video && call.end == Some(1_767_001_800)
                    && call.join_link.as_deref()
                        == Some("https://call.whatsapp.com/video/abc")
        ));

        // The older creation message: no end, no link to join by.
        let mut creation = wa::message::ScheduledCallCreationMessage::default();
        creation.title = Some("Standup".into());
        creation.scheduled_timestamp_ms = Some(1_767_000_000_000);
        creation.call_type = Some(wa::message::scheduled_call_creation_message::CallType::VOICE);
        let mut message = wa::Message::default();
        message.scheduled_call_creation_message = MessageField::some(creation);
        let content = Content::of(&message).expect("the invitation shows");
        assert!(matches!(
            content.extra,
            Some(Extra::ScheduledCall(call))
                if !call.video && call.start == 1_767_000_000
                    && call.end.is_none() && call.join_link.is_none()
        ));
    }

    #[test]
    fn reads_phone_scheduled_invitations_without_our_fields() {
        // fix397: a phone-made event may omit is_schedule_call
        // while carrying the call link, and write start in ms.
        let mut event = wa::message::EventMessage::default();
        event.name = Some("Phone call".into());
        event.start_time = Some(1_767_000_000_000);
        event.join_link = Some("https://call.whatsapp.com/voice/abc".into());
        let mut message = wa::Message::default();
        message.event_message = MessageField::some(event);
        let content = Content::of(&message).expect("the invitation shows");
        assert!(matches!(
            content.extra,
            Some(Extra::ScheduledCall(call))
                if !call.video && call.start == 1_767_000_000 && call.join_link.is_some()
        ));

        // An event invite with no call link still cards.
        let mut invite = wa::message::EventInviteMessage::default();
        invite.event_title = Some("Invite call".into());
        invite.start_time = Some(1_767_000_000);
        let mut message = wa::Message::default();
        message.event_invite_message = MessageField::some(invite);
        let content = Content::of(&message).expect("the invitation shows");
        assert!(matches!(
            content.extra,
            Some(Extra::ScheduledCall(call))
                if call.title == "Invite call" && call.join_link.is_none()
        ));

        // A plain event shows its name as text, never nothing.
        let mut event = wa::message::EventMessage::default();
        event.name = Some("Picnic".into());
        event.start_time = Some(1_767_000_000);
        let mut message = wa::Message::default();
        message.event_message = MessageField::some(event);
        let content = Content::of(&message).expect("the event shows");
        assert_eq!(content.text.as_deref(), Some("Picnic"));
        assert!(content.extra.is_none());
    }

    #[test]
    fn reads_a_private_group_invitation() {
        let mut invite = wa::message::GroupInviteMessage::default();
        invite.group_jid = Some("120363000000000001@g.us".into());
        invite.invite_code = Some("AbC123xyz".into());
        invite.invite_expiration = Some(1_800_000_000);
        invite.group_name = Some("Parents".into());
        invite.caption = Some("join us".into());
        let mut message = wa::Message::default();
        message.group_invite_message = MessageField::some(invite);
        let content = Content::of(&message).expect("the invitation shows");
        assert_eq!(content.summary(), "Group invite: Parents");
        assert_eq!(
            content.text.as_deref(),
            Some("Group invite: Parents\njoin us")
        );
        assert!(matches!(
            content.extra,
            Some(Extra::GroupInvite(invite))
                if invite.code == "AbC123xyz"
                    && invite.expiration == Some(1_800_000_000)
                    && invite.group.as_ref().map(ChatId::as_str)
                        == Some("120363000000000001@g.us")
                    && !invite.community
        ));

        // Without a code there is nothing to join with: the phone
        // shows nothing for it either.
        let mut bare = wa::message::GroupInviteMessage::default();
        bare.group_name = Some("Parents".into());
        let mut message = wa::Message::default();
        message.group_invite_message = MessageField::some(bare);
        assert_eq!(Content::of(&message), None);
    }

    #[test]
    fn skips_messages_without_visible_content() {
        let mut reaction = wa::Message::default();
        reaction.reaction_message = MessageField::some(wa::message::ReactionMessage::default());
        assert_eq!(Content::of(&reaction), None);
    }
}
