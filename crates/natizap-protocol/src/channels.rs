//! Channels (WhatsApp's newsletters): the ones the account follows, their
//! posts, reacting to them, and following, leaving and muting channels.
//! Posts are not end-to-end encrypted and are fetched on request, not
//! pushed like chat messages.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{App, Task};
use whatsapp_rust::prelude::Client;
use whatsapp_rust::wacore::iq::mex_operations::{fetch_all_newsletters_metadata, fetch_newsletter};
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
    /// The channels the account follows.
    pub fn channels(&self, cx: &App) -> Task<Result<Vec<Channel>, ActionError>> {
        self.connection.run(cx, |client| async move {
            let mut channels: Vec<Channel> = client
                .newsletter()
                .list_subscribed()
                .await
                .map(|channels| channels.into_iter().map(Channel::of).collect())
                .map_err(|error| ActionError::Rejected(error.to_string()))?;
            // The library reads `subscribers_count` as a string, but
            // the server sends a JSON number, so its count is always
            // zero; the same MEX answer read here carries the real
            // one. A failure leaves the count unknown, never zero.
            let counts = subscriber_counts(&client).await;
            for channel in &mut channels {
                if let Some(count) = counts.get(channel.id.as_str()) {
                    channel.followers = (*count > 0).then_some(*count);
                }
            }
            Ok(channels)
        })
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
                .map_err(|error| ActionError::Rejected(error.to_string()))?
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
                .map_err(|error| ActionError::Rejected(error.to_string()))
        })
    }

    /// Follows the channel whose invite link carries `invite`.
    pub fn follow_channel(&self, invite: String, cx: &App) -> Task<Result<Channel, ActionError>> {
        self.connection.run(cx, move |client| async move {
            let newsletter = client.newsletter();
            let found = newsletter
                .get_metadata_by_invite(&invite)
                .await
                .map_err(|error| ActionError::Rejected(error.to_string()))?;
            let mut channel = newsletter
                .join(&found.jid)
                .await
                .map(Channel::of)
                .map_err(|error| ActionError::Rejected(error.to_string()))?;
            if let Some(count) = subscriber_count(&client, channel.id.as_str()).await {
                channel.followers = (count > 0).then_some(count);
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
                .map_err(|error| ActionError::Rejected(error.to_string()))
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
                .map_err(|error| ActionError::Rejected(error.to_string()))
        })
    }
}

/// A MEX count as WhatsApp sends it: a JSON number, or a decimal
/// string for wider fields.
fn mex_count(value: &serde_json::Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_i64().and_then(|count| u64::try_from(count).ok()))
        .or_else(|| value.as_str().and_then(|count| count.trim().parse().ok()))
}

/// Every followed channel's follower count, by address, read from
/// the MEX answer itself (see `channels`). Empty when it cannot be
/// read: the counts stay unknown rather than showing zero.
async fn subscriber_counts(client: &Arc<Client>) -> HashMap<String, u64> {
    let mut variables = fetch_all_newsletters_metadata::Variables::default();
    variables.fetch_status_metadata = Some(false);
    variables.fetch_wamo_sub = Some(false);
    let request = mex_operation!(fetch_all_newsletters_metadata).request(variables);
    let data = match client.mex().execute(request).await {
        Ok(response) => response.data,
        Err(error) => {
            tracing::debug!(%error, "channel follower counts unavailable");
            return HashMap::new();
        }
    };
    let Some(newsletters) = data
        .as_ref()
        .and_then(|data| data["xwa2_newsletter_subscribed"].as_array())
    else {
        return HashMap::new();
    };
    newsletters
        .iter()
        .filter_map(|newsletter| {
            let id = newsletter["id"].as_str()?;
            let count = mex_count(&newsletter["thread_metadata"]["subscribers_count"])?;
            Some((id.to_owned(), count))
        })
        .collect()
}

/// One channel's follower count, read the same way.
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
    let response = client.mex().execute(request).await.ok()?;
    mex_count(&response.data?["xwa2_newsletter"]["thread_metadata"]["subscribers_count"])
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
