//! Profile pictures of people and groups.

use std::sync::Arc;

use whatsapp_rust::http::HttpRequest;
use whatsapp_rust::prelude::Client;
use whatsapp_rust::wacore::iq::usync::UserInfo;
use whatsapp_rust::wacore_binary::JidExt as _;
use whatsapp_rust::{Jid, ProfilePictureRequest, ProfilePictureTarget, ProfilePictureType};

use crate::business::{self, Business};
use crate::{ActionError, ChatId};

/// What a person's or business's profile shows besides their picture.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Profile {
    /// Their about line, when they share it with this account.
    pub about: Option<String>,
    /// Their Meta username, without the `@`, when published.
    pub username: Option<String>,
    /// Set for business accounts.
    pub business: Option<Business>,
}

pub(crate) async fn profile(client: Arc<Client>, jid: Jid) -> Result<Profile, ActionError> {
    let rejected = |error: &dyn std::fmt::Display| ActionError::refused(error);
    let Some(info) = user_info(&client, &jid).await? else {
        // Not on WhatsApp, or it would not say: nothing to show.
        return Ok(Profile::default());
    };
    let business = if info.is_business {
        let name = info.verified_name.and_then(|verified| verified.name);
        Some(
            business::business(&client, &jid, name)
                .await
                .map_err(|error| rejected(&error))?,
        )
    } else {
        None
    };
    Ok(Profile {
        about: about_of(info.status),
        username: info
            .username
            .map(|name| name.to_string())
            .filter(|name| !name.trim().is_empty()),
        business,
    })
}

/// The about line of `jid`, if it shares one: the profile without the
/// business query behind it.
pub(crate) async fn about(client: Arc<Client>, jid: Jid) -> Result<Option<String>, ActionError> {
    Ok(user_info(&client, &jid)
        .await?
        .and_then(|info| about_of(info.status)))
}

/// What WhatsApp's contacts service says of `jid`, if anything. It limits
/// how often it may be asked.
async fn user_info(client: &Client, jid: &Jid) -> Result<Option<UserInfo>, ActionError> {
    Ok(client
        .contacts()
        .get_user_info(std::slice::from_ref(jid))
        .await
        .map_err(|error| ActionError::refused(&error))?
        .remove(jid))
}

fn about_of(status: Option<String>) -> Option<String> {
    status.filter(|about| !about.trim().is_empty())
}

/// The profile picture of `jid`, small or `full` size, or `None` when it has
/// none or hides it from this account.
pub(crate) async fn picture(
    client: Arc<Client>,
    jid: Jid,
    full: bool,
) -> Result<Option<Vec<u8>>, ActionError> {
    let rejected = |error: &dyn std::fmt::Display| ActionError::refused(error);
    // The preview is 96 pixels square, plenty for avatars and a fraction of
    // the full picture's size.
    let size = if full {
        ProfilePictureType::Full
    } else {
        ProfilePictureType::Preview
    };
    let target = if jid.is_group() {
        ProfilePictureTarget::Group(&jid)
    } else {
        ProfilePictureTarget::Contact(&jid)
    };
    let Some(picture) = client
        .pictures()
        .lookup(ProfilePictureRequest::new(target, size))
        .await
        .map_err(|error| rejected(&error))?
        .into_found()
    else {
        return Ok(None);
    };
    let response = client
        .http_client()
        .execute(HttpRequest::get(picture.url))
        .await
        .map_err(|error| rejected(&error))?;
    if !(200..300).contains(&response.status_code) {
        return Err(ActionError::Rejected(format!(
            "the picture server answered {}",
            response.status_code
        )));
    }
    Ok(Some(response.body))
}

/// What a pairing ask learned: the LID/phone pairs, and each
/// person's Meta username (without `@`) by the address asked
/// under and its pair, where WhatsApp publishes one. The
/// username rode in the same contacts answer all along and was
/// thrown away, leaving a non-contact a bare number.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LidPairs {
    pub pairs: Vec<(ChatId, ChatId)>,
    pub usernames: Vec<(ChatId, String)>,
}

/// The LID and phone-number pair for each of `jids` WhatsApp will
/// disclose: first from the mappings the library already keeps on
/// disk (learned from messages, history and app-state, but never
/// read back by the chat list), then one batched contacts query
/// for the rest. A saved contact whose name arrived under one
/// address while their chat sits under the other stays raw and
/// split until this pairing is learned.
pub(crate) async fn lid_pairs(
    client: std::sync::Arc<Client>,
    jids: Vec<Jid>,
) -> Result<LidPairs, ActionError> {
    let mut pairs: Vec<(ChatId, ChatId)> = Vec::new();
    let mut usernames: Vec<(ChatId, String)> = Vec::new();
    let mut missing = Vec::new();
    for jid in &jids {
        match client.get_lid_pn_entry(jid).await {
            Ok(Some(mapping)) => pairs.push((
                ChatId::new(&format!("{}@lid", mapping.lid)),
                ChatId::new(&format!("{}@s.whatsapp.net", mapping.phone_number)),
            )),
            _ => missing.push(jid.clone()),
        }
    }
    if !missing.is_empty() {
        let info = client
            .contacts()
            .get_user_info(&missing)
            .await
            .map_err(|error| ActionError::refused(&error))?;
        for entry in info.values() {
            if let Some(username) = entry
                .username
                .as_deref()
                .map(str::trim)
                .filter(|name| !name.is_empty())
            {
                usernames.push((ChatId::new(&entry.jid.to_string()), username.to_owned()));
                if let Some(lid) = &entry.lid {
                    usernames.push((ChatId::new(&lid.to_string()), username.to_owned()));
                }
                if let Some(pn) = &entry.pn_jid {
                    usernames.push((ChatId::new(&pn.to_string()), username.to_owned()));
                }
            }
            let pair = match (&entry.lid, &entry.pn_jid) {
                (Some(lid), Some(pn)) => Some((lid.clone(), pn.clone())),
                (Some(lid), None) if entry.jid.to_string().ends_with("@s.whatsapp.net") => {
                    Some((lid.clone(), entry.jid.clone()))
                }
                (None, Some(pn)) if entry.jid.to_string().ends_with("@lid") => {
                    Some((entry.jid.clone(), pn.clone()))
                }
                _ => None,
            };
            if let Some((lid, pn)) = pair {
                pairs.push((ChatId::new(&lid.to_string()), ChatId::new(&pn.to_string())));
            }
        }
    }
    pairs.sort();
    pairs.dedup();
    usernames.sort();
    usernames.dedup();
    Ok(LidPairs { pairs, usernames })
}
