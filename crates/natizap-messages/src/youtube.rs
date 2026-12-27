//! A YouTube link's preview: thumbnail, title, channel and duration,
//! fetched once per video and kept on disk, so a chat full of links
//! never waits on the network to draw and never asks twice.

use std::fs;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, Asset};

const USER_AGENT: &str = concat!(
    "natizap/",
    env!("CARGO_PKG_VERSION"),
    " (+https://github.com/Murilinho145SG/natizap)"
);

/// What a YouTube card shows.
#[derive(Debug, Clone)]
pub(crate) struct YouTubePreview {
    pub(crate) title: String,
    pub(crate) channel: String,
    /// "12:34", when the watch page told us.
    pub(crate) duration: Option<String>,
    /// The kept thumbnail picture.
    pub(crate) thumbnail: Option<Arc<Path>>,
}

/// One video's preview, asked for by id and the folder previews are
/// kept in.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct YouTubeRequest {
    pub(crate) folder: Arc<Path>,
    pub(crate) video: String,
}

pub(crate) enum YouTubeAsset {}

impl Asset for YouTubeAsset {
    type Source = YouTubeRequest;
    type Output = Option<Arc<YouTubePreview>>;

    #[expect(
        clippy::manual_async_fn,
        reason = "an `async fn` would hold on to the `App`, and the fetch runs on another thread"
    )]
    fn load(
        request: YouTubeRequest,
        _: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static {
        async move { preview(&request).map(Arc::new) }
    }
}

/// The video id in `text`'s first YouTube link, with the link as
/// written: watch, youtu.be, shorts, live, embed and music links,
/// with or without a scheme.
pub(crate) fn video_in(text: &str) -> Option<(String, String)> {
    for word in text.split_whitespace() {
        let word = word.trim_matches(|c: char| {
            matches!(c, '<' | '>' | '(' | ')' | '[' | ']' | '"' | '\'' | ',' | ';')
        });
        if let Some(id) = video_id(word) {
            return Some((id, word.to_owned()));
        }
    }
    None
}

fn video_id(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    let (host, path) = rest.split_once('/')?;
    let host = host.strip_prefix("www.").unwrap_or(host).to_lowercase();
    let id = match host.as_str() {
        "youtu.be" => path.split(['?', '&', '#', '/']).next()?,
        "youtube.com" | "m.youtube.com" | "music.youtube.com" | "youtube-nocookie.com" => {
            if let Some(query) = path.strip_prefix("watch?") {
                query
                    .split('&')
                    .find_map(|pair| pair.strip_prefix("v="))?
                    .split(['#', '/'])
                    .next()?
            } else {
                let tail = ["shorts/", "live/", "embed/", "v/"]
                    .iter()
                    .find_map(|prefix| path.strip_prefix(prefix))?;
                tail.split(['?', '&', '#', '/']).next()?
            }
        }
        _ => return None,
    };
    (id.len() == 11
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
    .then(|| id.to_owned())
}

/// The preview of `request`'s video: the kept copy, or fetched and
/// kept. `None` offline or for a video YouTube will not describe;
/// the card then shows its placeholder and still opens the link.
fn preview(request: &YouTubeRequest) -> Option<YouTubePreview> {
    let kept = request.folder.join(format!("{}.json", request.video));
    if let Ok(bytes) = fs::read(&kept) {
        if let Some(found) = read_kept(&bytes, &request.folder, &request.video) {
            return Some(found);
        }
    }
    let fetched = fetch(&request.video)?;
    let _ = keep(&request.folder, &request.video, &fetched);
    Some(YouTubePreview {
        thumbnail: thumbnail_path(&request.folder, &request.video),
        title: fetched.title,
        channel: fetched.channel,
        duration: fetched.duration,
    })
}

struct Fetched {
    title: String,
    channel: String,
    duration: Option<String>,
    thumbnail: Option<Vec<u8>>,
}

fn fetch(video: &str) -> Option<Fetched> {
    // oEmbed names the video and its channel without an API key.
    let watch = format!("https://www.youtube.com/watch?v={video}");
    let oembed = format!(
        "https://www.youtube.com/oembed?url={}&format=json",
        percent(&watch)
    );
    let body = get(&oembed, 64 * 1024)?;
    let value: serde_json::Value = serde_json::from_slice(&body).ok()?;
    let title = value.get("title")?.as_str()?.trim().to_owned();
    let channel = value
        .get("author_name")
        .and_then(|name| name.as_str())
        .unwrap_or_default()
        .trim()
        .to_owned();
    if title.is_empty() {
        return None;
    }
    // The thumbnail address is fixed by the id; hqdefault always
    // exists. Duration only the watch page states, so it is asked
    // once and kept with the rest; either failing loses nothing else.
    let thumbnail = get(
        &format!("https://i.ytimg.com/vi/{video}/hqdefault.jpg"),
        512 * 1024,
    );
    let duration = get(&watch, 3 * 1024 * 1024)
        .and_then(|page| duration_of(&String::from_utf8_lossy(&page)));
    Some(Fetched {
        title,
        channel,
        duration,
        thumbnail,
    })
}

fn get(url: &str, limit: u64) -> Option<Vec<u8>> {
    ureq::get(url)
        .header("User-Agent", USER_AGENT)
        .config()
        .timeout_global(Some(Duration::from_secs(15)))
        .build()
        .call()
        .ok()?
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .ok()
}

/// `"lengthSeconds":"754"` in the watch page, as "12:34".
fn duration_of(page: &str) -> Option<String> {
    let rest = page.split("\"lengthSeconds\":\"").nth(1)?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    let seconds: u64 = digits.parse().ok()?;
    (seconds > 0).then(|| {
        let (hours, minutes, rest) = (seconds / 3600, seconds % 3600 / 60, seconds % 60);
        if hours > 0 {
            format!("{hours}:{minutes:02}:{rest:02}")
        } else {
            format!("{minutes}:{rest:02}")
        }
    })
}

fn percent(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

fn thumbnail_path(folder: &Path, video: &str) -> Option<Arc<Path>> {
    let path = folder.join(format!("{video}.jpg"));
    (path.is_file()
        && fs::metadata(&path).is_ok_and(|metadata| metadata.len() > 0))
    .then(|| Arc::from(path.as_path()))
}

/// Kept whole before taking its name, so a half preview is never read.
fn keep(folder: &Path, video: &str, fetched: &Fetched) -> std::io::Result<()> {
    fs::create_dir_all(folder)?;
    if let Some(bytes) = &fetched.thumbnail {
        let partial = folder.join(format!("{video}.jpg.part"));
        fs::write(&partial, bytes)?;
        fs::rename(&partial, folder.join(format!("{video}.jpg")))?;
    }
    let kept = serde_json::json!({
        "title": fetched.title,
        "channel": fetched.channel,
        "duration": fetched.duration,
    });
    let partial = folder.join(format!("{video}.json.part"));
    fs::write(&partial, kept.to_string())?;
    fs::rename(&partial, folder.join(format!("{video}.json")))
}

fn read_kept(bytes: &[u8], folder: &Path, video: &str) -> Option<YouTubePreview> {
    let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let title = value.get("title")?.as_str()?.trim().to_owned();
    if title.is_empty() {
        return None;
    }
    Some(YouTubePreview {
        title,
        channel: value
            .get("channel")
            .and_then(|name| name.as_str())
            .unwrap_or_default()
            .to_owned(),
        duration: value
            .get("duration")
            .and_then(|duration| duration.as_str())
            .map(str::to_owned),
        thumbnail: thumbnail_path(folder, video),
    })
}

/// Where previews are kept: beside the maps folder, in the data folder.
pub(crate) fn folder_beside(maps: &Path) -> Arc<Path> {
    let folder: PathBuf = maps
        .parent()
        .map_or_else(|| maps.join("youtube"), |parent| parent.join("youtube"));
    Arc::from(folder.as_path())
}

#[cfg(test)]
mod tests {
    use super::{duration_of, video_in};

    #[test]
    fn finds_every_youtube_link_shape() {
        for (text, id) in [
            ("see https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=4", "dQw4w9WgXcQ"),
            ("https://youtu.be/dQw4w9WgXcQ?si=x", "dQw4w9WgXcQ"),
            ("youtube.com/shorts/dQw4w9WgXcQ", "dQw4w9WgXcQ"),
            ("https://music.youtube.com/watch?v=dQw4w9WgXcQ", "dQw4w9WgXcQ"),
            ("(https://www.youtube.com/live/dQw4w9WgXcQ)", "dQw4w9WgXcQ"),
        ] {
            assert_eq!(video_in(text).map(|(id, _)| id).as_deref(), Some(id), "{text}");
        }
        assert_eq!(video_in("https://example.com/watch?v=dQw4w9WgXcQ"), None);
        assert_eq!(video_in("https://youtube.com/watch?v=short"), None);
        assert_eq!(video_in("no links here"), None);
    }

    #[test]
    fn reads_the_duration() {
        assert_eq!(
            duration_of(r#"{"lengthSeconds":"754"}"#).as_deref(),
            Some("12:34")
        );
        assert_eq!(
            duration_of(r#"{"lengthSeconds":"3723"}"#).as_deref(),
            Some("1:02:03")
        );
        assert_eq!(duration_of("nothing"), None);
    }
}
