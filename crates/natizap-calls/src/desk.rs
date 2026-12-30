//! The call natizap is in and the calls ringing on it: placing, answering,
//! declining and hanging up, the call's sound, its ringing, and its place
//! in the history once it ends.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use gpui::{
    AppContext as _, Context, Entity, EventEmitter, RenderImage, SharedString, SystemNotification,
    SystemNotificationAction, Task,
};
use natizap_playback::{CallAudio, CallDevices, CallFormat, CallPorts};
use natizap_protocol::{
    ApprovalRequest, CallEnd, ChatId, LiveCall, Protocol, Ring, Rings, VOICE_FRAME, VOICE_RATE,
    VideoRequest, Voice, WaitingPoll,
};

use std::path::{Path, PathBuf};
use std::sync::Arc;

use natizap_speech::SpeechModel;
use natizap_translate::TranslationModels;

pub use crate::choices::CaptionsLanguage;
use crate::choices::Choices;
use crate::log::CallLog;
use crate::quality::{Quality, QualityWatch};
use crate::ringtone::{Ringing, Ringtone};
use crate::volume::{Listening, Loudness, PeerMicrophone};

mod captioning;
mod hearing;
mod keep_awake;
mod layout;
mod lifecycle;
mod message;
mod recording;
mod ringing;
mod sharing;
mod video;

use captioning::Captioning;
pub(crate) use captioning::{CaptionQuestion, CaptionsShown};
use layout::Arrangement;
pub use layout::CallLayout;
pub use recording::RecordingAnnounced;
use recording::{RecordQuestion, RecordingGoing};
pub use sharing::{ShareChoice, ShareChoices, Sharing};
use video::CallVideo;
pub use video::CameraState;

use keep_awake::KeepAwake;
use lifecycle::{Begin, NewCall, logged};
use message::MessageGoing;

/// How long an ended call stays on screen, saying how it ended.
const ENDED_SHOWN: Duration = Duration::from_millis(2_500);

/// The sound a call takes.
const FORMAT: CallFormat = CallFormat {
    rate: VOICE_RATE,
    frame: VOICE_FRAME,
};

/// A kind of device calls use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceKind {
    Microphone,
    Speaker,
    Camera,
}

/// A call started ringing here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallRang {
    /// Who is calling.
    pub caller: ChatId,
}

/// The user pressed Message on a ringing call, on the floating box
/// or the ring card: open its reply box, as a phone offers. The
/// ringtone is already silenced for the call, so writing is not done
/// over it; closing the box leaves it silenced, and Silence lets it
/// ring again. Sending declines this call and no other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RingMessageRequested {
    /// The ringing call being answered.
    pub ring: String,
    /// The chat the reply goes to: the caller's, or the group's for
    /// a group call, as the ringing box shows it.
    pub chat: ChatId,
    /// What that chat is called, for the reply box's head.
    pub title: SharedString,
}

/// Where a call is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Phase {
    /// Getting the call going.
    Starting,
    /// Placed, waiting for the other phone to ring.
    Calling,
    /// The other phone rings.
    Ringing,
    /// Answered, the sound not flowing yet.
    Connecting,
    /// In the call's waiting room (fix400), waiting for the
    /// organiser to let this account in.
    WaitingApproval,
    /// Under way since `since`.
    Live {
        /// When the two ends started hearing each other.
        since: Instant,
    },
    /// Over, and how.
    Ended(CallEnd),
}

/// The call on screen, as views show it.
#[derive(Debug, Clone)]
pub struct CallShown {
    /// Who the call is with.
    pub peer: ChatId,
    /// What they are called.
    pub title: SharedString,
    pub phase: Phase,
    /// The microphone is silenced.
    pub muted: bool,
    /// The call's video, once it has some.
    pub video: Option<VideoShown>,
    /// The other end asks to turn the call into a video call.
    pub video_requested: bool,
    /// Who is in the waiting room asking to join (fix400), by
    /// address and the name they show under, oldest first.
    /// The third word is the answer pressed (fix425):
    /// `Some(true)` approving, `Some(false)` declining,
    /// `None` still to answer -- the prompt says so instead
    /// of vanishing on the press and looking dead when
    /// WhatsApp refuses.
    pub join_requests: Vec<(ChatId, SharedString, Option<bool>)>,
    /// How loud the other end plays, as the user set them.
    pub peer_loudness: Loudness,
    /// Whether the user hears the other end.
    pub listening: Listening,
    /// Whether the other end has their microphone on.
    pub peer_microphone: PeerMicrophone,
    /// How well the connection carries the call, once it is live.
    pub quality: Option<Quality>,
    /// The other end spoke in the last second.
    pub speaking: bool,
    /// The recording going, while it is: the red dot, clock and
    /// voice waveform every view draws, so it never records silently
    /// and the user can see both sides are really being heard.
    pub recording: Option<RecordingShown>,
}

/// A call recording as views show it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RecordingShown {
    /// How long it has been going, in seconds.
    pub seconds: u64,
    /// The microphone's level right now, as a share of full scale.
    pub microphone: f32,
    /// The other end's level right now, as a share of full scale.
    pub speaker: f32,
    /// Each side's recent peaks, oldest first: the scrolling
    /// waveform's bars beside each side's mark.
    pub microphone_wave: [f32; crate::recording::WAVE_BARS],
    pub speaker_wave: [f32; crate::recording::WAVE_BARS],
    /// Neither side has carried voice for a while: the recording
    /// may be capturing silence.
    pub silent: bool,
}

/// A call's video, as views show it.
#[derive(Debug, Clone)]
pub struct VideoShown {
    /// The other end's newest picture, while their camera is on.
    pub remote: Option<Arc<RenderImage>>,
    /// The camera's newest picture, while it is on.
    pub camera_picture: Option<Arc<RenderImage>>,
    /// The shared screen's newest picture, while it is shared.
    pub screen_picture: Option<Arc<RenderImage>>,
    pub camera: CameraState,
    /// Whether the screen is shared.
    pub sharing: Sharing,
}

impl VideoShown {
    /// What the user sends, as they see it small: the shared screen, else
    /// the camera.
    #[must_use]
    pub fn own_picture(&self) -> Option<Arc<RenderImage>> {
        self.screen_picture
            .clone()
            .or_else(|| self.camera_picture.clone())
    }
}

/// One person waiting to be let into the call (fix400).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct JoinRequest {
    pub(super) call_id: String,
    pub(super) creator: ChatId,
    pub(super) user: ChatId,
    /// The answer pressed, while it is being sent (fix425):
    /// the prompt stays, saying Approving/Declining, until
    /// WhatsApp accepts -- then it goes -- or refuses --
    /// then it asks again. Pressed twice is one answer.
    pub(super) answer: Option<bool>,
    /// Answers WhatsApp refused for this request (fix425):
    /// snapshot retries stop at [`ANSWER_ATTEMPTS`], so a
    /// generation that never settles cannot loop admits.
    pub(super) attempts: u8,
    /// When the organiser was last told aloud (fix425):
    /// unanswered for a minute is told again.
    pub(super) notified_at: Instant,
}

/// How many refused answers one join request retries on
/// later snapshots before only a fresh press tries again
/// (fix425).
pub(super) const ANSWER_ATTEMPTS: u8 = 3;

/// An approval request heard before the organiser joined
/// (fix410): who asks, which scheduled call (title, peer, link,
/// video as its Upcoming row names them, when matched), and
/// when it arrived, so a stale one can expire.
#[derive(Debug, Clone)]
pub(super) struct PendingApproval {
    pub(super) request: JoinRequest,
    pub(super) title: String,
    pub(super) peer: ChatId,
    pub(super) link: Option<String>,
    pub(super) video: bool,
    pub(super) at: Instant,
    /// The answer pressed (fix425), as on [`JoinRequest`]:
    /// the prompt says Approving/Declining while joining to
    /// admit, and asks again if that join ends unanswered.
    pub(super) answer: Option<bool>,
    /// When last told aloud (fix425), for the re-notify.
    pub(super) notified_at: Instant,
}

/// Somebody joined an approval-off scheduled call
/// (fix435): the notice carries Join now / Snooze 5 min /
/// Cancel in the system notification and in the calling
/// place, like Approve/Decline -- before, the banner had
/// no controls at all (Boss live).
#[derive(Debug, Clone)]
pub(super) struct JoinedNotice {
    pub(super) user: ChatId,
    pub(super) title: String,
    pub(super) peer: ChatId,
    pub(super) link: Option<String>,
    pub(super) link_token: Option<String>,
    pub(super) video: bool,
    pub(super) at: Instant,
    pub(super) snoozed_until: Option<Instant>,
}

/// The one call natizap is in, from placing or answering it until shortly
/// after it ends.
struct Call {
    /// Tells this call from the ones before it, whose news may still come.
    serial: u64,
    peer: ChatId,
    incoming: bool,
    phase: Phase,
    reached: Reached,
    muted: bool,
    /// Whether the user hears the other end.
    listening: Listening,
    /// Whether the other end has their microphone on.
    peer_microphone: PeerMicrophone,
    going: Going,
    /// The call's video, once it has some.
    video: Option<CallVideo>,
    /// The other end asks to turn the call into a video call.
    video_request: Option<VideoRequest>,
    /// Who waits to be let into this call (fix400), oldest
    /// first, each as the progress named them: the call, its
    /// organiser and the waiting user, which answering needs.
    join_requests: Vec<JoinRequest>,
    /// Answers pressed before the live handle landed
    /// (fix418): sent on the handle's generation the moment
    /// it does, instead of naming the poll/pre-join
    /// generation at press time and drawing a 404.
    queued_answers: Vec<(JoinRequest, bool)>,
    /// This call joined by its link's room (fix400), so a handle
    /// landing means admitted with media up, not still ringing.
    link_joined: bool,
    /// Who else the last roster snapshot had connected
    /// (fix432), and whether anyone else was ever connected
    /// in this call: the other end terminating leaves this
    /// account alone in the room, and no call-end ever
    /// comes for a room this account still sits in.
    roster_connected: HashSet<ChatId>,
    had_roster_other: bool,
    /// Decline was pressed on a waiting joiner in this call
    /// (fix432): once they terminate and nobody else is
    /// present or waiting, the call is over, not Calling.
    declined_joiner: bool,
    /// The microphone and speaker, open while the call is.
    audio: Option<CallAudio>,
    /// Live captions, while on.
    captions: Option<Captioning>,
    /// The recording going, while it is.
    recording: Option<RecordingGoing>,
    /// The recorded message being played to the caller, while this
    /// call was answered with it.
    message: Option<MessageGoing>,
    /// When it was placed or rang, in Unix seconds.
    at: i64,
    /// Ticks the call's clock while it is live.
    ticking: Option<Task<()>>,
    /// Judges the connection while the call is live.
    quality: QualityWatch,
    judged: Option<Quality>,
    /// The other end's voiced frames at the last look, and whether more
    /// came since.
    voiced: u64,
    speaking: bool,
    /// Takes the call off the screen once it ended.
    leaving: Option<Task<()>>,
}

/// How far a call got: the two need not come in order.
#[derive(Debug, Clone, Copy, Default)]
struct Reached {
    /// Someone picked up.
    answered: bool,
    /// Sound can flow.
    connected: bool,
}

/// Whether the call got going.
enum Going {
    /// Still being placed or answered.
    Starting,
    /// Hung up before it got going: it ends as soon as it does.
    Abandoned,
    Live(LiveCall),
}

impl Going {
    fn live(&self) -> Option<&LiveCall> {
        match self {
            Self::Live(live) => Some(live),
            Self::Starting | Self::Abandoned => None,
        }
    }
}

/// Calls: the one under way and the ones ringing.
pub struct CallDesk {
    protocol: Entity<Protocol>,
    log: Entity<CallLog>,
    rings: Vec<Ring>,
    call: Option<Call>,
    /// The serial the next call gets.
    serial: u64,
    /// The ringing sound, while something rings.
    ringer: Option<(Ringing, Task<()>)>,
    /// This desk's hold on the screen staying awake while a
    /// call rings or runs (fix442), let go as it ends.
    keep_awake: KeepAwake,
    /// Calls ringing whose ringtone the user silenced from the
    /// floating box, by call id: the box stays, the sound goes, and
    /// the next call rings as usual.
    silenced: HashSet<String>,
    /// The ringtone and devices chosen.
    choices: Choices,
    /// Where the choices are kept.
    settings: PathBuf,
    /// A ringtone being tried in the settings.
    preview: Option<Task<()>>,
    /// The sound of the last call ending, while it plays.
    farewell: Option<Task<()>>,
    /// The chime of the newest approval request (fix406),
    /// while it plays.
    approval_chime: Option<Task<()>>,
    /// Approval requests heard before joining (fix410), oldest
    /// first, shown in the call bar with Approve/Decline.
    pending_approvals: Vec<PendingApproval>,
    /// Joined-meeting notices awaiting Join/Snooze/Cancel
    /// (fix435), oldest first.
    joined_notices: Vec<JoinedNotice>,
    /// Answers chosen before joining (fix410): applied the
    /// moment the join's own snapshot names that user, since
    /// admitting needs the live call's generation.
    auto_answers: Vec<(ChatId, bool)>,
    /// Who the last waiting poll named, per scheduled call
    /// (fix417), so a request is told once and its going is
    /// told too. Keyed by link token, never logged.
    polled_waiting: HashMap<String, HashSet<ChatId>>,
    /// How the call shows in the main window.
    arrangement: Arrangement,
    /// Keeps a loudness the user set, once it rests.
    keeping: Option<Task<()>>,
    /// While Do Not Disturb holds, every address of the chats whose calls
    /// still ring.
    hush: Option<HashSet<ChatId>>,
    /// The speech model captions are written down with.
    speech: SpeechModel,
    /// The models captions are translated with.
    translation: TranslationModels,
    /// A download for captions the user is asked to agree to.
    caption_question: Option<CaptionQuestion>,
    /// The recording consent note being asked, if any.
    record_question: Option<RecordQuestion>,
    /// Why recording could not start, shown instead of closing.
    record_error: Option<String>,
    /// The announcement written in the consent note; empty sends
    /// the usual words.
    announcement: Entity<natizap_ui::TextInput>,
    /// Where downloads go and the account's number, as the binary
    /// tells it, for recordings to land beside them.
    download_home: Option<(PathBuf, String)>,
    _tasks: [Task<()>; 4],
}

impl std::fmt::Debug for CallDesk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CallDesk")
            .field("rings", &self.rings)
            .field("in_call", &self.call.is_some())
            .finish_non_exhaustive()
    }
}

impl EventEmitter<CallRang> for CallDesk {}
impl EventEmitter<RingMessageRequested> for CallDesk {}
impl EventEmitter<RecordingAnnounced> for CallDesk {}

impl CallDesk {
    /// Takes calls through `protocol`, filing the ones made or answered
    /// here in `log`, ringing with the ringtone chosen in the file at
    /// `settings`; live captions use the speech and translation models
    /// kept in `models`.
    pub fn new(
        protocol: Entity<Protocol>,
        log: Entity<CallLog>,
        settings: PathBuf,
        models: &Path,
        cx: &mut Context<Self>,
    ) -> Self {
        let announcement_words = {
            use natizap_ui::Tr as _;
            cx.tr(recording::ANNOUNCEMENT).to_owned()
        };
        let events = protocol.read(cx).subscribe(Rings::EVENTS);
        let hearing = cx.spawn(async move |this, cx| {
            while let Ok(event) = events.recv().await {
                let Some(change) = Rings.hear(&event) else {
                    continue;
                };
                if this.update(cx, |desk, cx| desk.ring(change, cx)).is_err() {
                    break;
                }
            }
        });
        // Approval requests before joining (fix410): the phone
        // notifies the organiser who has not joined yet; the app
        // heard nothing, because its waiting pump only existed
        // inside a join. This hears them always.
        let approvals = protocol.read(cx).approval_requests(cx);
        let approving = cx.spawn(async move |this, cx| {
            while let Ok(request) = approvals.recv().await {
                if this
                    .update(cx, |desk, cx| desk.approval_heard(request, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        // Approval requests before joining, polled (fix417):
        // WhatsApp pushes no waiting snapshot to an organiser
        // who has not joined -- fix416's guard stood and the
        // phone notified, but the app heard nothing until the
        // organiser joined. So while an approval call's window
        // is near and no call is under way, ask who waits
        // every ten seconds and feed the same prompt.
        let polling = cx.spawn(async move |this, cx| {
            loop {
                let Ok((delay, targets)) = this.update(cx, |desk, cx| {
                    desk.renotify_waiting(cx);
                    desk.poll_targets(cx)
                }) else {
                    break;
                };
                for (link, video, approval) in targets {
                    // fix425: each poll join starts only if
                    // still unjoined at that moment. Creating
                    // every poll task up front started their
                    // low-level joins even when the organiser
                    // joined meanwhile, churning the
                    // generation under the facade join --
                    // unauthorized snapshots, nack 404 @call.
                    let started = this.update(cx, |desk, cx| {
                        if desk.call.is_some() {
                            None
                        } else {
                            Some(desk.protocol.read(cx).poll_waiting(link, video, approval, cx))
                        }
                    });
                    let Ok(started) = started else { return };
                    let Some(task) = started else { continue };
                    if let Ok(Some(poll)) = task.await
                        && this
                            .update(cx, |desk, cx| desk.approval_polled(poll, cx))
                            .is_err()
                    {
                        return;
                    }
                }
                cx.background_executor().timer(delay).await;
            }
        });
        let reading = settings.clone();
        let loading = cx.spawn(async move |this, cx| {
            let choices = cx
                .background_spawn(async move { Choices::read(&reading) })
                .await;
            let _ = this.update(cx, |desk, cx| {
                desk.arrangement.sized_as(&choices);
                desk.choices = choices;
                cx.notify();
            });
        });
        Self {
            protocol,
            log,
            rings: Vec::new(),
            call: None,
            serial: 0,
            ringer: None,
            keep_awake: KeepAwake::default(),
            silenced: HashSet::new(),
            hush: None,
            choices: Choices::default(),
            settings,
            preview: None,
            farewell: None,
            approval_chime: None,
            pending_approvals: Vec::new(),
            joined_notices: Vec::new(),
            auto_answers: Vec::new(),
            polled_waiting: HashMap::new(),
            arrangement: Arrangement::default(),
            keeping: None,
            speech: SpeechModel::in_dir(models),
            translation: TranslationModels::in_dir(&models.join("translation")),
            caption_question: None,
            record_question: None,
            record_error: None,
            announcement: cx.new(|cx| natizap_ui::TextInput::new(announcement_words, cx)),
            download_home: None,
            _tasks: [hearing, loading, approving, polling],
        }
    }

    /// What calls coming in ring with.
    #[must_use]
    pub fn ringtone(&self) -> Ringtone {
        self.choices.ringtone
    }

    /// The language live captions listen in, by exact code.
    #[must_use]
    pub fn captions_language(&self) -> CaptionsLanguage {
        self.choices.captions_language
    }

    /// Listens to captions in `language` from the next time they start,
    /// keeping the choice.
    pub fn set_captions_language(&mut self, language: CaptionsLanguage, cx: &mut Context<Self>) {
        self.choices.captions_language = language;
        self.choices.write(self.settings.clone(), cx);
        cx.notify();
    }

    /// The user's own ringtone file, when one is chosen instead
    /// of a built-in ringtone.
    #[must_use]
    pub fn ringtone_file(&self) -> Option<&std::path::Path> {
        self.choices.ringtone_file.as_deref()
    }

    /// The devices calls use.
    #[must_use]
    pub fn devices(&self) -> &CallDevices {
        &self.choices.devices
    }

    /// Uses the device `key` names, or the system's own for `None`, as the
    /// `kind` of device calls use from now on, the call under way included.
    pub fn set_device(&mut self, kind: DeviceKind, key: Option<String>, cx: &mut Context<Self>) {
        let devices = &mut self.choices.devices;
        match kind {
            DeviceKind::Microphone => devices.microphone = key,
            DeviceKind::Speaker => devices.speaker = key,
            DeviceKind::Camera => devices.camera = key,
        }
        self.choices.write(self.settings.clone(), cx);
        let devices = self.choices.devices.clone();
        if let Some(call) = self.call.as_mut() {
            match kind {
                DeviceKind::Microphone | DeviceKind::Speaker => {
                    if let Some(audio) = call.audio.as_mut()
                        && let Err(error) = audio.switch(&devices)
                    {
                        tracing::warn!(%error, "the call keeps the devices it had");
                    }
                }
                DeviceKind::Camera => self.reopen_camera(cx),
            }
        }
        cx.notify();
    }

    /// Rings with `ringtone` from now on, keeping the choice and playing
    /// it once to hear.
    pub fn set_ringtone(&mut self, ringtone: Ringtone, cx: &mut Context<Self>) {
        self.choices.ringtone = ringtone;
        self.choices.ringtone_file = None;
        self.choices.write(self.settings.clone(), cx);
        self.preview = Some(Ringing::Incoming(ringtone).play_once(cx));
        self.update_ringer(cx);
        cx.notify();
    }

    /// Rings with the user's own sound `file` from now on (or back
    /// to the built-in ringtone with `None`), keeping the choice
    /// and playing it once to hear.
    pub fn set_ringtone_file(&mut self, file: Option<std::path::PathBuf>, cx: &mut Context<Self>) {
        self.choices.ringtone_file = file.clone();
        self.choices.write(self.settings.clone(), cx);
        self.preview = Some(match file {
            Some(file) => Ringing::IncomingFile(file).play_once(cx),
            None => Ringing::Incoming(self.choices.ringtone).play_once(cx),
        });
        self.update_ringer(cx);
        cx.notify();
    }

    /// The call under way, or just ended.
    #[must_use]
    pub fn call(&self, cx: &gpui::App) -> Option<CallShown> {
        let call = self.call.as_ref()?;
        Some(CallShown {
            peer: call.peer.clone(),
            // A stored broadcast/calendar peer (fix421) still
            // joins by link, but the pill/stage/bar name the
            // scheduled call, never the raw list address.
            title: if call.peer.is_conversation() {
                self.log.read(cx).title(&call.peer)
            } else if call.link_joined {
                "Scheduled call".to_owned().into()
            } else {
                "Unknown contact".to_owned().into()
            },
            phase: call.phase.clone(),
            muted: call.muted,
            video: call.video.as_ref().map(|video| VideoShown {
                remote: video
                    .peer_on
                    .then(|| video.remote.read(cx).image())
                    .flatten(),
                // A picture only while its source is on: a preview
                // left from a stopped camera or share is never shown
                // again while the next one is being chosen.
                camera_picture: matches!(video.camera, CameraState::On | CameraState::Opening)
                    .then(|| {
                        video
                            .preview
                            .as_ref()
                            .and_then(|preview| preview.read(cx).image())
                    })
                    .flatten(),
                screen_picture: (video.sharing == Sharing::On)
                    .then(|| {
                        video
                            .shared_preview
                            .as_ref()
                            .and_then(|preview| preview.read(cx).image())
                    })
                    .flatten(),
                camera: video.camera,
                sharing: video.sharing,
            }),
            video_requested: call.video_request.is_some(),
            join_requests: call
                .join_requests
                .iter()
                .map(|request| {
                    (
                        request.user.clone(),
                        self.log.read(cx).title(&request.user),
                        request.answer,
                    )
                })
                .collect(),
            peer_loudness: self.peer_loudness(),
            listening: call.listening,
            peer_microphone: call.peer_microphone,
            quality: call.judged,
            speaking: call.speaking,
            recording: self.recording_shown(),
        })
    }

    /// The call ringing longest, to answer or decline.
    #[must_use]
    pub fn ringing(&self) -> Option<&Ring> {
        self.rings.first()
    }

    /// What `chat` is called.
    #[must_use]
    pub fn title(&self, chat: &ChatId, cx: &gpui::App) -> SharedString {
        self.log.read(cx).title(chat)
    }

    /// Calls `peer`, with the camera on for a `video` call, unless a call
    /// is under way already.
    pub fn place(&mut self, peer: ChatId, video: bool, cx: &mut Context<Self>) {
        if self.call.is_some() {
            return;
        }
        let at = now();
        let (video, ends) = if video {
            Self::video_for_call(cx).unzip()
        } else {
            (None, None)
        };
        let call = NewCall {
            peer,
            at,
            video,
            begin: Begin::Place(ends),
            message: None,
        };
        self.start(call, cx);
    }

    /// Joins the scheduled call at `link` (fix382), shown and filed
    /// under `peer`, the chat its invitation is in, with the camera
    /// on for a `video` call, unless a call is under way already.
    /// With `approval` (fix400) joiners wait to be let in: the
    /// call starts in its link's room, nobody rings, and who
    /// asks to join is shown for approval.
    pub fn join_link(
        &mut self,
        peer: ChatId,
        link: String,
        video: bool,
        approval: bool,
        cx: &mut Context<Self>,
    ) {
        if self.call.is_some() {
            return;
        }
        // The link names the call's kind (fix390); the row's or
        // card's word can disagree with it, and joining a video
        // link as voice (or the reverse) is refused by the
        // library while the window calls members in silence.
        let video = if link.contains("/video/") {
            true
        } else if link.contains("/voice/") || link.contains("/audio/") {
            false
        } else {
            video
        };
        let at = now();
        let (video, ends) = if video {
            Self::video_for_call(cx).unzip()
        } else {
            (None, None)
        };
        let call = NewCall {
            peer,
            at,
            video,
            begin: Begin::JoinLink(link, approval, ends),
            message: None,
        };
        self.start(call, cx);
    }

    /// Answers the call ringing longest. A call under way ends first.
    pub fn answer(&mut self, cx: &mut Context<Self>) {
        let Some(ring) = self.rings.first().cloned() else {
            return;
        };
        self.answer_ring(ring, None, cx);
    }

    /// Answers `ring`, playing `message` to the caller in place of
    /// the microphone and hanging up after it when there is one
    /// (the camera stays off then, whatever rang).
    pub(super) fn answer_ring(
        &mut self,
        ring: Ring,
        message: Option<Vec<i16>>,
        cx: &mut Context<Self>,
    ) {
        self.rings.retain(|other| other.id != ring.id);
        Self::dismiss_notification(&ring, cx);
        // One call at a time: the one under way ends, filed as it should.
        self.hang_up(cx);
        self.call = None;
        self.arrangement.full_screen = false;
        // A video call is answered with the camera on, as the phone does.
        let (video, ends) = if ring.video && message.is_none() {
            Self::video_for_call(cx).unzip()
        } else {
            (None, None)
        };
        let call = NewCall {
            // A group call is filed and shown as the group's.
            peer: ring.group.clone().unwrap_or_else(|| ring.caller.clone()),
            at: ring.at,
            video,
            begin: Begin::Answer(ring, ends),
            message,
        };
        self.start(call, cx);
    }

    /// Turns down the call ringing longest.
    pub fn decline(&mut self, cx: &mut Context<Self>) {
        if let Some(ring) = self.rings.first().cloned() {
            self.decline_ring(&ring.id, cx);
        }
    }

    /// Turns down the ringing call `id`, and no other: a reply sent
    /// for a call that already stopped ringing must not decline the
    /// next one. Whether it was still ringing.
    pub fn decline_ring(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let Some(ring) = self.rings.iter().find(|ring| ring.id == id).cloned() else {
            return false;
        };
        self.rings.retain(|other| other.id != ring.id);
        Self::dismiss_notification(&ring, cx);
        let declined = self.protocol.read(cx).decline_call(&ring, cx);
        logged(declined, "could not decline the call", cx);
        self.update_ringer(cx);
        cx.notify();
        true
    }

    /// Ends the call under way.
    pub fn hang_up(&mut self, cx: &mut Context<Self>) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        if matches!(call.phase, Phase::Ended(_)) {
            return;
        }
        let end = if call.reached.answered {
            CallEnd::Finished
        } else {
            CallEnd::Unanswered
        };
        match call.going.live().cloned() {
            Some(live) => {
                let hung_up = self.protocol.read(cx).hang_up(&live, cx);
                logged(hung_up, "could not tell the other end the call ended", cx);
            }
            // It ends as soon as it gets going.
            None => call.going = Going::Abandoned,
        }
        let serial = call.serial;
        self.finish(serial, &end, cx);
    }

    /// Silences the microphone, or lets it be heard again.
    pub fn toggle_muted(&mut self, cx: &mut Context<Self>) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        // While the recorded message plays, muting would silence
        // it for the caller; the call hangs up by itself anyway.
        if call.message.is_some() {
            return;
        }
        call.muted = !call.muted;
        if let Some(live) = call.going.live() {
            let told = live.set_muted(call.muted, cx);
            logged(told, "could not tell the other end of the microphone", cx);
        }
        cx.notify();
    }

    /// Scheduled approval calls to poll for waiting joiners
    /// (fix417), and how long until the next round (fix425):
    /// own Upcoming rows with approval on and a link, any
    /// time before they end -- the old hour-before-start
    /// window missed an invitee joining 63 minutes early
    /// (Boss, Dec 29: in the waiting room from 10:12 for an
    /// 11:15 call, no notification at all). Approval-off
    /// rows poll the same any-time window (fix433): the
    /// fifteen-minute window fix430 chose missed an invitee
    /// joining a meeting still three quarters of an hour
    /// off, which is exactly how Boss tests them -- far
    /// rows poll slowly (poll_delay), near rows fast. Only
    /// while no call is under way -- joined, the call's
    /// own roster tells who joins (fix432/433) and polling
    /// would double it. Soonest five, as Upcoming orders
    /// them: three let a fourth meeting's join go unseen.
    fn poll_targets(&self, cx: &mut Context<Self>) -> (Duration, Vec<(String, bool, bool)>) {
        if self.call.is_some() {
            return (poll_delay(0, &[], true), Vec::new());
        }
        let now = chrono::Local::now().timestamp();
        let mut starts = Vec::new();
        let targets: Vec<(String, bool, bool)> = self
            .log
            .read(cx)
            .upcoming()
            .into_iter()
            .filter_map(|call| {
                let scheduled = call.scheduled.as_ref()?;
                // fix430/433: approval-off own meetings
                // poll too, any time before they end -- a
                // user joining one gave the organiser no
                // notification at all (Boss live), and the
                // fifteen-minute window still missed early
                // joiners. Only own rows, not incoming.
                if call.incoming {
                    return None;
                }
                let link = scheduled.join_link.clone()?;
                starts.push(call.at);
                Some((link, call.video, scheduled.approval_required))
            })
            .take(5)
            .collect();
        starts.truncate(targets.len());
        (poll_delay(now, &starts, false), targets)
    }

    /// Tells the organiser again about a request unanswered
    /// for a minute (fix425), before joining or in the call:
    /// one banner missed from the tray was the whole
    /// notification, and the invitee waited unheard. A
    /// pressed answer is not re-told; it is being sent.
    fn renotify_waiting(&mut self, cx: &mut Context<Self>) {
        // fix435: a snoozed joined notice tells again after
        // five minutes, only if that user is still in the
        // meeting -- still named by the poll, or connected
        // in the call under way. Gone, it drops silently.
        let now = Instant::now();
        let mut again: Vec<JoinedNotice> = Vec::new();
        self.joined_notices.retain_mut(|notice| {
            let Some(until) = notice.snoozed_until else {
                return true;
            };
            if until > now {
                return true;
            }
            let present = match &notice.link_token {
                Some(token) => self
                    .polled_waiting
                    .get(token)
                    .is_some_and(|users| users.contains(&notice.user)),
                None => self.call.as_ref().is_some_and(|call| {
                    call.roster_connected.contains(&notice.user)
                }),
            };
            if present {
                notice.snoozed_until = None;
                again.push(notice.clone());
                true
            } else {
                false
            }
        });
        for notice in again {
            natizap_ui::log_note(
                "scheduled call: joined notice snooze over, still present; telling again",
            );
            self.notify_joined(&notice.user, &notice.peer, Some(&notice.title), cx);
        }
        let due = Duration::from_secs(60);
        let mut tell: Vec<(ChatId, ChatId, Option<String>)> = Vec::new();
        // fix429: a pressed answer WhatsApp accepted on the
        // wire but never acted on -- the invitee still sat
        // "waiting for approval" under an Approving prompt
        // forever (Boss live). Fifteen seconds with the user
        // still waiting is a timeout: send the same answer
        // again, under the attempt cap, then ask again.
        let mut retries: Vec<(JoinRequest, bool)> = Vec::new();
        if let Some(call) = self.call.as_mut() {
            let peer = call.peer.clone();
            for request in &mut call.join_requests {
                if request.answer.is_none() && request.notified_at.elapsed() >= due {
                    request.notified_at = Instant::now();
                    tell.push((request.user.clone(), peer.clone(), None));
                } else if let Some(admit) = request.answer
                    && request.notified_at.elapsed() >= Duration::from_secs(15)
                {
                    request.notified_at = Instant::now();
                    if request.attempts < ANSWER_ATTEMPTS {
                        request.attempts += 1;
                        natizap_ui::log_note(&format!(
                            "scheduled call waiting room: answer timeout attempt={} admit={admit}; retrying",
                            request.attempts
                        ));
                        retries.push((request.clone(), admit));
                    } else {
                        request.answer = None;
                        natizap_ui::log_note(
                            "scheduled call waiting room: answer timeout, attempts spent; the request is shown again",
                        );
                        tell.push((request.user.clone(), peer.clone(), None));
                    }
                }
            }
        } else {
            for pending in &mut self.pending_approvals {
                if pending.answer.is_none() && pending.notified_at.elapsed() >= due {
                    pending.notified_at = Instant::now();
                    tell.push((
                        pending.request.user.clone(),
                        pending.peer.clone(),
                        Some(pending.title.clone()),
                    ));
                } else if pending.answer.is_some()
                    && pending.notified_at.elapsed() >= due
                {
                    // fix429: pressed before joining, the join
                    // never named this user; ask again instead
                    // of Approving forever.
                    pending.answer = None;
                    pending.notified_at = Instant::now();
                    natizap_ui::log_note(
                        "scheduled call waiting room: answer before joining timeout; the request is shown again",
                    );
                    tell.push((
                        pending.request.user.clone(),
                        pending.peer.clone(),
                        Some(pending.title.clone()),
                    ));
                }
            }
        }
        for (request, admit) in retries {
            self.send_answer(request, admit, cx);
        }
        if tell.is_empty() {
            return;
        }
        natizap_ui::log_note(&format!(
            "scheduled call waiting room: approval request re-notified waiting={}",
            tell.len()
        ));
        for (user, peer, title) in tell {
            self.notify_join_request(&user, &peer, title.as_deref(), cx);
        }
        cx.notify();
    }

    /// Banner and chime for one waiting request (fix406,
    /// shared fix425): the prompt in the bar/stage is
    /// invisible from the tray or another window, which is
    /// where the organiser missed it. Do Not Disturb still
    /// wins, as for a ringing call.
    pub(super) fn notify_join_request(
        &mut self,
        user: &ChatId,
        peer: &ChatId,
        title: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let aloud = self
            .hush
            .as_ref()
            .is_none_or(|allowed| allowed.contains(user) || allowed.contains(peer));
        if !aloud {
            return;
        }
        use natizap_ui::Tr as _;
        let name = self.title(user, cx);
        let heading = match title {
            Some(title) => natizap_ui::fill(
                cx.tr("{name} wants to join {title}"),
                &[("name", &name), ("title", title)],
            ),
            None => natizap_ui::fill(cx.tr("{name} wants to join"), &[("name", &name)]),
        };
        cx.show_system_notification(SystemNotification {
            tag: format!("join-request:{}", user.as_str()).into(),
            title: heading.into(),
            body: cx.tr("Approve or decline in YAYAChats").into(),
            actions: Vec::new(),
        });
        self.approval_chime = Some(Ringing::Incoming(self.choices.ringtone).play_once(cx));
    }

    /// Banner and chime that `user` joined an approval-off
    /// scheduled call (fix430), organiser joined or not.
    pub(super) fn notify_joined(
        &mut self,
        user: &ChatId,
        peer: &ChatId,
        title: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let aloud = self
            .hush
            .as_ref()
            .is_none_or(|allowed| allowed.contains(user) || allowed.contains(peer));
        if !aloud {
            return;
        }
        use natizap_ui::Tr as _;
        let name = self.title(user, cx);
        let heading = match title {
            Some(title) => natizap_ui::fill(
                cx.tr("{name} joined {title}"),
                &[("name", &name), ("title", title)],
            ),
            None => natizap_ui::fill(cx.tr("{name} joined"), &[("name", &name)]),
        };
        cx.show_system_notification(SystemNotification {
            tag: format!("joined:{}", user.as_str()).into(),
            title: heading.into(),
            body: cx.tr("Join now, snooze 5 min, or cancel").into(),
            // fix435: controls on the notification itself,
            // not only in the app.
            actions: vec![
                SystemNotificationAction {
                    id: "join-now".into(),
                    label: cx.tr("Join now").into(),
                },
                SystemNotificationAction {
                    id: "snooze-5".into(),
                    label: cx.tr("Snooze 5 min").into(),
                },
                SystemNotificationAction {
                    id: "cancel".into(),
                    label: cx.tr("Cancel").into(),
                },
            ],
        });
        self.approval_chime = Some(Ringing::Incoming(self.choices.ringtone).play_once(cx));
        cx.notify();
    }

    /// Files a joined-meeting notice (fix435) and tells the
    /// organiser: banner with controls, plus the prompt in
    /// the calling place until Join/Snooze/Cancel.
    pub(super) fn joined_notice(&mut self, notice: JoinedNotice, cx: &mut Context<Self>) {
        self.joined_notices
            .retain(|old| old.at.elapsed() < Duration::from_secs(3600));
        if self
            .joined_notices
            .iter()
            .any(|old| old.user == notice.user && old.link == notice.link)
        {
            return;
        }
        let (user, peer, title) = (
            notice.user.clone(),
            notice.peer.clone(),
            notice.title.clone(),
        );
        self.joined_notices.push(notice);
        self.notify_joined(&user, &peer, Some(&title), cx);
        cx.notify();
    }

    /// The oldest joined notice not snoozed (fix435), for
    /// the calling place prompt.
    #[must_use]
    pub fn joined_prompt(
        &self,
        cx: &gpui::App,
    ) -> Option<(ChatId, SharedString, String, usize)> {
        let now = Instant::now();
        let shown: Vec<&JoinedNotice> = self
            .joined_notices
            .iter()
            .filter(|notice| notice.snoozed_until.is_none_or(|until| until <= now))
            .collect();
        let first = shown.first()?;
        Some((
            first.user.clone(),
            self.title(&first.user, cx),
            first.title.clone(),
            shown.len() - 1,
        ))
    }

    /// Join now pressed (fix435): joins the meeting; already
    /// in it, just clears the notice.
    pub fn join_joined_notice(&mut self, user: &ChatId, cx: &mut Context<Self>) {
        let Some(at) = self
            .joined_notices
            .iter()
            .position(|notice| &notice.user == user)
        else {
            return;
        };
        let notice = self.joined_notices.remove(at);
        drop(cx.dismiss_system_notification(&format!("joined:{}", user.as_str())));
        natizap_ui::log_note("scheduled call: joined notice Join now pressed");
        if self.call.is_none()
            && let Some(link) = notice.link
        {
            self.join_link(notice.peer, link, notice.video, false, cx);
        }
        cx.notify();
    }

    /// Snooze 5 min pressed (fix435): prompt and banner go
    /// quiet; renotify_waiting tells again in five minutes
    /// if the user is still in the meeting.
    pub fn snooze_joined_notice(&mut self, user: &ChatId, cx: &mut Context<Self>) {
        if let Some(notice) = self
            .joined_notices
            .iter_mut()
            .find(|notice| &notice.user == user)
        {
            notice.snoozed_until = Some(Instant::now() + Duration::from_secs(300));
            drop(cx.dismiss_system_notification(&format!("joined:{}", user.as_str())));
            natizap_ui::log_note("scheduled call: joined notice snoozed 5 min");
            cx.notify();
        }
    }

    /// Cancel pressed (fix435): dismiss only, nobody is
    /// removed from the meeting.
    pub fn cancel_joined_notice(&mut self, user: &ChatId, cx: &mut Context<Self>) {
        let before = self.joined_notices.len();
        self.joined_notices.retain(|notice| &notice.user != user);
        if self.joined_notices.len() != before {
            drop(cx.dismiss_system_notification(&format!("joined:{}", user.as_str())));
            natizap_ui::log_note("scheduled call: joined notice cancelled");
            cx.notify();
        }
    }

    /// A control pressed on the system notification
    /// (fix435); pressing the body joins now.
    pub fn joined_notice_action(
        &mut self,
        user: &ChatId,
        action: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        match action {
            Some("snooze-5") => self.snooze_joined_notice(user, cx),
            Some("cancel") => self.cancel_joined_notice(user, cx),
            _ => self.join_joined_notice(user, cx),
        }
    }

    /// A waiting poll's answer (fix417): new waiters go to
    /// the same banner/prompt a pushed request would, gone
    /// waiters clear it, and nobody already answered before
    /// joining is asked about twice. No auto-admit: Approve
    /// and Decline stay presses.
    fn approval_polled(&mut self, poll: WaitingPoll, cx: &mut Context<Self>) {
        // A poll already in flight when the organiser joined
        // (fix418) must not land on the live call: its
        // low-level join churned the generation under the
        // facade join, snapshots came back rejected from an
        // unauthorized sender, and answers pressed in that
        // window drew a nack 404 @call. The joined call's
        // own pump owns the prompt from here.
        if self.call.is_some() {
            return;
        }
        let now: HashSet<ChatId> = poll.users.iter().cloned().collect();
        let before = self
            .polled_waiting
            .entry(poll.link_token.clone())
            .or_default();
        if *before != now {
            natizap_ui::log_note(&format!(
                "scheduled call waiting room: poll waiting={} organiser_joined=false",
                now.len()
            ));
        }
        let fresh: Vec<ChatId> = now.difference(before).cloned().collect();
        let gone: Vec<ChatId> = before.difference(&now).cloned().collect();
        *before = now;
        for user in fresh {
            if !poll.approval_required {
                // fix430: already in the room; notify, never
                // prompt for approval nobody chose.
                let matched = self.log.read(cx).upcoming().into_iter().find(|call| {
                    call.scheduled.as_ref().is_some_and(|scheduled| {
                        scheduled
                            .join_link
                            .as_ref()
                            .is_some_and(|link| link.contains(&poll.link_token))
                    })
                });
                let (title, peer, link, video) = match matched {
                    Some(call) => (
                        call.scheduled
                            .as_ref()
                            .map(|scheduled| scheduled.title.clone())
                            .filter(|title| !title.is_empty())
                            .unwrap_or_else(|| "Scheduled call".to_owned()),
                        call.group.clone().unwrap_or(call.peer.clone()),
                        call.scheduled
                            .as_ref()
                            .and_then(|scheduled| scheduled.join_link.clone()),
                        call.video,
                    ),
                    None => ("Scheduled call".to_owned(), poll.creator.clone(), None, true),
                };
                natizap_ui::log_note(
                    "scheduled call: participant joined approval=false organiser_joined=false",
                );
                self.joined_notice(
                    JoinedNotice {
                        user,
                        title,
                        peer,
                        link,
                        link_token: Some(poll.link_token.clone()),
                        video,
                        at: Instant::now(),
                        snoozed_until: None,
                    },
                    cx,
                );
                continue;
            }
            if self
                .auto_answers
                .iter()
                .any(|(answered, _)| answered == &user)
            {
                continue;
            }
            self.approval_heard(
                ApprovalRequest::Requested {
                    call_id: poll.call_id.clone(),
                    creator: poll.creator.clone(),
                    user,
                    link_token: poll.link_token.clone(),
                },
                cx,
            );
        }
        if poll.approval_required {
            for user in gone {
                self.approval_heard(ApprovalRequest::Gone { user }, cx);
            }
        }
    }

    /// An approval request heard outside a joined call
    /// (fix410). While a call is under way its own pump prompts
    /// (fix406) and this stays silent, so one request is one
    /// banner. Before joining: banner, chime and a pending
    /// prompt in the call bar, matched to its Upcoming row by
    /// the link token so Approve can join that call.
    fn approval_heard(&mut self, heard: ApprovalRequest, cx: &mut Context<Self>) {
        // Stale requests expire: nobody waits ten minutes.
        self.pending_approvals
            .retain(|pending| pending.at.elapsed() < Duration::from_secs(600));
        match heard {
            // fix416: decisive snapshot log, organiser match
            // or not, joined or not.
            ApprovalRequest::Snapshot {
                source,
                enabled,
                is_admin,
                creator_own,
                users,
                organiser,
            } => {
                natizap_ui::log_note(&format!(
                    "scheduled call waiting room: snapshot source={source} \
                     enabled={enabled} is_admin={is_admin} creator_own={creator_own} \
                     users={users} organiser={organiser} organiser_joined={}",
                    self.call.is_some()
                ));
            }
            ApprovalRequest::Requested {
                call_id,
                creator,
                user,
                link_token,
            } => {
                if self.call.is_some()
                    || self
                        .pending_approvals
                        .iter()
                        .any(|pending| pending.request.user == user)
                {
                    // fix416: a suppressed request is logged,
                    // never silent -- in-call prompt is the
                    // join pump's, duplicate is one request.
                    natizap_ui::log_note(&format!(
                        "scheduled call waiting room: approval request suppressed \
                         in_call={} duplicate={}",
                        self.call.is_some(),
                        self.pending_approvals
                            .iter()
                            .any(|pending| pending.request.user == user)
                    ));
                    return;
                }
                // fix425: matched by the link alone. The
                // row's approval flag is this account's local
                // memory of choosing it; a row rebuilt from
                // the phone's record can lose it, and then
                // Approve had no link to join by and answered
                // directly on a stale generation (nack 404).
                // A waiting snapshot naming this account
                // organiser is itself the word approval is on.
                let matched = self.log.read(cx).upcoming().into_iter().find(|call| {
                    call.scheduled.as_ref().is_some_and(|scheduled| {
                        scheduled
                            .join_link
                            .as_ref()
                            .is_some_and(|link| link.contains(&link_token))
                    })
                });
                let (title, peer, link, video) = match matched {
                    Some(call) => {
                        let scheduled = call.scheduled.clone().expect("matched row is scheduled");
                        (
                            if scheduled.title.is_empty() {
                                "Scheduled call".to_owned()
                            } else {
                                scheduled.title
                            },
                            call.group.clone().unwrap_or(call.peer.clone()),
                            scheduled.join_link,
                            call.video,
                        )
                    }
                    None => ("Scheduled call".to_owned(), creator.clone(), None, true),
                };
                self.pending_approvals.push(PendingApproval {
                    request: JoinRequest {
                        call_id,
                        creator,
                        user: user.clone(),
                        answer: None,
                        attempts: 0,
                        notified_at: Instant::now(),
                    },
                    title: title.clone(),
                    peer: peer.clone(),
                    link,
                    video,
                    at: Instant::now(),
                    answer: None,
                    notified_at: Instant::now(),
                });
                let waiting = self.pending_approvals.len();
                natizap_ui::log_note(&format!(
                    "scheduled call waiting room: approval request received                      waiting={waiting} organiser_joined=false"
                ));
                self.notify_join_request(&user, &peer, Some(&title), cx);
                cx.notify();
            }
            ApprovalRequest::Gone { user } => {
                self.pending_approvals
                    .retain(|pending| pending.request.user != user);
                drop(cx.dismiss_system_notification(&format!("join-request:{}", user.as_str())));
                cx.notify();
            }
        }
    }

    /// The oldest approval request waiting before joining
    /// (fix410): who asks, their name, the call's title and how
    /// many more wait, for the call bar's prompt.
    #[must_use]
    pub fn pending_approval(
        &self,
        cx: &gpui::App,
    ) -> Option<(ChatId, SharedString, String, usize, Option<bool>)> {
        let first = self.pending_approvals.first()?;
        Some((
            first.request.user.clone(),
            self.title(&first.request.user, cx),
            first.title.clone(),
            self.pending_approvals.len() - 1,
            first.answer,
        ))
    }

    /// Approves `user` before joining (fix410): joins the
    /// scheduled call and admits them the moment its snapshot
    /// names them -- admitting needs the live call, which is
    /// why the organiser saw the request only after joining.
    pub fn approve_pending(&mut self, user: &ChatId, cx: &mut Context<Self>) {
        self.answer_pending(user, true, cx);
    }

    /// Declines `user` before joining (fix410), the same way.
    pub fn decline_pending(&mut self, user: &ChatId, cx: &mut Context<Self>) {
        self.answer_pending(user, false, cx);
    }

    fn answer_pending(&mut self, user: &ChatId, admit: bool, cx: &mut Context<Self>) {
        // fix425: a press while a call is under way cannot
        // join to admit; leave the prompt asking instead of
        // marking it Approving for a join that never starts.
        if self.call.is_some() {
            natizap_ui::log_note(
                "scheduled call waiting room: approval press held, a call is under way",
            );
            return;
        }
        let Some(at) = self
            .pending_approvals
            .iter()
            .position(|pending| &pending.request.user == user)
        else {
            return;
        };
        if self.pending_approvals[at].answer.is_some() {
            return;
        }
        // fix425: marked, not removed. The prompt says
        // Approving/Declining while joining to admit; it
        // goes when the join's snapshot lands the answer,
        // and asks again if that join ends unanswered --
        // before, the prompt vanished on the press and a
        // refusal looked like Approve doing nothing.
        self.pending_approvals[at].answer = Some(admit);
        self.pending_approvals[at].notified_at = Instant::now();
        let pending = self.pending_approvals[at].clone();
        drop(cx.dismiss_system_notification(&format!(
            "join-request:{}",
            pending.request.user.as_str()
        )));
        natizap_ui::log_note(if admit {
            "scheduled call waiting room: approval request approved before joining; joining to admit"
        } else {
            "scheduled call waiting room: approval request declined before joining; joining to decline"
        });
        match pending.link.clone() {
            Some(link) => {
                if !self
                    .auto_answers
                    .iter()
                    .any(|(waiting, _)| waiting == &pending.request.user)
                {
                    self.auto_answers
                        .push((pending.request.user.clone(), admit));
                }
                self.join_link(pending.peer.clone(), link, pending.video, true, cx);
            }
            None => {
                // No Upcoming row matched: answer directly and
                // show the request again if WhatsApp refuses.
                let protocol = self.protocol.read(cx);
                let answered = if admit {
                    protocol.admit_waiting_user(
                        &pending.request.call_id,
                        &pending.request.creator,
                        &pending.request.user,
                        cx,
                    )
                } else {
                    protocol.deny_waiting_user(
                        &pending.request.call_id,
                        &pending.request.creator,
                        &pending.request.user,
                        cx,
                    )
                };
                let user = pending.request.user.clone();
                cx.spawn(async move |this, cx| {
                    match answered.await {
                        Ok(()) => {
                            natizap_ui::log_note(
                                "scheduled call waiting room: answer result=accepted before_joining=true",
                            );
                            let _ = this.update(cx, |desk, cx| {
                                desk.pending_approvals
                                    .retain(|pending| pending.request.user != user);
                                cx.notify();
                            });
                        }
                        Err(error) => {
                            natizap_ui::log_note(&format!(
                                "scheduled call waiting room: answer before joining refused: \
                                 {error}; the request is shown again"
                            ));
                            let _ = this.update(cx, |desk, cx| {
                                if let Some(pending) = desk
                                    .pending_approvals
                                    .iter_mut()
                                    .find(|pending| pending.request.user == user)
                                {
                                    pending.answer = None;
                                    pending.notified_at = Instant::now();
                                }
                                cx.notify();
                            });
                        }
                    }
                })
                .detach();
            }
        }
        cx.notify();
    }

    /// Lets `user` in from the waiting room (fix400).
    pub fn approve_join(&mut self, user: &ChatId, cx: &mut Context<Self>) {
        self.answer_join(user, true, cx);
    }

    /// Turns `user` away from the waiting room (fix400).
    pub fn decline_join(&mut self, user: &ChatId, cx: &mut Context<Self>) {
        self.answer_join(user, false, cx);
    }

    /// Answers `user`'s request to join (fix418): the prompt
    /// goes at once, and comes back if WhatsApp refuses the
    /// answer -- a prompt that vanished on a refusal would
    /// leave the waiting person with nobody able to let them
    /// in. The answer itself is deterministic, where before
    /// it was timing: pressed before the live handle lands it
    /// queues for that handle's generation instead of naming
    /// the poll/pre-join generation and drawing a nack 404
    /// @call (Boss: sometimes approve working); pressed on
    /// the live call it answers on the handle, and a refusal
    /// retries once on the registry's current generation --
    /// the snapshot that just named the user -- before the
    /// prompt returns with the refusal logged.
    fn answer_join(&mut self, user: &ChatId, admit: bool, cx: &mut Context<Self>) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        let Some(at) = call
            .join_requests
            .iter()
            .position(|request| &request.user == user)
        else {
            return;
        };
        // fix425: marked, not removed -- the prompt says
        // Approving/Declining until WhatsApp accepts, and
        // asks again on a refusal. A second press while one
        // answer is being sent is the same answer.
        if call.join_requests[at].answer.is_some() {
            return;
        }
        call.join_requests[at].answer = Some(admit);
        if !admit {
            call.declined_joiner = true;
        }
        // fix434: declining the only waiting joiner while
        // nobody else is connected ends this account's call
        // at once, stage and pill included. fix432 waited
        // for a roster snapshot with nobody present, but a
        // refused deny (404) re-armed the request, so
        // `join_requests` never emptied and the roster end
        // never fired -- Calling sat until hang-up was
        // pressed by hand (Boss live fix433). A live call
        // with others connected is not ended: declining a
        // joiner there leaves the call running.
        let serial = call.serial;
        let end_after_decline = !admit
            && call.join_requests.len() == 1
            && call.roster_connected.is_empty()
            && !matches!(call.phase, Phase::Live { .. });
        call.join_requests[at].notified_at = Instant::now();
        let request = call.join_requests[at].clone();
        drop(cx.dismiss_system_notification(&format!("join-request:{}", request.user.as_str())));
        natizap_ui::log_note(if admit {
            "scheduled call waiting room: approval request approved admit_reason=approve_press"
        } else {
            "scheduled call waiting room: approval request declined admit_reason=decline_press"
        });
        // fix429: never queue for the live handle. The
        // organiser alone with a waiting invitee has no
        // handle until somebody connects -- and nobody
        // connects until this answer admits them, so the
        // queued answer deadlocked under Approving/Declining
        // while the invitee still waited (Boss live fix428).
        // Send now on the snapshot's call/creator (unbound
        // generation); a refusal retries, and the timeout
        // above re-sends while the user still waits.
        if call.going.live().is_none() {
            natizap_ui::log_note(
                "scheduled call waiting room: answer sent before the live call lands",
            );
        }
        self.send_answer(request, admit, cx);
        if end_after_decline {
            // The deny is already on its way (detached);
            // ending the room is itself the refusal the
            // waiting side sees, and the stage/pill clear
            // now instead of waiting on a roster that may
            // never name the terminated joiner.
            natizap_ui::log_note(
                "scheduled call waiting room: declined the only waiting joiner; ending the call",
            );
            return self.hang_up(cx);
        }
        if !admit {
            // fix434 fallback: the immediate end above was
            // held back (others may be connected, or more
            // than one person waits). If eight seconds on
            // nobody is connected and every request left is
            // a declined one -- answered, or refused and
            // re-armed -- the call is the stuck Calling
            // stage again, so end it without hang-up.
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_secs(8))
                    .await;
                let _ = this.update(cx, |desk, cx| {
                    let stuck = desk.call.as_ref().is_some_and(|call| {
                        call.serial == serial
                            && call.declined_joiner
                            && call.roster_connected.is_empty()
                            && !matches!(call.phase, Phase::Live { .. })
                            && call.join_requests.iter().all(|request| {
                                request.answer == Some(false)
                                    || (request.answer.is_none() && request.attempts > 0)
                            })
                    });
                    if stuck {
                        natizap_ui::log_note(
                            "scheduled call waiting room: decline fallback timeout; \
                             ending the stuck call",
                        );
                        desk.hang_up(cx);
                    }
                });
            })
            .detach();
        }
        cx.notify();
    }

    /// Sends one pressed answer on the live handle's
    /// generation (fix418), retrying once unbound -- the
    /// registry's current generation, which the newest
    /// snapshot named -- if the handle's answer is refused.
    /// Either way the result is logged; a double refusal
    /// shows the prompt again and re-arms the press for the
    /// next snapshot naming that user, so a generation that
    /// was still settling answers itself instead of leaving
    /// Approve/Decline looking dead.
    pub(super) fn send_answer(
        &mut self,
        request: JoinRequest,
        admit: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(call) = self.call.as_ref() else {
            return;
        };
        let serial = call.serial;
        let live = call.going.live().cloned();
        let protocol = self.protocol.read(cx);
        let answered = match &live {
            Some(live) if admit => live.admit_waiting(&request.user, cx),
            Some(live) => live.deny_waiting(&request.user, cx),
            None if admit => {
                protocol.admit_waiting_user(&request.call_id, &request.creator, &request.user, cx)
            }
            None => {
                protocol.deny_waiting_user(&request.call_id, &request.creator, &request.user, cx)
            }
        };
        cx.spawn(async move |this, cx| {
            let first = answered.await;
            if first.is_ok() {
                natizap_ui::log_note(if admit {
                    "scheduled call waiting room: answer result=accepted admit=true"
                } else {
                    "scheduled call waiting room: answer result=accepted admit=false"
                });
                // fix429: accepted on the wire is not admitted
                // in the room -- Boss's invitee still waited
                // under Approving. The prompt goes when a
                // snapshot/Gone verifies the user left the
                // waiting room; until then the timeout retries.
                natizap_ui::log_note(
                    "scheduled call waiting room: answer accepted, awaiting participant connected or refused",
                );
                let _ = this.update(cx, |desk, cx| {
                    if let Some(call) = desk.call.as_mut().filter(|call| call.serial == serial)
                        && let Some(waiting) = call
                            .join_requests
                            .iter_mut()
                            .find(|waiting| waiting.user == request.user)
                    {
                        waiting.notified_at = Instant::now();
                    }
                    cx.notify();
                });
                return;
            }
            let error = first.expect_err("checked above");
            natizap_ui::log_note(&format!(
                "scheduled call waiting room: answer refused on the live generation: {error}; \
                 retrying on the current generation"
            ));
            // Retry once, unbound: generation_of names the
            // generation the newest snapshot settled on.
            let retry = this.update(cx, |desk, cx| {
                let protocol = desk.protocol.read(cx);
                if admit {
                    protocol.admit_waiting_user(
                        &request.call_id,
                        &request.creator,
                        &request.user,
                        cx,
                    )
                } else {
                    protocol.deny_waiting_user(
                        &request.call_id,
                        &request.creator,
                        &request.user,
                        cx,
                    )
                }
            });
            let Ok(retry) = retry else { return };
            match retry.await {
                Ok(()) => {
                    natizap_ui::log_note(if admit {
                        "scheduled call waiting room: answer result=accepted_on_retry admit=true"
                    } else {
                        "scheduled call waiting room: answer result=accepted_on_retry admit=false"
                    });
                    natizap_ui::log_note(
                        "scheduled call waiting room: answer accepted, awaiting participant connected or refused",
                    );
                    let _ = this.update(cx, |desk, cx| {
                        if let Some(call) = desk.call.as_mut().filter(|call| call.serial == serial)
                            && let Some(waiting) = call
                                .join_requests
                                .iter_mut()
                                .find(|waiting| waiting.user == request.user)
                        {
                            waiting.notified_at = Instant::now();
                        }
                        cx.notify();
                    });
                }
                Err(error) => {
                    let _ = this.update(cx, |desk, cx| {
                        // fix425: count the refusal, ask again
                        // on the prompt, and re-arm for the
                        // next snapshot naming this user
                        // (fix418) only under the attempt cap
                        // -- a generation that never settles
                        // must not loop admits forever, and
                        // the log says which attempt refused.
                        let mut attempts = request.attempts + 1;
                        if let Some(call) = desk.call.as_mut().filter(|call| call.serial == serial)
                        {
                            if let Some(waiting) = call
                                .join_requests
                                .iter_mut()
                                .find(|waiting| waiting.user == request.user)
                            {
                                waiting.attempts += 1;
                                attempts = waiting.attempts;
                                waiting.answer = None;
                                waiting.notified_at = Instant::now();
                            } else {
                                let mut again = request.clone();
                                again.attempts = attempts;
                                again.answer = None;
                                again.notified_at = Instant::now();
                                call.join_requests.push(again);
                            }
                        }
                        natizap_ui::log_note(&format!(
                            "scheduled call waiting room: answer refused attempt={attempts}: \
                             {error}; the request is shown again"
                        ));
                        if attempts < ANSWER_ATTEMPTS
                            && !desk
                                .auto_answers
                                .iter()
                                .any(|(waiting, _)| waiting == &request.user)
                        {
                            desk.auto_answers.push((request.user.clone(), admit));
                        }
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }
}

/// How long between waiting-room poll rounds (fix425):
/// five seconds once a polled call is near or under way,
/// twenty while it is still far off -- the widened window
/// must not join the link every few seconds for hours --
/// and the re-notify tick while a call is under way.
fn poll_delay(now: i64, starts: &[i64], in_call: bool) -> Duration {
    if in_call {
        Duration::from_secs(15)
    } else if starts.iter().any(|start| start - now <= 900) {
        Duration::from_secs(5)
    } else if starts.is_empty() {
        Duration::from_secs(10)
    } else {
        Duration::from_secs(20)
    }
}

fn voice(ports: CallPorts) -> Voice {
    Voice {
        microphone: ports.microphone,
        speaker: ports.speaker,
        opus: ports.opus,
    }
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polling_is_fast_near_the_call_and_slow_far_off() {
        // fix425: the window widened past an hour, so far
        // calls poll slowly and near ones quickly.
        let now = 1_800_000_000;
        assert_eq!(
            poll_delay(now, &[now + 7200], false),
            Duration::from_secs(20)
        );
        assert_eq!(poll_delay(now, &[now + 600], false), Duration::from_secs(5));
        assert_eq!(poll_delay(now, &[now - 60], false), Duration::from_secs(5));
        assert_eq!(poll_delay(now, &[], false), Duration::from_secs(10));
        assert_eq!(poll_delay(now, &[now + 600], true), Duration::from_secs(15));
    }
}
