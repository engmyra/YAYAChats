//! A link's preview, as the sender's phone made it, ready to draw.

use std::sync::Arc;

use gpui::{Image, SharedString};
use natizap_protocol::{ContentKind, LinkPreview};

use crate::preview::preview;

/// The card a link in a message shows: the page's picture, title and
/// description, and the site it is on.
#[derive(Debug, Clone)]
pub(crate) struct LinkCard {
    /// The link, opened on a click.
    pub(crate) url: String,
    /// The site the page is on: "jardimurbano.com.br".
    pub(crate) site: Option<SharedString>,
    pub(crate) title: Option<SharedString>,
    pub(crate) description: Option<SharedString>,
    /// The page's picture, small.
    pub(crate) picture: Option<Arc<Image>>,
    /// The YouTube video id, when the link is a YouTube video: its
    /// card fetches and keeps its own preview.
    pub(crate) youtube: Option<String>,
}

impl LinkCard {
    /// The card for `preview`, when it has a link to open.
    pub(super) fn of(preview_of: &LinkPreview) -> Option<Self> {
        let url = preview_of.url.clone().filter(|url| !url.is_empty())?;
        let text = |text: &Option<String>| {
            text.as_deref()
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(|text| SharedString::from(text.to_owned()))
        };
        Some(Self {
            site: site(&url).map(Into::into),
            title: text(&preview_of.title),
            description: text(&preview_of.description),
            picture: preview_of
                .thumbnail
                .clone()
                .filter(|bytes| !bytes.is_empty())
                .map(|bytes| preview(ContentKind::Photo, bytes)),
            youtube: crate::youtube::video_in(&url).map(|(id, _)| id),
            url,
        })
    }
}

/// The site `url` is on, without its scheme, "www." or path.
fn site(url: &str) -> Option<String> {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next()?;
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
    let host = host.split(':').next()?;
    let host = host.strip_prefix("www.").unwrap_or(host);
    (!host.is_empty()).then(|| host.to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::site;

    #[test]
    fn names_the_site_a_link_is_on() {
        assert_eq!(
            site("https://www.JardimUrbano.com.br/horta?x=1").as_deref(),
            Some("jardimurbano.com.br")
        );
        assert_eq!(site("youtu.be/abc").as_deref(), Some("youtu.be"));
        assert_eq!(
            site("http://user@host.com:8080/").as_deref(),
            Some("host.com")
        );
        assert_eq!(site("https://"), None);
    }
}

impl LinkCard {
    /// The card for a message: the sender's preview when it has one,
    /// else a YouTube card for a YouTube link in its text, which the
    /// phone would have previewed and a plain text send does not.
    pub(super) fn of_message(
        preview_of: Option<&LinkPreview>,
        text: Option<&str>,
    ) -> Option<Self> {
        if let Some((video, url)) = text.and_then(crate::youtube::video_in) {
            return Some(Self {
                url,
                site: Some("youtube.com".into()),
                title: None,
                description: None,
                picture: None,
                youtube: Some(video),
            });
        }
        preview_of.and_then(Self::of)
    }
}
