//! WhatsApp links pasted into search or the new-chat switcher
//! (fix441): `wa.me/<number>?text=…` and
//! `api.whatsapp.com/send?phone=…&text=…` open that person's chat
//! with the text ready in the composer, and
//! `chat.whatsapp.com/<code>` joins (or opens, when already in)
//! that group through whatsapp-rust's invite-code join. Nothing
//! here existed before: only channel links were read
//! (`channels::channel_invite`).

use gpui::{App, Task};
use whatsapp_rust::JoinGroupResult;

use crate::{ActionError, ChatId, Protocol};

/// Sender-supplied link allowed to open (fix552): only
/// http/https/mailto/tel, no file/UNC/custom protocol, no
/// embedded credentials hiding the real host.
#[must_use]
pub fn safe_sender_url(url: &str) -> bool {
    let url = url.trim();
    if url.chars().any(|c| c.is_control() || c == '\\') { return false; }
    let Some((scheme, rest)) = url.split_once(':') else { return false };
    match scheme.to_ascii_lowercase().as_str() {
        "http" | "https" => {
            let Some(host) = rest.strip_prefix("//").and_then(|r| r.split(['/', '?', '#']).next()) else { return false };
            !host.is_empty() && !host.contains('@')
        }
        "mailto" => rest.contains('@') && !rest.contains(['/', '?']),
        "tel" => !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit() || "+-(). ".contains(c)),
        _ => false,
    }
}

/// A WhatsApp link found in what was typed or pasted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WhatsAppLink {
    /// Open this person's chat, with `text` ready to send when the
    /// link carried one. The text is never sent by itself.
    Chat {
        /// Their phone-number address.
        address: ChatId,
        /// The link's `text=`, decoded, when it has one.
        text: Option<String>,
    },
    /// Join the group this invite code names, or open it when this
    /// account is already in it.
    Group {
        /// The invite code, as in `chat.whatsapp.com/<code>`.
        code: String,
    },
    /// It names a WhatsApp link host but is not a link that can be
    /// opened: no number, a number of the wrong length, no invite
    /// code, a `wa.me/message/…` business short link whose number
    /// only WhatsApp's servers know. Said plainly, never a crash
    /// and never a silent search for the link's own words.
    Invalid,
}

/// The WhatsApp link in `typed`, when there is one: the whole of it,
/// or one word of it when a link was pasted inside a sentence.
/// `None` when nothing in it names a WhatsApp link host, so ordinary
/// searching is untouched.
#[must_use]
pub fn whatsapp_link(typed: &str) -> Option<WhatsAppLink> {
    typed.split_whitespace().find_map(link_word)
}

/// One word as a WhatsApp link, when it is one.
fn link_word(word: &str) -> Option<WhatsAppLink> {
    // A link pasted inside brackets or quotes keeps working.
    let word = word.trim_matches(|c| matches!(c, '<' | '>' | '"' | '\'' | '(' | ')' | '[' | ']'));
    let lower = word.to_lowercase();
    // Slice the scheme off the original, never the lowered copy:
    // a group code and a prefilled text keep their case, and a
    // letter whose lowercase is longer than itself (İ) must not
    // move the cut into the middle of a character.
    let rest = ["https://", "http://"]
        .iter()
        .find(|scheme| lower.starts_with(*scheme))
        .map_or(word, |scheme| &word[scheme.len()..]);
    let (host, tail) = match rest.split_once('/') {
        Some((host, tail)) => (host, Some(tail)),
        None => (rest, None),
    };
    match host.to_lowercase().as_str() {
        "wa.me" | "www.wa.me" => Some(wa_me(tail)),
        "api.whatsapp.com" => Some(api_send(tail)),
        "chat.whatsapp.com" => Some(chat_group(tail)),
        _ if lower.starts_with("whatsapp://") => Some(whatsapp_scheme(word)),
        _ => None,
    }
}

/// `wa.me/<number>` with an optional `?text=…`.
fn wa_me(tail: Option<&str>) -> WhatsAppLink {
    let Some(tail) = tail else {
        return WhatsAppLink::Invalid;
    };
    let (path, query) = split_query(tail);
    // `wa.me/message/<code>` is a business short link: the number
    // behind it is not in the link, so it cannot be opened here.
    let Some(address) = number_address(path) else {
        return WhatsAppLink::Invalid;
    };
    WhatsAppLink::Chat {
        address,
        text: query_text(query),
    }
}

/// `api.whatsapp.com/send?phone=<number>&text=…`.
fn api_send(tail: Option<&str>) -> WhatsAppLink {
    let Some(tail) = tail else {
        return WhatsAppLink::Invalid;
    };
    let (path, query) = split_query(tail);
    if path.trim_end_matches('/') != "send" {
        return WhatsAppLink::Invalid;
    }
    let Some(phone) = query_value(query, "phone") else {
        return WhatsAppLink::Invalid;
    };
    let Some(address) = number_address(&phone) else {
        return WhatsAppLink::Invalid;
    };
    WhatsAppLink::Chat {
        address,
        text: query_text(query),
    }
}

/// `chat.whatsapp.com/<code>`, or the older `…/invite/<code>`.
fn chat_group(tail: Option<&str>) -> WhatsAppLink {
    let Some(tail) = tail else {
        return WhatsAppLink::Invalid;
    };
    let (path, _) = split_query(tail);
    let code = path.strip_prefix("invite/").unwrap_or(path);
    let code = code.trim_end_matches('/');
    if (8..=64).contains(&code.len()) && code.chars().all(|c| c.is_ascii_alphanumeric()) {
        WhatsAppLink::Group {
            code: code.to_owned(),
        }
    } else {
        WhatsAppLink::Invalid
    }
}

/// `whatsapp://send?phone=…&text=…` and `whatsapp://chat/?code=…`,
/// as other apps hand them over.
fn whatsapp_scheme(word: &str) -> WhatsAppLink {
    let rest = &word["whatsapp://".len()..];
    let (path, query) = split_query(rest);
    match path.trim_end_matches('/') {
        "send" => match query_value(query, "phone").and_then(|phone| number_address(&phone)) {
            Some(address) => WhatsAppLink::Chat {
                address,
                text: query_text(query),
            },
            None => WhatsAppLink::Invalid,
        },
        "chat" => match query_value(query, "code") {
            Some(code) => chat_group(Some(&code)),
            None => WhatsAppLink::Invalid,
        },
        _ => WhatsAppLink::Invalid,
    }
}

/// A path and its query, either possibly empty.
fn split_query(tail: &str) -> (&str, Option<&str>) {
    match tail.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (tail, None),
    }
}

/// The address of the number `raw` spells, with its country code:
/// digits and the signs numbers are written with only, 8 to 15
/// digits as phone numbers have (the switcher's typed number reads
/// the same way). A leading `00` is the international prefix, not
/// part of the number.
fn number_address(raw: &str) -> Option<ChatId> {
    let raw = raw.trim().trim_end_matches('/');
    if raw.is_empty()
        || !raw
            .chars()
            .all(|c| c.is_ascii_digit() || " +-().".contains(c))
    {
        return None;
    }
    let digits: String = raw.chars().filter(char::is_ascii_digit).collect();
    let digits = digits.strip_prefix("00").unwrap_or(&digits);
    (8..=15)
        .contains(&digits.len())
        .then(|| ChatId::new(&format!("{digits}@s.whatsapp.net")))
}

/// The decoded value of query parameter `name`, when present.
fn query_value(query: Option<&str>, name: &str) -> Option<String> {
    query?
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| percent_decode(value))
}

/// The link's `text=`, when it carries words worth prefilling.
fn query_text(query: Option<&str>) -> Option<String> {
    query_value(query, "text").filter(|text| !text.trim().is_empty())
}

/// `value` with `%XX` escapes and `+` for a space undone, as a
/// query string writes them. A stray `%` stays itself rather than
/// refusing the whole link.
fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'+' => {
                out.push(b' ');
                at += 1;
            }
            b'%' if at + 2 < bytes.len() => {
                let hex = |byte: u8| (byte as char).to_digit(16);
                match (hex(bytes[at + 1]), hex(bytes[at + 2])) {
                    (Some(high), Some(low)) => {
                        out.push(u8::try_from(high * 16 + low).unwrap_or(b'%'));
                        at += 3;
                    }
                    _ => {
                        out.push(b'%');
                        at += 1;
                    }
                }
            }
            byte => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// How joining a group by its invite link ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupJoin {
    /// The group's address, to open.
    pub group: ChatId,
    /// Its name, when WhatsApp told it before the join.
    pub name: Option<String>,
    /// The group wants an admin's approval: the request is in, but
    /// this account is not in the group yet, so there is no chat to
    /// open.
    pub pending_approval: bool,
}

impl Protocol {
    /// Joins the group invite `code` names, or reports it as already
    /// joined when this account is in it. The group's name is read
    /// first (best effort: a name that will not read never blocks
    /// the join), which also tells an already-member apart, so
    /// opening a link to a group already joined just opens it
    /// instead of asking WhatsApp to join twice.
    pub fn join_group_by_invite(
        &self,
        code: String,
        cx: &App,
    ) -> Task<Result<GroupJoin, ActionError>> {
        self.connection.run(cx, move |client| async move {
            let info = client.groups().get_invite_info(&code).await.ok();
            let name = info
                .as_ref()
                .and_then(|info| info.subject.clone())
                .filter(|name| !name.trim().is_empty());
            if let Some(info) = &info {
                let own: Vec<String> = [client.pn(), client.lid()]
                    .into_iter()
                    .flatten()
                    .map(|jid| jid.to_non_ad().to_string())
                    .collect();
                let already = info.participants.iter().any(|member| {
                    own.contains(&member.jid.to_non_ad().to_string())
                        || [&member.phone_number, &member.lid]
                            .into_iter()
                            .flatten()
                            .any(|other| own.contains(&other.to_non_ad().to_string()))
                });
                if already {
                    return Ok(GroupJoin {
                        group: ChatId::new(&info.id.to_string()),
                        name,
                        pending_approval: false,
                    });
                }
            }
            match client.groups().join_with_invite_code(&code).await {
                Ok(JoinGroupResult::Joined(group)) => Ok(GroupJoin {
                    group: ChatId::new(&group.to_string()),
                    name,
                    pending_approval: false,
                }),
                Ok(JoinGroupResult::PendingApproval(group)) => Ok(GroupJoin {
                    group: ChatId::new(&group.to_string()),
                    name,
                    pending_approval: true,
                }),
                // Already in it, though the member list read above
                // did not say so (it may be cut short for a
                // non-member): opening the group is the answer.
                Err(error) if info.is_some() && error.to_string().contains("409") => {
                    let info = info.expect("checked above");
                    Ok(GroupJoin {
                        group: ChatId::new(&info.id.to_string()),
                        name,
                        pending_approval: false,
                    })
                }
                Err(error) => Err(ActionError::refused(&error)),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(number: &str, text: Option<&str>) -> WhatsAppLink {
        WhatsAppLink::Chat {
            address: ChatId::new(&format!("{number}@s.whatsapp.net")),
            text: text.map(str::to_owned),
        }
    }

    #[test]
    fn a_wa_me_link_opens_the_chat_with_its_text() {
        assert_eq!(
            whatsapp_link("https://wa.me/201012345678?text=Hello%20there"),
            Some(chat("201012345678", Some("Hello there")))
        );
        assert_eq!(
            whatsapp_link("wa.me/201012345678"),
            Some(chat("201012345678", None))
        );
        assert_eq!(
            whatsapp_link("http://www.wa.me/+20-101-234-5678?text=Hi+you%21"),
            Some(chat("201012345678", Some("Hi you!")))
        );
        // Arabic text, percent-encoded as WhatsApp writes it.
        assert_eq!(
            whatsapp_link("https://wa.me/201012345678?text=%D8%B3%D9%84%D8%A7%D9%85"),
            Some(chat("201012345678", Some("سلام")))
        );
    }

    #[test]
    fn an_api_send_link_opens_the_chat_with_its_text() {
        assert_eq!(
            whatsapp_link("https://api.whatsapp.com/send?phone=201012345678&text=Hello"),
            Some(chat("201012345678", Some("Hello")))
        );
        assert_eq!(
            whatsapp_link("api.whatsapp.com/send/?text=Hello&phone=%2B20%201012345678"),
            Some(chat("201012345678", Some("Hello")))
        );
        assert_eq!(
            whatsapp_link("whatsapp://send?phone=201012345678&text=Hello"),
            Some(chat("201012345678", Some("Hello")))
        );
    }

    #[test]
    fn a_chat_link_names_its_group_code() {
        let group = WhatsAppLink::Group {
            code: "AbCdEfGhIjKlMnOpQrStUv".to_owned(),
        };
        assert_eq!(
            whatsapp_link("https://chat.whatsapp.com/AbCdEfGhIjKlMnOpQrStUv"),
            Some(group.clone())
        );
        assert_eq!(
            whatsapp_link("chat.whatsapp.com/invite/AbCdEfGhIjKlMnOpQrStUv?mode=gi_t"),
            Some(group.clone())
        );
        assert_eq!(
            whatsapp_link("join us https://chat.whatsapp.com/AbCdEfGhIjKlMnOpQrStUv please"),
            Some(group)
        );
    }

    #[test]
    fn a_broken_whatsapp_link_is_invalid_not_a_search() {
        for broken in [
            "https://wa.me/",
            "https://wa.me/1234",
            "https://wa.me/abcdefghij",
            "https://wa.me/message/ABCDEFGHIJKLMNOP",
            "https://api.whatsapp.com/send?text=Hello",
            "https://api.whatsapp.com/send?phone=123",
            "https://chat.whatsapp.com/",
            "https://chat.whatsapp.com/short",
            "https://chat.whatsapp.com/has-dashes-in-it-0000",
        ] {
            assert_eq!(
                whatsapp_link(broken),
                Some(WhatsAppLink::Invalid),
                "{broken}"
            );
        }
    }

    #[test]
    fn ordinary_searching_is_not_a_link() {
        for typed in [
            "",
            "Ana",
            "+20 101 234 5678",
            "https://example.com/wa.me/201012345678",
            "https://wa.me.example.com/201012345678",
            "https://whatsapp.com/channel/0029VaABCDEFGHIJ1234",
            "İSTANBUL",
        ] {
            assert_eq!(whatsapp_link(typed), None, "{typed}");
        }
    }
}
