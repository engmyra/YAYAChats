//! Messages heard from WhatsApp, and whether each deserves a chime or a
//! notification given what is on screen.

use std::collections::HashSet;
use std::sync::Arc;

use natizap_protocol::whatsapp_rust::prelude::Event;
use natizap_protocol::whatsapp_rust::types::events::InboundMessage;
use natizap_protocol::whatsapp_rust::wacore_binary::JidExt as _;
use natizap_protocol::{ChatId, Content, ContentKind};

use crate::{PopupStyle, Preferences, Tone};

/// A message someone else sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Arrival {
    /// WhatsApp's id, for the open bubble card's dedupe.
    pub(crate) id: String,
    /// This account sent it (phone, other device, main window):
    /// never notifies, but an open bubble card shows it live.
    pub(crate) from_me: bool,
    /// When, in Unix seconds.
    pub(crate) sent_at: i64,
    /// Every address its chat is known under.
    pub(crate) chat: Vec<ChatId>,
    pub(crate) group: bool,
    /// Every address its author is known under.
    pub(crate) author: Vec<ChatId>,
    /// The name the author chose for themselves.
    pub(crate) push_name: String,
    /// The message in one line: its text, or what kind it is.
    pub(crate) summary: String,
    /// It is a photo, so its preview is the image choice's to show.
    pub(crate) image: bool,
    /// The small preview WhatsApp sent with the photo itself, for
    /// the floating card to draw: no download is started for a
    /// notification, and a view-once photo never carries one here,
    /// however the message itself arrived.
    pub(crate) thumbnail: Option<Arc<[u8]>>,
    /// Queued while this device was offline, rather than sent just now.
    pub(crate) offline: bool,
    /// The alert word it holds, as the user wrote it: it then notifies
    /// even in a muted or archived chat.
    pub(crate) alert: Option<String>,
    /// It mentions the user or replies to one of their messages, set
    /// once the notifier knows the account's own addresses.
    pub(crate) mentions_me: bool,
    /// Everyone it mentions, and who wrote the message it replies to.
    pub(crate) mentioned: Vec<ChatId>,
    pub(crate) quoted_sender: Option<ChatId>,
}

/// The messages in `event` that may deserve a chime: shown messages other
/// people sent to a chat. The account's own messages, from its other
/// devices, and status updates and channel posts, which the phone does not
/// notify about, are left out.
pub(crate) fn arrivals(event: &Event) -> Vec<Arrival> {
    event.messages().filter_map(arrival).collect()
}

fn arrival(inbound: &InboundMessage) -> Option<Arrival> {
    let source = &inbound.info.source;
    if source.chat.is_status_broadcast() || source.chat.is_newsletter() {
        return None;
    }
    let content = Content::of(&inbound.message)?;
    let id = |jid: &dyn ToString| ChatId::new(&jid.to_string());
    let author: Vec<ChatId> = std::iter::once(&source.sender)
        .chain(source.sender_alt.as_ref())
        .map(|jid| id(jid))
        .collect();
    // A broadcast-list arrival notifies as its sender's direct
    // chat (fix398), so quiet/mute matching and the click land
    // on the organiser, not the phantom list chat.
    let broadcast = id(&source.chat).is_broadcast_list() && !source.is_from_me;
    let chat = if source.is_group && !broadcast {
        vec![id(&source.chat)]
    } else if broadcast {
        author.clone()
    } else {
        std::iter::once(id(&source.chat))
            .chain(author.iter().cloned())
            .collect()
    };
    Some(Arrival {
        id: inbound.info.id.to_string(),
        from_me: source.is_from_me,
        sent_at: i64::try_from(inbound.info.timestamp.as_secs()).unwrap_or(0),
        chat,
        group: source.is_group && !broadcast,
        author,
        push_name: inbound.info.push_name.to_string(),
        summary: content.summary(),
        image: content.kind == ContentKind::Photo,
        thumbnail: thumbnail(&content),
        offline: inbound.info.is_offline,
        alert: None,
        mentions_me: false,
        mentioned: content.mentions.clone(),
        quoted_sender: content.quote.as_ref().and_then(|q| q.sender.clone()),
    })
}

/// The preview bytes a notification may draw for `content`: the
/// thumbnail WhatsApp sent with a photo, bounded so a card never
/// holds a whole picture. A view-once photo's preview is never
/// taken, and nothing is downloaded to make one.
fn thumbnail(content: &Content) -> Option<Arc<[u8]>> {
    /// WhatsApp's own thumbnails are a few kilobytes; anything
    /// larger is not one, and a notification does not carry it.
    const MOST_THUMBNAIL: usize = 128 * 1024;
    if content.kind != ContentKind::Photo || content.view_once {
        return None;
    }
    content
        .media
        .as_ref()
        .and_then(|media| media.thumbnail.as_deref())
        .filter(|bytes| !bytes.is_empty() && bytes.len() <= MOST_THUMBNAIL)
        .map(Arc::from)
}

/// What is on screen, and the chats that stay silent.
#[derive(Debug, Default)]
pub(crate) struct Quiet {
    pub(crate) focused: bool,
    pub(crate) open: HashSet<ChatId>,
    /// Every address of the muted chats: silent, unless
    /// the message holds an alert word, which notifies even there.
    pub(crate) muted: HashSet<ChatId>,
    /// Every address of the snoozed chats: always silent until they
    /// wake, alert words included. Snoozing is the user saying "not
    /// now", so nothing gets through it.
    pub(crate) snoozed: HashSet<ChatId>,
    /// Every address of the archived chats: silent, unless the user
    /// asked to hear mentions there and this message is one.
    pub(crate) archived: HashSet<ChatId>,
    /// Every address of the chats whose sound is off, expanded
    /// through the chat list as `muted` is: the kept choice names
    /// one address, but a message may arrive under the chat's
    /// other one alone (its LID with no phone number beside it,
    /// or the reverse), and the decision must know it either way.
    pub(crate) sound_off: HashSet<ChatId>,
    /// While Do Not Disturb holds, the chats that get through it.
    pub(crate) hush: Option<HashSet<ChatId>>,
    /// Messages with an alert word get through Do Not Disturb too.
    pub(crate) alerts_through_focus: bool,
}

impl Quiet {
    /// The tone `arrival` chimes with, if any: never in a silent chat or
    /// the chat the user is looking at, and in other chats while natizap
    /// is in use only when `preferences` say so. A message with an alert
    /// word chimes whether its kind's sound is on or not.
    pub(crate) fn tone_for(&self, arrival: &Arrival, preferences: &Preferences) -> Option<Tone> {
        let alert = if arrival.group {
            preferences.groups
        } else {
            preferences.messages
        };
        let alerted = arrival.alert.is_some();
        let breakthrough = self.breaks_through(arrival, preferences.archived_mentions);
        // A chat whose sound is off never chimes, alert words
        // included: its notification still shows. A tone chosen
        // for the chat alone sounds even while its kind's sound
        // is off: choosing it was asking to hear that chat.
        let own_tone = preferences.chat_tone(&arrival.chat);
        let own_file = preferences.chat_tone_file(&arrival.chat).is_some();
        let silenced = arrival.from_me
            || preferences.sound_off(&arrival.chat)
            || arrival.chat.iter().any(|id| self.sound_off.contains(id))
            || !(alert.sound || alerted || own_tone.is_some() || own_file)
            || self.is_silent(arrival, preferences.archived_mentions)
            || self.focused
                && (self.is_open(arrival) || !(preferences.other_chats || breakthrough));
        (!silenced).then_some(own_tone.unwrap_or(alert.tone))
    }

    /// Whether `arrival` shows in the system's notifications: while
    /// natizap is in the background, and also in use whenever its chat
    /// is not the one on screen (the other-chats choice governs that,
    /// as it does the chime; a breakthrough — an alert word, or a
    /// mention with the mentions setting on — shows either way) — the
    /// box, not only the chime. The chat on screen never boxes, and
    /// silent chats never do.
    pub(crate) fn shows(&self, arrival: &Arrival, preferences: &Preferences) -> bool {
        !arrival.from_me
            && preferences.popup_style != PopupStyle::Off
            && !self.is_silent(arrival, preferences.archived_mentions)
            && (!self.focused
                || (!self.is_open(arrival)
                    && (preferences.other_chats
                        || self.breaks_through(arrival, preferences.archived_mentions))))
    }

    /// Whether `arrival` is one that notifies despite its chat being
    /// muted or archived: it holds an alert word, or it mentions the
    /// user in a muted or archived group with the mentions setting on.
    pub(crate) fn breaks_through(&self, arrival: &Arrival, archived_mentions: bool) -> bool {
        arrival.alert.is_some()
            || (archived_mentions
                && arrival.group
                && arrival.mentions_me
                && arrival
                    .chat
                    .iter()
                    .any(|id| self.muted.contains(id) || self.archived.contains(id)))
    }

    /// Whether `arrival`'s chat is muted, snoozed or archived, or kept
    /// quiet by Do Not Disturb. A message with an alert word gets
    /// through muting and archiving — that is what the settings promise
    /// — and through Do Not Disturb only when the user asked. A snoozed
    /// chat stays silent either way.
    pub(crate) fn is_silent(&self, arrival: &Arrival, archived_mentions: bool) -> bool {
        if arrival.chat.iter().any(|id| self.snoozed.contains(id)) {
            return true;
        }
        let hushed = self
            .hush
            .as_ref()
            .is_some_and(|allowed| !arrival.chat.iter().any(|id| allowed.contains(id)));
        if arrival.alert.is_some() {
            return hushed && !self.alerts_through_focus;
        }
        if hushed {
            return true;
        }
        // A muted or archived chat stays silent; with the setting on, a
        // group message that mentions the user or replies to them gets
        // through either. One-to-one chats stay silent either way.
        let mentioned = archived_mentions && arrival.group && arrival.mentions_me;
        arrival
            .chat
            .iter()
            .any(|id| self.muted.contains(id) || self.archived.contains(id))
            && !mentioned
    }

    /// Whether `arrival` bubbles up as a floating chat-head pill
    /// over the desktop instead of the ordinary popup: its chat
    /// was chosen for that in its profile, natizap is in the
    /// background (minimized, in the tray, or behind another
    /// app -- the window is not the one in use), and the message
    /// is live, not queued while offline. Muting, snoozing,
    /// archiving and Do Not Disturb keep it down exactly as they
    /// keep a popup down, alert words and allowed mentions
    /// breaking through as they do there. The popup style does
    /// not govern it: choosing a chat for bubbles is the choice,
    /// so it bubbles even with popups set to the system's or
    /// off, and instead of that popup, never beside it. While
    /// the app or the chat is locked the notifier keeps the
    /// named bubble down itself and the nameless popup stands.
    pub(crate) fn bubbles(&self, arrival: &Arrival, preferences: &Preferences) -> bool {
        !arrival.from_me
            && !self.focused
            && !arrival.offline
            && preferences.bubbles(&arrival.chat)
            && !self.is_silent(arrival, preferences.archived_mentions)
    }

    pub(crate) fn is_open(&self, arrival: &Arrival) -> bool {
        arrival.chat.iter().any(|id| self.open.contains(id))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::HashSet;

    use natizap_protocol::ChatId;

    use super::{Arrival, Quiet};
    use crate::{Alert, Preferences, Tone};

    pub(crate) const PERSON: &str = "5511900000001@s.whatsapp.net";
    const OTHER: &str = "5511900000002@s.whatsapp.net";
    pub(crate) const GROUP: &str = "120363000000000001@g.us";

    pub(crate) fn arrival(ids: &[&str]) -> Arrival {
        Arrival {
            id: "test".into(),
            from_me: false,
            sent_at: 0,
            chat: ids.iter().copied().map(ChatId::new).collect(),
            group: ids.iter().any(|id| id.ends_with("@g.us")),
            author: vec![ChatId::new(PERSON)],
            push_name: String::new(),
            summary: "Hi".into(),
            image: false,
            thumbnail: None,
            offline: false,
            alert: None,
            mentions_me: false,
            mentioned: Vec::new(),
            quoted_sender: None,
        }
    }

    fn quiet(focused: bool, open: &[&str], muted: &[&str]) -> Quiet {
        Quiet {
            focused,
            open: open.iter().copied().map(ChatId::new).collect(),
            muted: muted
                .iter()
                .copied()
                .map(ChatId::new)
                .collect::<HashSet<_>>(),
            snoozed: HashSet::new(),
            archived: HashSet::new(),
            sound_off: HashSet::new(),
            hush: None,
            alerts_through_focus: false,
        }
    }

    fn chimes(quiet: &Quiet, ids: &[&str]) -> bool {
        quiet
            .tone_for(&arrival(ids), &Preferences::default())
            .is_some()
    }

    #[test]
    fn stays_quiet_for_the_chat_on_screen() {
        assert!(!chimes(&quiet(true, &[PERSON], &[]), &[PERSON]));
    }

    #[test]
    fn chimes_for_another_chat() {
        assert!(chimes(&quiet(true, &[PERSON], &[]), &[OTHER]));
    }

    #[test]
    fn chimes_for_the_open_chat_when_the_window_is_not_in_use() {
        assert!(chimes(&quiet(false, &[PERSON], &[]), &[PERSON]));
    }

    #[test]
    fn knows_the_open_chat_by_its_other_address() {
        assert!(!chimes(
            &quiet(true, &[PERSON, "1234@lid"], &[]),
            &["1234@lid"]
        ));
    }

    #[test]
    fn never_chimes_for_a_muted_chat() {
        assert!(!chimes(&quiet(false, &[], &[GROUP]), &[GROUP]));
    }

    #[test]
    fn a_chat_with_its_sound_off_shows_but_never_chimes() {
        let preferences = Preferences {
            sound_off: vec![ChatId::new(PERSON)],
            ..Preferences::default()
        };
        let quiet = quiet(false, &[], &[]);
        assert_eq!(quiet.tone_for(&arrival(&[PERSON]), &preferences), None);
        assert!(quiet.shows(&arrival(&[PERSON]), &preferences));
        assert!(quiet.tone_for(&arrival(&[OTHER]), &preferences).is_some());
    }

    #[test]
    fn sound_off_known_by_the_other_address_still_silences() {
        // The kept choice names the phone number; the message
        // arrives under the LID alone, no phone number beside
        // it. The expanded set the chat list feeds knows both,
        // so the chat shows but never chimes, alert word or
        // not, while another chat still sounds.
        let preferences = Preferences {
            sound_off: vec![ChatId::new(PERSON)],
            ..Preferences::default()
        };
        let quiet = Quiet {
            sound_off: [ChatId::new(PERSON), ChatId::new("1234@lid")].into(),
            ..quiet(false, &[], &[])
        };
        assert_eq!(quiet.tone_for(&arrival(&["1234@lid"]), &preferences), None);
        assert!(quiet.shows(&arrival(&["1234@lid"]), &preferences));
        let mut alerted = arrival(&["1234@lid"]);
        alerted.alert = Some("urgent".into());
        assert_eq!(quiet.tone_for(&alerted, &preferences), None);
        assert!(quiet.tone_for(&arrival(&[OTHER]), &preferences).is_some());
    }

    #[test]
    fn a_groups_sound_off_shows_but_never_chimes() {
        let preferences = Preferences {
            sound_off: vec![ChatId::new(GROUP)],
            ..Preferences::default()
        };
        let quiet = Quiet {
            sound_off: [ChatId::new(GROUP)].into(),
            ..quiet(false, &[], &[])
        };
        assert_eq!(quiet.tone_for(&arrival(&[GROUP]), &preferences), None);
        assert!(quiet.shows(&arrival(&[GROUP]), &preferences));
        assert!(quiet.tone_for(&arrival(&[PERSON]), &preferences).is_some());
    }

    #[test]
    fn a_chats_own_tone_chimes_even_while_its_kinds_sound_is_off() {
        let preferences = Preferences {
            messages: Alert {
                sound: false,
                tone: Tone::Bubble,
            },
            chat_tones: vec![(ChatId::new(PERSON), Tone::Soft)],
            ..Preferences::default()
        };
        let quiet = quiet(false, &[], &[]);
        assert_eq!(
            quiet.tone_for(&arrival(&[PERSON]), &preferences),
            Some(Tone::Soft)
        );
        assert_eq!(quiet.tone_for(&arrival(&[OTHER]), &preferences), None);
    }

    #[test]
    fn a_chats_own_file_chimes_even_while_its_kinds_sound_is_off() {
        let mut preferences = Preferences {
            messages: Alert {
                sound: false,
                tone: Tone::Bubble,
            },
            chat_tone_files: vec![(ChatId::new(PERSON), "/home/ana/ding.mp3".into())],
            ..Preferences::default()
        };
        let quiet = quiet(false, &[], &[]);
        // The kind's tone stands as the fallback the file plays
        // over; the other chat stays silent with its kind.
        assert_eq!(
            quiet.tone_for(&arrival(&[PERSON]), &preferences),
            Some(Tone::Bubble)
        );
        assert_eq!(quiet.tone_for(&arrival(&[OTHER]), &preferences), None);
        // Disable sound still wins over the chosen file.
        preferences.sound_off = vec![ChatId::new(PERSON)];
        assert_eq!(quiet.tone_for(&arrival(&[PERSON]), &preferences), None);
        assert!(quiet.shows(&arrival(&[PERSON]), &preferences));
    }

    #[test]
    fn a_chats_own_tone_matches_either_of_its_addresses() {
        // Kept under the phone number, found by an arrival
        // WhatsApp named by the LID first (fix393); a group's
        // own file likewise stands over its kind's tone.
        let preferences = Preferences {
            chat_tones: vec![(ChatId::new(PERSON), Tone::Marimba)],
            chat_tone_files: vec![(ChatId::new(GROUP), "/a/ding.mp3".into())],
            ..Preferences::default()
        };
        let quiet = quiet(false, &[], &[]);
        assert_eq!(
            quiet.tone_for(&arrival(&["1234@lid", PERSON]), &preferences),
            Some(Tone::Marimba)
        );
        assert_eq!(
            quiet.tone_for(&arrival(&[GROUP]), &preferences),
            Some(Tone::Bubble)
        );
        assert!(preferences.chat_tone_file(&[ChatId::new(GROUP)]).is_some());
    }

    #[test]
    fn do_not_disturb_lets_through_only_the_chats_allowed() {
        let quiet = Quiet {
            hush: Some([ChatId::new(PERSON)].into()),
            ..quiet(false, &[], &[])
        };
        assert!(chimes(&quiet, &["1234@lid", PERSON]));
        assert!(quiet.shows(&arrival(&[PERSON]), &Preferences::default()));
        assert!(!chimes(&quiet, &[OTHER]));
        assert!(!quiet.shows(&arrival(&[GROUP]), &Preferences::default()));
    }

    #[test]
    fn uses_the_groups_tone_for_groups() {
        let preferences = Preferences {
            groups: Alert {
                sound: true,
                tone: Tone::Marimba,
            },
            ..Preferences::default()
        };
        let tone = quiet(false, &[], &[]).tone_for(&arrival(&[GROUP]), &preferences);
        assert_eq!(tone, Some(Tone::Marimba));
    }

    #[test]
    fn stays_quiet_for_groups_when_their_sound_is_off() {
        let preferences = Preferences {
            groups: Alert {
                sound: false,
                ..Alert::default()
            },
            ..Preferences::default()
        };
        let quiet = quiet(false, &[], &[]);
        assert_eq!(quiet.tone_for(&arrival(&[GROUP]), &preferences), None);
        assert!(quiet.tone_for(&arrival(&[PERSON]), &preferences).is_some());
    }

    #[test]
    fn keeps_other_chats_quiet_while_in_use_when_asked() {
        let preferences = Preferences {
            other_chats: false,
            ..Preferences::default()
        };
        assert_eq!(
            quiet(true, &[PERSON], &[]).tone_for(&arrival(&[OTHER]), &preferences),
            None
        );
        assert!(
            quiet(false, &[PERSON], &[])
                .tone_for(&arrival(&[OTHER]), &preferences)
                .is_some()
        );
    }

    #[test]
    fn shows_notifications_in_the_background_and_for_other_chats_in_use() {
        let preferences = Preferences::default();
        assert!(quiet(false, &[PERSON], &[]).shows(&arrival(&[PERSON]), &preferences));
        // Window in use, another chat on screen: box and chime.
        let in_use = quiet(true, &[PERSON], &[]);
        assert!(in_use.shows(&arrival(&[OTHER]), &preferences));
        assert!(in_use.tone_for(&arrival(&[OTHER]), &preferences).is_some());
        // The chat on screen: neither box nor chime.
        assert!(!in_use.shows(&arrival(&[PERSON]), &preferences));
        assert!(in_use.tone_for(&arrival(&[PERSON]), &preferences).is_none());
        // Other chats kept quiet while in use: no box either.
        let hushed = Preferences {
            other_chats: false,
            ..Preferences::default()
        };
        assert!(!in_use.shows(&arrival(&[OTHER]), &hushed));
    }

    #[test]
    fn shows_no_notifications_for_muted_chats_or_when_turned_off() {
        let off = Preferences {
            popups: false,
            popup_style: crate::PopupStyle::Off,
            ..Preferences::default()
        };
        assert!(!quiet(false, &[], &[GROUP]).shows(&arrival(&[GROUP]), &Preferences::default()));
        assert!(!quiet(false, &[], &[]).shows(&arrival(&[PERSON]), &off));
    }

    fn alerted(ids: &[&str]) -> Arrival {
        Arrival {
            alert: Some("urgente".into()),
            ..arrival(ids)
        }
    }

    #[test]
    fn alert_words_get_through_muting_and_a_sound_turned_off() {
        let quiet = quiet(false, &[], &[GROUP]);
        let off = Preferences {
            groups: Alert {
                sound: false,
                ..Alert::default()
            },
            ..Preferences::default()
        };
        assert!(quiet.tone_for(&alerted(&[GROUP]), &off).is_some());
        assert!(quiet.shows(&alerted(&[GROUP]), &Preferences::default()));
        assert!(!quiet.shows(&arrival(&[GROUP]), &Preferences::default()));
    }

    #[test]
    fn alert_words_do_not_get_through_a_snooze() {
        // Snoozed is "not now": unlike muting, an alert word does not
        // wake the chat, however it is set to treat Do Not Disturb.
        let mut quiet = quiet(false, &[], &[]);
        quiet.snoozed = [ChatId::new(GROUP)].into();
        quiet.alerts_through_focus = true;
        assert!(
            quiet
                .tone_for(&alerted(&[GROUP]), &Preferences::default())
                .is_none()
        );
        assert!(!quiet.shows(&alerted(&[GROUP]), &Preferences::default()));
        // And a snoozed chat that is also muted stays silent.
        let mut both = quiet;
        both.muted = [ChatId::new(GROUP)].into();
        assert!(!both.shows(&alerted(&[GROUP]), &Preferences::default()));
    }

    #[test]
    fn alert_words_get_through_do_not_disturb_only_when_asked() {
        let mut quiet = Quiet {
            hush: Some(HashSet::new()),
            ..quiet(false, &[], &[])
        };
        assert!(!quiet.shows(&alerted(&[PERSON]), &Preferences::default()));
        quiet.alerts_through_focus = true;
        assert!(quiet.shows(&alerted(&[PERSON]), &Preferences::default()));
        assert!(!quiet.shows(&arrival(&[PERSON]), &Preferences::default()));
    }

    #[test]
    fn alert_words_stay_quiet_in_the_chat_on_screen() {
        assert!(
            quiet(true, &[GROUP], &[GROUP])
                .tone_for(&alerted(&[GROUP]), &Preferences::default())
                .is_none()
        );
    }

    #[test]
    fn archived_group_mentions_notify_only_when_asked() {
        let mut hushed = quiet(false, &[], &[]);
        hushed.archived = [ChatId::new(GROUP)].into();
        let mention = Arrival {
            mentions_me: true,
            ..arrival(&[GROUP])
        };
        let on = Preferences {
            archived_mentions: true,
            ..Preferences::default()
        };
        // Off by default: archived stays silent, mention or not.
        assert!(!hushed.shows(&mention, &Preferences::default()));
        // On: the mention chimes and shows, other messages do not.
        assert!(hushed.tone_for(&mention, &on).is_some());
        assert!(hushed.shows(&mention, &on));
        assert!(!hushed.shows(&arrival(&[GROUP]), &on));
        // A muted chat's mention gets through too, with the setting on;
        // without it, muted stays silent even for a mention.
        let muted = quiet(false, &[], &[GROUP]);
        assert!(muted.shows(&mention, &on));
        assert!(muted.tone_for(&mention, &on).is_some());
        assert!(!muted.shows(&mention, &Preferences::default()));
    }
    #[test]
    fn only_a_chosen_chat_bubbles_and_only_in_the_background() {
        let chosen = Preferences {
            bubble_chats: vec![ChatId::new(PERSON), ChatId::new(GROUP)],
            ..Preferences::default()
        };
        // Background, chosen: bubbles, by either address, group
        // or person, whatever the popup style says.
        let away = quiet(false, &[PERSON], &[]);
        assert!(away.bubbles(&arrival(&["1234@lid", PERSON]), &chosen));
        assert!(away.bubbles(&arrival(&[GROUP]), &chosen));
        let off = Preferences {
            popup_style: crate::PopupStyle::Off,
            ..chosen.clone()
        };
        assert!(away.bubbles(&arrival(&[PERSON]), &off));
        // Not chosen, window in use, or queued while offline: no
        // bubble; the ordinary popup rules stand instead.
        assert!(!away.bubbles(&arrival(&[OTHER]), &chosen));
        assert!(!quiet(true, &[], &[]).bubbles(&arrival(&[PERSON]), &chosen));
        let queued = Arrival {
            offline: true,
            ..arrival(&[PERSON])
        };
        assert!(!away.bubbles(&queued, &chosen));
    }

    #[test]
    fn muting_snoozing_and_do_not_disturb_keep_a_bubble_down() {
        let chosen = Preferences {
            bubble_chats: vec![ChatId::new(GROUP)],
            ..Preferences::default()
        };
        // Muted or archived: down, unless an alert word breaks
        // through as it does for a popup.
        assert!(!quiet(false, &[], &[GROUP]).bubbles(&arrival(&[GROUP]), &chosen));
        assert!(quiet(false, &[], &[GROUP]).bubbles(&alerted(&[GROUP]), &chosen));
        // Snoozed: down either way. Do Not Disturb: down unless
        // the chat is let through it.
        let mut snoozed = quiet(false, &[], &[]);
        snoozed.snoozed = [ChatId::new(GROUP)].into();
        assert!(!snoozed.bubbles(&alerted(&[GROUP]), &chosen));
        let hushed = Quiet {
            hush: Some(HashSet::new()),
            ..quiet(false, &[], &[])
        };
        assert!(!hushed.bubbles(&arrival(&[GROUP]), &chosen));
        let let_through = Quiet {
            hush: Some([ChatId::new(GROUP)].into()),
            ..quiet(false, &[], &[])
        };
        assert!(let_through.bubbles(&arrival(&[GROUP]), &chosen));
    }

    #[test]
    fn breakthrough_shows_the_box_while_in_use() {
        // App focused, another chat open: an alert word in a muted
        // group and a mention in an archived group show the
        // notification box, not only the chime.
        let on = Preferences {
            archived_mentions: true,
            other_chats: false,
            ..Preferences::default()
        };
        let mut hushed = quiet(true, &[PERSON], &[GROUP]);
        assert!(hushed.shows(&alerted(&[GROUP]), &on));
        assert!(hushed.tone_for(&alerted(&[GROUP]), &on).is_some());
        hushed.muted.clear();
        hushed.archived = [ChatId::new(GROUP)].into();
        let mention = Arrival {
            mentions_me: true,
            ..arrival(&[GROUP])
        };
        assert!(hushed.shows(&mention, &on));
        assert!(hushed.tone_for(&mention, &on).is_some());
        // A plain message in use still shows no box, and the chat on
        // screen never boxes, alert word or not.
        assert!(!hushed.shows(&arrival(&[OTHER]), &on));
        let open = quiet(true, &[GROUP], &[GROUP]);
        assert!(!open.shows(&alerted(&[GROUP]), &on));
        // Snoozed still wins over the box.
        let mut snoozed = quiet(true, &[PERSON], &[GROUP]);
        snoozed.snoozed = [ChatId::new(GROUP)].into();
        assert!(!snoozed.shows(&alerted(&[GROUP]), &on));
    }
}
