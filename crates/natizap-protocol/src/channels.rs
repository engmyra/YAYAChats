//! Channels (WhatsApp's newsletters): the ones the account follows, their
//! posts, reacting to them, and following, leaving and muting channels.
//! Posts are not end-to-end encrypted and are fetched on request, not
//! pushed like chat messages.

use std::sync::Arc;

use gpui::{App, Task};
use whatsapp_rust::prelude::Client;
use whatsapp_rust::wacore::iq::mex_operations::fetch_newsletter;
use whatsapp_rust::{NewsletterMessage, NewsletterMetadata, NewsletterVerification, mex_operation};

use crate::actions::jid;
use crate::{ActionError, ChatId, Content, Protocol};

/// A channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Channel {
    /// Its address (`…@newsletter`).
    pub id: ChatId,
    /// Its name.
    pub name: String,
    /// What it says about itself.
    pub description: Option<String>,
    /// How many people follow it; `None` when WhatsApp did not say,
    /// so no count is shown rather than a made-up zero.
    pub followers: Option<u64>,
    /// WhatsApp verified who runs it.
    pub verified: bool,
    /// The code in its invite link, `whatsapp.com/channel/<code>`.
    pub invite: Option<String>,
    /// The account muted its updates.
    pub muted: bool,
}

impl Channel {
    fn of(metadata: NewsletterMetadata) -> Self {
        Self {
            id: ChatId::new(&metadata.jid.to_string()),
            name: metadata.name,
            description: metadata.description.filter(|text| !text.trim().is_empty()),
            followers: (metadata.subscriber_count > 0).then_some(metadata.subscriber_count),
            verified: metadata.verification == NewsletterVerification::Verified,
            invite: metadata.invite_code,
            muted: metadata.muted.unwrap_or(false),
        }
    }
}

/// A channel's post.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelPost {
    /// The server's number for it, rising with each post; also where an
    /// earlier page of posts starts.
    pub server_id: u64,
    /// When it was posted, in Unix seconds.
    pub sent_at: i64,
    /// What it says; `None` once its channel took it back.
    pub content: Option<Content>,
    /// Each reaction and how many people chose it, most chosen first.
    pub reactions: Vec<(String, u64)>,
    /// It was edited after it was posted.
    pub edited: bool,
}

impl ChannelPost {
    fn of(message: NewsletterMessage) -> Self {
        let mut reactions: Vec<(String, u64)> = message
            .reactions
            .into_iter()
            .map(|reaction| (reaction.code, reaction.count))
            .collect();
        reactions.sort_by_key(|reaction| std::cmp::Reverse(reaction.1));
        Self {
            server_id: message.server_id,
            sent_at: i64::try_from(message.original_timestamp.unwrap_or(message.timestamp))
                .unwrap_or(i64::MAX),
            content: message.message.as_ref().and_then(Content::of),
            reactions,
            edited: message.last_edit_timestamp_ms.is_some(),
        }
    }
}

impl Protocol {
    /// The channels the account follows. Their follower counts
    /// are not in this list: the subscribed-list query carries no
    /// `subscribers_count` at all, so each count is read on its
    /// own with [`Protocol::channel_followers`], after the list
    /// is already shown — one slow or refused count must not
    /// hold up, or blank, every channel's.
    pub fn channels(&self, cx: &App) -> Task<Result<Vec<Channel>, ActionError>> {
        self.connection.run(cx, |client| async move {
            // Original natizap: one library query. The raw
            // three-query chain this fork added only tripled the
            // asks (429 rate-overlimit) while every answer came
            // back Argo under the Android-class pairing.
            client
                .newsletter()
                .list_subscribed()
                .await
                .map(|channels| channels.into_iter().map(Channel::of).collect())
                .map_err(|error| ActionError::Rejected(detail(&error)))
        })
    }

    /// How many people follow `channel`, from the one-channel
    /// query, the only one whose thread metadata carries
    /// `subscribers_count`. `None` when WhatsApp does not answer
    /// with one: no count shown, never a made-up zero.
    pub fn channel_followers(&self, channel: &ChatId, cx: &App) -> Task<Option<u64>> {
        let channel = channel.as_str().to_owned();
        let reading = self.connection.run(cx, move |client| async move {
            Ok(subscriber_count(&client, &channel).await)
        });
        cx.spawn(async move |_| reading.await.ok().flatten())
    }

    /// Up to `count` of `channel`'s posts, newest first, posted before the
    /// post numbered `before` when given.
    pub fn channel_posts(
        &self,
        channel: &ChatId,
        before: Option<u64>,
        count: u32,
        cx: &App,
    ) -> Task<Result<Vec<ChannelPost>, ActionError>> {
        let channel = match jid(channel) {
            Ok(channel) => channel,
            Err(error) => return Task::ready(Err(error)),
        };
        self.connection.run(cx, move |client| async move {
            let mut posts: Vec<ChannelPost> = client
                .newsletter()
                .get_messages(channel, count, before)
                .await
                .map_err(|error| ActionError::Rejected(detail(&error)))?
                .into_iter()
                .map(ChannelPost::of)
                .collect();
            posts.sort_by_key(|post| std::cmp::Reverse(post.server_id));
            Ok(posts)
        })
    }

    /// Reacts to `channel`'s post `server_id` with `emoji`, or takes the
    /// account's reaction back when `emoji` is empty.
    pub fn react_to_post(
        &self,
        channel: &ChatId,
        server_id: u64,
        emoji: String,
        cx: &App,
    ) -> Task<Result<(), ActionError>> {
        let channel = match jid(channel) {
            Ok(channel) => channel,
            Err(error) => return Task::ready(Err(error)),
        };
        self.connection.run(cx, move |client| async move {
            client
                .newsletter()
                .send_reaction_raw(&channel, server_id, &emoji)
                .await
                .map(|_| ())
                .map_err(|error| ActionError::Rejected(detail(&error)))
        })
    }

    /// Follows the channel whose invite link carries `invite`.
    pub fn follow_channel(&self, invite: String, cx: &App) -> Task<Result<Channel, ActionError>> {
        self.connection.run(cx, move |client| async move {
            let newsletter = client.newsletter();
            let found = newsletter
                .get_metadata_by_invite(&invite)
                .await
                .map_err(|error| ActionError::Rejected(detail(&error)))?;
            let mut channel = newsletter
                .join(&found.jid)
                .await
                .map(Channel::of)
                .map_err(|error| ActionError::Rejected(detail(&error)))?;
            if let Some(count) = subscriber_count(&client, channel.id.as_str()).await {
                channel.followers = Some(count);
            }
            Ok(channel)
        })
    }

    /// Stops following `channel`.
    pub fn unfollow_channel(&self, channel: &ChatId, cx: &App) -> Task<Result<(), ActionError>> {
        let channel = match jid(channel) {
            Ok(channel) => channel,
            Err(error) => return Task::ready(Err(error)),
        };
        self.connection.run(cx, move |client| async move {
            client
                .newsletter()
                .leave(&channel)
                .await
                .map_err(|error| ActionError::Rejected(detail(&error)))
        })
    }

    /// Mutes `channel`'s updates, or unmutes them.
    pub fn mute_channel(
        &self,
        channel: &ChatId,
        muted: bool,
        cx: &App,
    ) -> Task<Result<(), ActionError>> {
        let channel = match jid(channel) {
            Ok(channel) => channel,
            Err(error) => return Task::ready(Err(error)),
        };
        self.connection.run(cx, move |client| async move {
            client
                .newsletter()
                .set_follower_mute(&channel, muted)
                .await
                .map_err(|error| ActionError::Rejected(detail(&error)))
        })
    }
}

/// A refusal with its whole cause chain. The library's top
/// message for a refused MEX query is only "IQ request failed";
/// WhatsApp's own code and text ("received a server error
/// response: code=403, text=...") sit two sources down, and
/// without them the log cannot say why Channels is empty.
fn detail(error: &(dyn std::error::Error + 'static)) -> String {
    let mut said = error.to_string();
    let mut cause = error.source();
    while let Some(source) = cause {
        let text = source.to_string();
        if !said.contains(&text) {
            said.push_str(" <- ");
            said.push_str(&text);
        }
        cause = source.source();
    }
    said
}

/// A MEX count as WhatsApp sends it: a JSON number, or a decimal
/// string for wider fields.
fn mex_count(value: &serde_json::Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_i64().and_then(|count| u64::try_from(count).ok()))
        .or_else(|| value.as_str().and_then(|count| count.trim().parse().ok()))
}

/// One channel's follower count, from the one-channel MEX query:
/// the only newsletter query whose thread metadata carries
/// `subscribers_count` (a JSON number, which the library's parser
/// reads as a string and so drops to zero). `None` when WhatsApp
/// does not answer with one.
async fn subscriber_count(client: &Arc<Client>, channel: &str) -> Option<u64> {
    let mut variables = fetch_newsletter::Variables::default();
    let mut input = fetch_newsletter::Input::default();
    input.key = Some(channel.to_owned());
    input.r#type = Some("JID".to_owned());
    input.view_role = Some("GUEST".to_owned());
    variables.input = Some(input);
    variables.fetch_viewer_metadata = Some(true);
    variables.fetch_full_image = Some(true);
    variables.fetch_creation_time = Some(true);
    variables.fetch_pinned_messages = Some(false);
    variables.fetch_status_metadata = Some(false);
    variables.fetch_wamo_sub = Some(false);
    let request = mex_operation!(fetch_newsletter).request(variables);
    let response = match client.mex().execute(request).await {
        Ok(response) => response,
        Err(error) => {
            tracing::warn!(error = %detail(&error), %channel, "channel follower count unavailable");
            return None;
        }
    };
    let count =
        mex_count(&response.data?["xwa2_newsletter"]["thread_metadata"]["subscribers_count"]);
    if count.is_none() {
        tracing::warn!(%channel, "channel follower count missing from the answer");
    }
    count
}

/// The invite code in a channel link (`https://whatsapp.com/channel/<code>`),
/// or the text itself when it is a bare code.
#[must_use]
pub fn channel_invite(link: &str) -> Option<String> {
    let link = link.trim();
    let code = match link.split_once("/channel/") {
        Some((_, rest)) => rest,
        None if !link.contains('/') && !link.contains(' ') => link,
        None => return None,
    };
    let code: String = code
        .chars()
        .take_while(char::is_ascii_alphanumeric)
        .collect();
    (code.len() >= 8).then_some(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mex_count_is_a_number_a_string_or_absent() {
        assert_eq!(mex_count(&serde_json::json!(1234)), Some(1234));
        assert_eq!(mex_count(&serde_json::json!(0)), Some(0));
        assert_eq!(mex_count(&serde_json::json!("1234")), Some(1234));
        assert_eq!(mex_count(&serde_json::Value::Null), None);
    }

    #[test]
    fn a_mex_payload_is_read_however_it_arrives() {
        let plain = br#"{"data":{"xwa2_newsletter_subscribed":[]}}"#;
        assert!(decode_mex_payload(plain).is_ok());
        let mut bom = vec![0xef, 0xbb, 0xbf, b' '];
        bom.extend_from_slice(plain);
        assert!(decode_mex_payload(&bom).is_ok());
        let wrapped = serde_json::to_vec(&String::from_utf8_lossy(plain)).unwrap();
        assert!(decode_mex_payload(&wrapped).is_ok());
        let mut prefixed = vec![0, 1, 2];
        prefixed.extend_from_slice(plain);
        assert!(decode_mex_payload(&prefixed).is_ok());
        assert!(decode_mex_payload(b"").is_err());
        assert!(decode_mex_payload(b"not json").is_err());
    }

    #[test]
    fn reads_the_code_of_a_channel_link() {
        assert_eq!(
            channel_invite("https://whatsapp.com/channel/0029VaABCDEFGHIJ1234?x=1").as_deref(),
            Some("0029VaABCDEFGHIJ1234")
        );
        assert_eq!(
            channel_invite("0029VaABCDEFGHIJ1234").as_deref(),
            Some("0029VaABCDEFGHIJ1234")
        );
        assert_eq!(channel_invite("https://example.com/page"), None);
        assert_eq!(channel_invite("oi tudo bem"), None);
    }
}
