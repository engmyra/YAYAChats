//! How a message's shared contacts, poll, buttons, call or place are kept
//! in the `extra` column: one line per entry, fields split by tabs.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use natizap_protocol::{
    Answer, Button, ButtonAction, Buttons, CallDetails, CallOutcome, Card, ChatId, Extra,
    GroupInvite, Place, Poll, ScheduledCall,
};

pub(super) fn encode(extra: &Extra) -> String {
    let clean = |field: &str| field.replace(['\t', '\n', '\r'], " ");
    match extra {
        Extra::Place(place) => format!(
            "place\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            place.latitude_e7,
            place.longitude_e7,
            u8::from(place.live),
            place
                .accuracy
                .map_or_else(String::new, |metres| metres.to_string()),
            clean(place.name.as_deref().unwrap_or_default()),
            clean(place.address.as_deref().unwrap_or_default()),
            clean(place.url.as_deref().unwrap_or_default()),
            place
                .thumbnail
                .as_deref()
                .map_or_else(String::new, |jpeg| BASE64.encode(jpeg)),
        ),
        Extra::Call(call) => format!(
            "call\t{}\t{}\t{}",
            u8::from(call.incoming),
            call.outcome.key(),
            call.seconds
                .map_or_else(String::new, |seconds| seconds.to_string())
        ),
        Extra::Cards(cards) => cards
            .iter()
            .map(|card| {
                format!(
                    "card\t{}\t{}",
                    clean(&card.name),
                    card.phone.as_deref().unwrap_or_default()
                )
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Extra::Poll(poll) => std::iter::once(format!(
            "poll\t{}\t{}",
            u8::from(poll.multiple),
            clean(&poll.question)
        ))
        .chain(
            poll.options
                .iter()
                .map(|option| format!("option\t{}", clean(option))),
        )
        .collect::<Vec<_>>()
        .join("\n"),
        // fix400 appends approval last, so a row kept before it
        // (seven fields after "scheduled") still reads, as no
        // approval -- the choice only the organiser's copy holds.
        Extra::ScheduledCall(call) => format!(
            "scheduled\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            clean(&call.title),
            clean(call.description.as_deref().unwrap_or_default()),
            call.start,
            call.end.map_or_else(String::new, |end| end.to_string()),
            u8::from(call.video),
            clean(call.join_link.as_deref().unwrap_or_default()),
            u8::from(call.canceled),
            u8::from(call.approval_required),
        ),
        // fix445: the code, the group it names and when it stops
        // working, so a kept invitation still offers Join.
        Extra::GroupInvite(invite) => format!(
            "invite\t{}\t{}\t{}\t{}\t{}\t{}",
            clean(&invite.name),
            invite.group.as_ref().map_or("", ChatId::as_str),
            clean(&invite.code),
            invite
                .expiration
                .map_or_else(String::new, |when| when.to_string()),
            u8::from(invite.community),
            clean(invite.caption.as_deref().unwrap_or_default()),
        ),
        Extra::Buttons(buttons) => std::iter::once(format!(
            "buttons\t{}",
            clean(buttons.footer.as_deref().unwrap_or_default())
        ))
        .chain(buttons.buttons.iter().map(|button| {
            let (kind, target) = match &button.action {
                ButtonAction::Reply(answer) => ("reply", answer.key()),
                ButtonAction::Url(url) => ("url", url.clone()),
                ButtonAction::Call(phone) => ("call", phone.clone()),
                ButtonAction::Copy(code) => ("copy", code.clone()),
                ButtonAction::List => ("list", String::new()),
            };
            format!(
                "button\t{kind}\t{}\t{}",
                clean(&target),
                clean(&button.label)
            )
        }))
        .collect::<Vec<_>>()
        .join("\n"),
    }
}

pub(super) fn decode(stored: &str) -> Option<Extra> {
    let mut lines = stored
        .lines()
        .map(|line| line.split('\t').collect::<Vec<_>>());
    let first = lines.next()?;
    let filled = |field: &str| Some(field.to_owned()).filter(|field| !field.is_empty());
    match first.as_slice() {
        [
            "place",
            latitude,
            longitude,
            live,
            accuracy,
            name,
            address,
            url,
            thumbnail,
        ] => Some(Extra::Place(Place {
            latitude_e7: latitude.parse().ok()?,
            longitude_e7: longitude.parse().ok()?,
            live: *live == "1",
            accuracy: accuracy.parse().ok(),
            name: filled(name),
            address: filled(address),
            url: filled(url),
            thumbnail: BASE64
                .decode(thumbnail)
                .ok()
                .filter(|jpeg| !jpeg.is_empty()),
        })),
        ["call", incoming, outcome, seconds] => Some(Extra::Call(CallDetails {
            incoming: *incoming == "1",
            outcome: CallOutcome::from_key(outcome)?,
            seconds: seconds.parse().ok(),
        })),
        ["poll", multiple, question] => Some(Extra::Poll(Poll {
            question: (*question).to_owned(),
            multiple: *multiple == "1",
            options: lines
                .filter_map(|fields| match fields.as_slice() {
                    ["option", option] => Some((*option).to_owned()),
                    _ => None,
                })
                .collect(),
        })),
        [
            "scheduled",
            title,
            description,
            start,
            end,
            video,
            join_link,
            canceled,
            rest @ ..,
        ] if rest.len() <= 1 => Some(Extra::ScheduledCall(ScheduledCall {
            title: (*title).to_owned(),
            description: filled(description),
            start: start.parse().ok()?,
            end: end.parse().ok(),
            video: *video == "1",
            join_link: filled(join_link),
            canceled: *canceled == "1",
            // Absent in rows kept before fix400.
            approval_required: rest.first() == Some(&"1"),
        })),
        ["invite", name, group, code, expiration, community, caption] => {
            Some(Extra::GroupInvite(GroupInvite {
                name: (*name).to_owned(),
                group: filled(group).map(|group| ChatId::new(&group)),
                code: (*code).to_owned(),
                expiration: expiration.parse().ok(),
                community: *community == "1",
                caption: filled(caption),
            }))
        }
        ["buttons", footer] => Some(Extra::Buttons(Buttons {
            footer: Some((*footer).to_owned()).filter(|footer| !footer.is_empty()),
            buttons: lines
                .filter_map(|fields| match fields.as_slice() {
                    ["button", kind, target, label] => {
                        let target = (*target).to_owned();
                        let action = match *kind {
                            "reply" => ButtonAction::Reply(Answer::from_key(&target)),
                            "url" => ButtonAction::Url(target),
                            "call" => ButtonAction::Call(target),
                            "copy" => ButtonAction::Copy(target),
                            "list" => ButtonAction::List,
                            _ => return None,
                        };
                        Some(Button {
                            label: (*label).to_owned(),
                            action,
                        })
                    }
                    _ => None,
                })
                .collect(),
        })),
        ["card", ..] => Some(Extra::Cards(
            std::iter::once(first)
                .chain(lines)
                .filter_map(|fields| match fields.as_slice() {
                    ["card", name, phone] => Some(Card {
                        name: (*name).to_owned(),
                        phone: Some((*phone).to_owned()).filter(|phone| !phone.is_empty()),
                    }),
                    _ => None,
                })
                .collect(),
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_group_invitation_keeps_its_group_and_code() {
        // fix445: a kept invitation still offers Join after a restart,
        // so the code, the group it names and its expiry survive.
        let invite = Extra::GroupInvite(GroupInvite {
            group: Some(ChatId::new("120363000000000001@g.us")),
            code: "AbC123xyz".into(),
            expiration: Some(1_800_000_000),
            name: "Parents".into(),
            caption: Some("join us".into()),
            community: true,
        });
        assert_eq!(decode(&encode(&invite)), Some(invite.clone()));
        let bare = Extra::GroupInvite(GroupInvite {
            group: None,
            code: "AbC123xyz".into(),
            expiration: None,
            name: String::new(),
            caption: None,
            community: false,
        });
        assert_eq!(decode(&encode(&bare)), Some(bare));
    }

    #[test]
    fn keeps_cards_and_polls_as_they_were() {
        let cards = Extra::Cards(vec![
            Card {
                name: "Ana\tSouza".into(),
                phone: Some("5511912345678".into()),
            },
            Card {
                name: "Bia".into(),
                phone: None,
            },
        ]);
        let Some(Extra::Cards(read)) = decode(&encode(&cards)) else {
            panic!("cards must read back");
        };
        assert_eq!(read[0].name, "Ana Souza");
        assert_eq!(read[1].phone, None);

        let poll = Extra::Poll(Poll {
            question: "Pizza?".into(),
            options: vec!["Yes".into(), "No".into()],
            multiple: false,
        });
        assert_eq!(decode(&encode(&poll)), Some(poll));
    }

    #[test]
    fn keeps_buttons_as_they_were() {
        let buttons = Extra::Buttons(Buttons {
            footer: Some("Atendimento".into()),
            buttons: vec![
                Button {
                    label: "Sim".into(),
                    action: ButtonAction::Reply(Answer::Template {
                        id: "yes".into(),
                        index: 0,
                    }),
                },
                Button {
                    label: "Site".into(),
                    action: ButtonAction::Url("https://example.com".into()),
                },
                Button {
                    label: "Ligar".into(),
                    action: ButtonAction::Call("+5511999999999".into()),
                },
            ],
        });
        assert_eq!(decode(&encode(&buttons)), Some(buttons));
        let bare = Extra::Buttons(Buttons {
            footer: None,
            buttons: vec![Button {
                label: "Opções".into(),
                action: ButtonAction::List,
            }],
        });
        assert_eq!(decode(&encode(&bare)), Some(bare));
    }

    #[test]
    fn keeps_a_place_with_its_map_picture() {
        let place = Extra::Place(Place {
            latitude_e7: -235_614_140,
            longitude_e7: -466_558_810,
            name: Some("MASP".into()),
            address: Some("Av. Paulista,\t1578".into()),
            url: None,
            live: true,
            accuracy: Some(12),
            thumbnail: Some(vec![0xff, 0xd8, 0, 9]),
        });
        let Some(Extra::Place(read)) = decode(&encode(&place)) else {
            panic!("a place must read back");
        };
        assert_eq!(read.address.as_deref(), Some("Av. Paulista, 1578"));
        assert_eq!(read.thumbnail, Some(vec![0xff, 0xd8, 0, 9]));
        assert_eq!(read.latitude_e7, -235_614_140);
        assert!(read.live);
        assert_eq!(read.url, None);
    }

    #[test]
    fn keeps_a_scheduled_call_invitation() {
        let call = Extra::ScheduledCall(ScheduledCall {
            title: "Ya's call".into(),
            description: None,
            start: 1_767_000_000,
            end: Some(1_767_001_800),
            video: true,
            join_link: Some("https://call.whatsapp.com/video/tok".into()),
            canceled: false,
            approval_required: true,
        });
        assert_eq!(decode(&encode(&call)), Some(call));
        // A row kept before fix400 has no approval field and
        // reads as no approval, not as a lost invitation.
        let old = "scheduled\tYa's call\t\t1767000000\t1767001800\t1\t\
                   https://call.whatsapp.com/video/tok\t0";
        let Some(Extra::ScheduledCall(read)) = decode(old) else {
            panic!("an old scheduled row must still read");
        };
        assert!(!read.approval_required);
        assert_eq!(read.title, "Ya's call");
    }

    #[test]
    fn keeps_how_a_call_went() {
        for call in [
            CallDetails {
                incoming: true,
                outcome: CallOutcome::Answered,
                seconds: Some(31),
            },
            CallDetails {
                incoming: true,
                outcome: CallOutcome::AnsweredElsewhere,
                seconds: None,
            },
            CallDetails {
                incoming: false,
                outcome: CallOutcome::Missed,
                seconds: None,
            },
        ] {
            assert_eq!(decode(&encode(&Extra::Call(call))), Some(Extra::Call(call)));
        }
    }
}
