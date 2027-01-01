//! The WhatsApp protocol client shared by every feature.
//!
//! [`Protocol`] owns the `whatsapp-rust` client: it opens the local key
//! store, connects, and fans protocol events out to each feature that
//! [subscribes](Protocol::subscribe). Features translate those events into
//! their own types; nothing outside this crate starts or stops the client.

// Depending on natizap-sqlcipher puts sqlcipher.lib on the link search
// path for whatsapp-rust's SQLite store (fix593); no Rust API to call.
use natizap_sqlcipher as _;

mod actions;
mod answer;
mod business;
mod buttons;
mod call_log;
mod call_video;
mod call_watch;
mod calls;
mod channels;
mod chat;
mod chat_actions;
mod communities;
mod content;
mod edit;
mod encryption;
mod fanout;
mod group;
mod group_admin;
pub mod group_notice;
mod i18n;
mod labels;
mod link;
mod live_call;
mod markup;
mod media;
mod outgoing;
mod own;
mod place;
mod polls;
mod profile;
mod protocol;
mod read_elsewhere;
mod rosters;
mod status;
mod status_link;
mod stickers;
mod typing;
mod whatsapp_link;

pub use actions::{ActionError, Anchor, Disappearing, MuteFor, PinFor, Reply, Sent, Unread};
pub use answer::Answer;
pub use business::{Business, DayHours, Hours};
pub use buttons::{Button, ButtonAction, Buttons};
pub use call_log::{CallFollower, CallOutcome, CallRecord};
pub use call_video::{Video, VideoRequest};
pub use calls::{MissedCall, Ringing};
pub use channels::{Channel, ChannelAlbum, ChannelPost, channel_invite};
pub use chat::{ChatId, PersonName};
pub use chat_actions::ChatAction;
pub use communities::{Community, CommunityGroup};
pub use content::{
    CallDetails, Card, Content, ContentKind, Extra, Forwarding, GroupInvite, Poll, Quote,
    ScheduledCall,
};
pub use edit::EDITABLE_FOR_SECONDS;
pub use encryption::SecurityCode;
pub use fanout::ON_DEMAND_HISTORY_SYNC;
pub use group::{GroupInfo, JoinOutcome, Member, Role, Who};
pub use group_admin::{
    GROUP_DESCRIPTION_LIMIT, GROUP_NAME_LIMIT, GroupRule, HistoryShareResult, HistoryText,
    MemberChange, RefusedMember,
};
pub use group_notice::{GroupNotice, NoticeKind, NoticePerson};
pub use i18n::PT_BR;
pub use labels::PhoneLabel;
pub use link::LinkPreview;
pub use live_call::{
    ApprovalRequest, CallEnd, CallProgress, LiveCall, MediaCounts, Ring, RingChange, Rings,
    VOICE_FRAME, VOICE_RATE, Voice, WaitingPoll,
};
pub use markup::{LinkKind, Mark, Marked};
pub use media::{HdThumbnail, Media, MediaOrigin, Received};
pub use outgoing::{Forward, Outgoing, SentMedia};
pub use own::Me;
pub use place::Place;
pub use polls::{Account, SealedVote};
pub use profile::{LidPairs, Profile};
pub use protocol::{Protocol, StartError};
pub use read_elsewhere::ReadElsewhere;
pub use rosters::GroupRoster;
pub use status_link::StatusLink;
pub use stickers::Sticker;
pub use typing::{Activity, STILL_TYPING, Typing};
pub use whatsapp_link::{GroupJoin, WhatsAppLink, safe_sender_url, whatsapp_link};
pub use whatsapp_rust;
