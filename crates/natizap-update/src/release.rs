//! natizap's releases on GitHub: which one is the newest, and fetching one
//! of its files, checked against the checksums published beside it, which
//! are believed only when natizap's release key signed them.

use std::fs::File;
use std::io::{BufWriter, Read as _, Write as _};
use std::path::Path;

use minisign_verify::{PublicKey, Signature};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest as _, Sha256};

use crate::UpdateError;

/// The file listing each release file's SHA-256, as `sha256sum` writes it.
const CHECKSUMS: &str = "SHA256SUMS";

/// The minisign signature of [`CHECKSUMS`], made off GitHub by
/// `scripts/sign-release.sh`: whoever can change a release can change its
/// checksums too, but not sign them.
const SIGNATURE: &str = "SHA256SUMS.minisig";

/// The public half of natizap's release key; the secret half never leaves
/// the maintainer's computer.
const RELEASE_KEY: &str = include_str!("../release.pub");

/// The only repository updates come from: Mahmoud's YAYAChats fork,
/// never upstream natizap. Named here, not read from the workspace
/// metadata, so merging an upstream change cannot point the updater
/// back at upstream and overwrite this fork with it.
const REPOSITORY: &str = "engmyra/YAYAChats";

/// GitHub's API refuses requests that do not name their client.
const USER_AGENT: &str = "natizap-updater";

/// A published release whose checksums natizap's release key signed: one
/// that is not is never offered, not even to download by hand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Release {
    pub(crate) version: Version,
    /// The release's page, to download it by hand.
    pub(crate) page: String,
    /// Its release notes as plain text, for the changelog card
    /// shown once after the update installs.
    pub(crate) notes: String,
    assets: Vec<Asset>,
    /// Its [`CHECKSUMS`], as signed.
    sums: String,
}

/// A release as GitHub lists it, not yet checked.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Listed {
    version: Version,
    page: String,
    notes: String,
    assets: Vec<Asset>,
}

/// A file of a release.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct Asset {
    pub(crate) name: String,
    #[serde(rename = "browser_download_url")]
    url: String,
}

/// The fields of GitHub's release JSON natizap reads.
#[derive(Debug, Deserialize)]
struct Published {
    tag_name: String,
    html_url: String,
    body: Option<String>,
    assets: Vec<Asset>,
}

impl Release {
    /// The newest release, asked of GitHub.
    pub(crate) fn latest() -> Result<Self, UpdateError> {
        let body = ureq::get(format!(
            "https://api.github.com/repos/{REPOSITORY}/releases/latest"
        ))
        .header("User-Agent", USER_AGENT)
        .header("Accept", "application/vnd.github+json")
        .call()?
        .body_mut()
        .read_to_string()?;
        let listed = Listed::parse(&body)?;
        let sums = listed.text(CHECKSUMS)?;
        let signature = listed.text(SIGNATURE)?;
        signed(&sums, &signature, &listed.version, RELEASE_KEY)?;
        Ok(Self {
            version: listed.version,
            page: listed.page,
            notes: listed.notes,
            assets: listed.assets,
            sums,
        })
    }

    /// The release notes for `version`, asked of GitHub by its tag:
    /// for a copy updated by hand, or by a version from before the
    /// notes were kept beside the download, so its first start can
    /// still show the changelog card once. Display only; nothing is
    /// installed from this answer.
    pub(crate) fn notes_for(version: &Version) -> Result<String, UpdateError> {
        let body = ureq::get(format!(
            "https://api.github.com/repos/{REPOSITORY}/releases/tags/v{version}"
        ))
        .header("User-Agent", USER_AGENT)
        .header("Accept", "application/vnd.github+json")
        .call()?
        .body_mut()
        .read_to_string()?;
        let listed = Listed::parse(&body)?;
        if listed.version != *version {
            return Err(UpdateError::Version(listed.version.to_string()));
        }
        Ok(listed.notes)
    }

    /// The file whose name ends with `suffix`, e.g. `_arm64.deb`.
    pub(crate) fn asset(&self, suffix: &str) -> Option<&Asset> {
        find_asset(&self.assets, suffix)
    }

    /// Downloads `asset` to `destination`, checking it against the
    /// release's checksums. A copy already there from an earlier
    /// look (the update was put off with Later, auto update was
    /// off, or installing failed) is kept when its checksum still
    /// matches, so the package itself is never downloaded twice;
    /// only the small release answer is asked again. The download
    /// lands in a `.part` file beside the destination and is
    /// renamed over it only once its checksum matches, so closing
    /// YAYAChats mid-download leaves no half package where the
    /// installer would be run from.
    pub(crate) fn download(&self, asset: &Asset, destination: &Path) -> Result<(), UpdateError> {
        let expected = checksum_in(&self.sums, &asset.name)
            .ok_or_else(|| UpdateError::Missing(format!("{CHECKSUMS}: {}", asset.name)))?;
        if file_checksum(destination).as_deref() == Some(expected.as_str()) {
            tracing::info!(file = %asset.name, "update package already downloaded, keeping it");
            return Ok(());
        }
        let mut part_name = destination.as_os_str().to_owned();
        part_name.push(".part");
        let part = std::path::PathBuf::from(part_name);
        if file_checksum(&part).as_deref() != Some(expected.as_str()) {
            let mut response = ureq::get(&asset.url)
                .header("User-Agent", USER_AGENT)
                .call()?;
            let mut reader = response.body_mut().as_reader();
            let mut file = BufWriter::new(File::create(&part)?);
            let mut hasher = Sha256::new();
            let mut buffer = vec![0; 64 * 1024];
            loop {
                let read = reader.read(&mut buffer)?;
                if read == 0 {
                    break;
                }
                hasher.update(&buffer[..read]);
                file.write_all(&buffer[..read])?;
            }
            file.flush()?;
            drop(file);
            if hex(&hasher.finalize()) != expected {
                std::fs::remove_file(&part)?;
                return Err(UpdateError::Checksum(asset.name.clone()));
            }
        }
        // Windows will not rename over a file that is there.
        if destination.exists() {
            std::fs::remove_file(destination)?;
        }
        std::fs::rename(&part, destination)?;
        Ok(())
    }
}

impl Listed {
    fn parse(json: &str) -> Result<Self, UpdateError> {
        let published: Published = serde_json::from_str(json)?;
        // A release page outside the fork is never offered, however
        // the answer arrived: upstream must not replace YAYAChats.
        if !published
            .html_url
            .starts_with(&format!("https://github.com/{REPOSITORY}/"))
        {
            return Err(UpdateError::WrongRepository(published.html_url));
        }
        let version = published.tag_name.trim_start_matches('v');
        Ok(Self {
            version: Version::parse(version)
                .map_err(|_| UpdateError::Version(published.tag_name.clone()))?,
            page: published.html_url,
            notes: clean_notes(published.body.as_deref()),
            assets: published.assets,
        })
    }

    /// The release's small text file `name`.
    fn text(&self, name: &str) -> Result<String, UpdateError> {
        let asset =
            find_asset(&self.assets, name).ok_or_else(|| UpdateError::Missing(name.to_owned()))?;
        Ok(ureq::get(&asset.url)
            .header("User-Agent", USER_AGENT)
            .call()?
            .body_mut()
            .read_to_string()?)
    }
}

/// The SHA-256 of the file at `path`, when it can be read.
fn file_checksum(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).ok()?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Some(hex(&hasher.finalize()))
}

/// A release body as the plain text the changelog card shows:
/// Markdown headings and bullets flattened, emphasis marks
/// dropped, and the whole capped so a long body cannot make the
/// card endless (the card scrolls what is kept).
fn clean_notes(body: Option<&str>) -> String {
    let mut lines: Vec<String> = Vec::new();
    for raw in body.unwrap_or_default().lines() {
        let mut line = raw.trim().trim_start_matches('#').trim().to_owned();
        for bullet in ["- ", "* ", "+ "] {
            if let Some(rest) = line.strip_prefix(bullet) {
                line = format!("\u{2022} {}", rest.trim());
                break;
            }
        }
        line = line.replace("**", "").replace('`', "");
        if line.is_empty() && lines.last().is_some_and(|last: &String| last.is_empty()) {
            continue;
        }
        lines.push(line);
        if lines.len() >= 60 {
            break;
        }
    }
    while lines.first().is_some_and(|line| line.is_empty()) {
        lines.remove(0);
    }
    while lines.last().is_some_and(|line| line.is_empty()) {
        lines.pop();
    }
    let mut notes = lines.join("\n");
    if notes.chars().count() > 6000 {
        notes = notes.chars().take(6000).collect();
        notes.push_str("\n\u{2026}");
    }
    notes
}

/// The file of `assets` whose name ends with `suffix`.
fn find_asset<'a>(assets: &'a [Asset], suffix: &str) -> Option<&'a Asset> {
    assets.iter().find(|asset| asset.name.ends_with(suffix))
}

/// Whether `signature` is `key`'s signature of `sums`, made for `version`.
/// The version is in the signature's trusted comment: otherwise an older
/// release's checksums, signed in their day, would install that release.
fn signed(sums: &str, signature: &str, version: &Version, key: &str) -> Result<(), UpdateError> {
    let key = PublicKey::decode(key)?;
    let signature = Signature::decode(signature)?;
    // Only prehashed signatures, the kind minisign makes since 0.8.
    key.verify(sums.as_bytes(), &signature, false)?;
    let signed_for = signature.trusted_comment();
    if signed_for != format!("natizap {version}") {
        return Err(UpdateError::SignedFor(signed_for.to_owned()));
    }
    Ok(())
}

/// The checksum `sums`, a `sha256sum` listing, gives for `name`.
fn checksum_in(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let (sum, file) = line.split_once(char::is_whitespace)?;
        // `sha256sum` marks files read in binary mode with a star.
        (file.trim_start().trim_start_matches('*') == name).then(|| sum.to_ascii_lowercase())
    })
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_version_and_files_of_a_release() {
        let json = r#"{
            "tag_name": "v0.2.1",
            "html_url": "https://github.com/engmyra/YAYAChats/releases/tag/v0.2.1",
            "body": "What is new\n- **Faster** chats\n- Calls",
            "assets": [
                {"name": "natizap_0.2.1_amd64.deb", "browser_download_url": "https://x/deb"},
                {"name": "SHA256SUMS", "browser_download_url": "https://x/sums"}
            ]
        }"#;
        let release = Listed::parse(json);
        assert_eq!(
            release.as_ref().ok().map(|release| (
                release.version.to_string(),
                find_asset(&release.assets, "_amd64.deb")
            )),
            Some((
                "0.2.1".to_owned(),
                Some(&Asset {
                    name: "natizap_0.2.1_amd64.deb".into(),
                    url: "https://x/deb".into(),
                })
            ))
        );
    }

    #[test]
    fn release_notes_are_plain_text_for_the_changelog_card() {
        assert_eq!(
            clean_notes(Some("## What is new\n\n- **Faster** chats\n- `Calls`\n")),
            "What is new\n\n\u{2022} Faster chats\n\u{2022} Calls"
        );
        assert_eq!(clean_notes(None), "");
    }

    #[test]
    fn refuses_a_release_outside_the_fork() {
        let json = r#"{
            "tag_name": "v9.9.9",
            "html_url": "https://github.com/Murilinho145SG/natizap/releases/tag/v9.9.9",
            "assets": []
        }"#;
        assert!(matches!(
            Listed::parse(json),
            Err(UpdateError::WrongRepository(_))
        ));
    }

    /// A key made for these tests alone, and what it signed.
    const TEST_KEY: &str = "untrusted comment: minisign public key 9D18C67DC675E7DE
RWTe53XGfcYYnZYbgfNWiHMNvtn95uVA6WiL9IwPUAMQjGsbu/6k08Fv
";
    const TEST_SUMS: &str = "ab12  natizap_0.2.1_amd64.deb\n";
    const TEST_SIGNATURE: &str = "untrusted comment: signature from minisign secret key
RUTe53XGfcYYnWzJuq917FOMsJdSszB/2w48jPjyNZcqVNgQ3hAQwXmOV37NQfv370idjQwlYGCOUq2F+35nhC5ZWc5kotEgtAA=
trusted comment: natizap 0.2.1
Qo3BZpYIDZbLJaH+W/kT1YYMv6z4YMFasEm3fs9M/tP/D0rOIu5HaktFwG6wyy6mLt4NlLB0sqMDaejwSaCZCA==
";

    fn version(text: &str) -> Version {
        Version::parse(text).unwrap_or_else(|_| Version::new(0, 0, 0))
    }

    #[test]
    fn believes_checksums_signed_for_their_release() {
        assert!(signed(TEST_SUMS, TEST_SIGNATURE, &version("0.2.1"), TEST_KEY).is_ok());
    }

    #[test]
    fn refuses_checksums_changed_after_signing() {
        let changed = TEST_SUMS.replace("ab12", "ab13");
        assert!(matches!(
            signed(&changed, TEST_SIGNATURE, &version("0.2.1"), TEST_KEY),
            Err(UpdateError::Unsigned(_))
        ));
    }

    #[test]
    fn refuses_a_signature_made_for_another_release() {
        assert!(matches!(
            signed(TEST_SUMS, TEST_SIGNATURE, &version("0.3.0"), TEST_KEY),
            Err(UpdateError::SignedFor(_))
        ));
    }

    #[test]
    fn refuses_checksums_signed_by_another_key() {
        assert!(matches!(
            signed(TEST_SUMS, TEST_SIGNATURE, &version("0.2.1"), RELEASE_KEY),
            Err(UpdateError::Unsigned(_))
        ));
    }

    #[test]
    fn release_key_is_a_minisign_public_key() {
        assert!(PublicKey::decode(RELEASE_KEY).is_ok());
    }

    #[test]
    fn finds_a_files_checksum_in_a_sha256sum_listing() {
        let sums = "AB12  natizap.AppImage\ncd34 *natizap-setup.exe\n";
        assert_eq!(
            checksum_in(sums, "natizap-setup.exe").as_deref(),
            Some("cd34")
        );
        assert_eq!(
            checksum_in(sums, "natizap.AppImage").as_deref(),
            Some("ab12")
        );
        assert_eq!(checksum_in(sums, "other"), None);
    }
}
