//! Calls: the account's call history, missed and answered, with
//! back-to-back calls gathered, and the Calls place that lists it; and
//! the calls natizap itself takes part in, ringing, under way in a bar
//! across the main window or in a window of their own.

mod bar;
mod captions;
mod choices;
mod desk;
mod group;
mod i18n;
mod keys;
mod log;
mod look;
mod mini;
mod pane;
mod panel;
mod person_menu;
mod picker;
mod pointer;
mod quality;
mod recording;
mod ring_card;
mod ring_reply;
mod ring_window;
mod ringtone;
mod schedule_composer;
mod screen;
mod settings;
mod stage;
mod store;
mod tiles;
mod volume;
mod window;

pub use bar::{CallBar, CallPoppedOut};
pub use desk::{
    CallDesk, CallLayout, CallRang, CallShown, CameraState, CaptionsLanguage, DeviceKind, Phase,
    RecordingAnnounced, RecordingShown, RingMessageRequested, ShareChoice, ShareChoices, Sharing,
    VideoShown,
};
pub use group::CallGroup;
pub use i18n::PT_BR;
pub use keys::{HangUp, ToggleCamera, ToggleCaptions, ToggleMute, hotkeys};
pub use log::{CallLog, CallsFiled};
pub use mini::{CallMiniWindow, CallRestoreRequested};
pub use pane::{CallBackRequested, CallChatRequested, CallsPane, ScheduledJoinRequested};
pub use panel::VideoPanel;
pub use picker::SharePicker;
pub use quality::Quality;
pub use ring_card::RingCard;
pub use ring_reply::{RingReply, RingReplyDismissed, RingReplySent};
pub use ring_window::RingWindow;
pub use ringtone::Ringtone;
pub use schedule_composer::ScheduleWritten;
pub use settings::CallSettings;
pub use stage::CallStage;
pub use volume::{Listening, Loudness, PeerMicrophone};
pub use window::CallWindow;
