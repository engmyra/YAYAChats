//! Cloud backups: the same sealed backup file, kept in the app's own
//! folder in the user's Google Drive (`drive.appdata`) or OneDrive
//! (`Files.ReadWrite.AppFolder`) instead of a folder on this computer.
//! Nothing readable leaves the computer: the file is sealed before it is
//! uploaded, and the sign-in tokens live in `cloud.conf`, which a backup
//! never includes.
//!
//! Sign-in is OAuth 2.0 with PKCE through a loopback redirect: the
//! browser opens the provider's page, and the provider sends the code
//! back to a listener on 127.0.0.1. Uploads use each provider's
//! resumable session in chunks, with the session kept in
//! `cloud-upload.conf` beside the staged file, so an interrupted upload
//! — the app closed, the network gone — picks up where it stopped.
//! Downloads resume the same way, into a `.partial` file fetched with
//! `Range` requests.
//!
//! Google sign-in always uses YAYAChats' own built-in desktop client
//! ([`GOOGLE_CLIENT_ID_CURRENT`]): a stale `YAYACHATS_GOOGLE_CLIENT_ID`
//! or `google_client_id` in `cloud.conf` — left over from the old
//! AlexYoutube project — must not send the user to that project's
//! sign-in page again, so neither overrides it, and a saved old ID is
//! migrated to the current one when `cloud.conf` loads. Tokens issued
//! under the old client cannot refresh under the new one, so they are
//! dropped at the same time and Google asks to connect once more.
//! OneDrive's client ID is still a placeholder: replace it or set
//! `YAYACHATS_ONEDRIVE_CLIENT_ID` (or the matching `cloud.conf` line).
//! Google desktop clients are also issued a client secret, which its
//! token endpoint asks for even though it is not secret for an
//! installed app: the built-in secret when one is entered, else
//! `YAYACHATS_GOOGLE_CLIENT_SECRET` or `cloud.conf`.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Deserialize;
use sha2::{Digest as _, Sha256};

use crate::BackupError;
use crate::preferences::{Destination, Kind};

/// YAYAChats' Google desktop client ID; `YAYACHATS_GOOGLE_CLIENT_ID`
/// overrides it.
const GOOGLE_CLIENT_ID: &str =
    "787484051916-pj2hpnerjg6i4042d81jnbcgi5uu9p9d.apps.googleusercontent.com";
/// Placeholder: the secret issued with that client (not confidential for
/// an installed app), or set `YAYACHATS_GOOGLE_CLIENT_SECRET`.
const GOOGLE_CLIENT_SECRET: &str = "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";
/// Placeholder: replace with the Microsoft public client's ID, or set
/// `YAYACHATS_ONEDRIVE_CLIENT_ID`.
const ONEDRIVE_CLIENT_ID: &str = "REPLACE-WITH-MICROSOFT-PUBLIC-CLIENT-ID";
/// YAYAChats' current Google desktop client ID (the YAYAChats
/// project, Drive API enabled). This is the ID every Google
/// sign-in and token refresh uses; nothing overrides it.
const GOOGLE_CLIENT_ID_CURRENT: &str =
    "1033571830400-hapdd9j3iusuo6k6kmmha8d92576sdg8.apps.googleusercontent.com";
/// The old AlexYoutube project's client ID, kept only so a saved
/// copy of it (and tokens issued under it) can be recognised and
/// migrated away from. Never used to sign in.
const GOOGLE_CLIENT_ID_OLD: &str =
    "787484051916-pj2hpnerjg6i4042d81jnbcgi5uu9p9d.apps.googleusercontent.com";

/// Where tokens and the backup password are kept, in the data folder.
/// Never backed up (see `archive`'s left-out list).
pub(crate) const CONF: &str = "cloud.conf";
/// Where an unfinished upload's session is kept. Never backed up.
const UPLOAD_STATE: &str = "cloud-upload.conf";
/// Where a cloud backup is packed before uploading, and downloaded to
/// before restoring. Never backed up.
pub(crate) const STAGING: &str = "cloud-staging";
/// Upload chunk: a multiple of Google's 256 KiB and OneDrive's 320 KiB.
const CHUNK: u64 = 5 * 1024 * 1024;
const AGENT: &str = "YAYAChats backup";

fn cloud_error(message: impl Into<String>) -> BackupError {
    BackupError::Cloud(message.into())
}

/// A cloud account backups can go to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Provider {
    GoogleDrive,
    OneDrive,
}

impl Provider {
    pub(crate) fn of(destination: Destination) -> Option<Self> {
        match destination {
            Destination::Local => None,
            Destination::GoogleDrive => Some(Self::GoogleDrive),
            Destination::OneDrive => Some(Self::OneDrive),
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::GoogleDrive => "Google Drive",
            Self::OneDrive => "OneDrive",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::GoogleDrive => "google",
            Self::OneDrive => "onedrive",
        }
    }
}

/// One backup as the cloud lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CloudBackup {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) size: u64,
    /// When the provider says it was last changed, as it says it.
    pub(crate) modified: String,
    /// OneDrive's pre-authenticated download address, when listed.
    download_url: Option<String>,
}

impl CloudBackup {
    /// Which of the two backups this is, by its name.
    pub(crate) fn kind(&self) -> Kind {
        Kind::of_name(&self.name)
    }
}

/// What `cloud.conf` holds: sign-in tokens, the backup password (kept
/// only on this computer so scheduled backups can run; never backed up
/// or uploaded), and optional client-ID overrides.
#[derive(Debug, Default, Clone)]
pub(crate) struct CloudConf {
    values: HashMap<String, String>,
}

impl CloudConf {
    pub(crate) fn load(data_dir: &Path) -> Self {
        let text = fs::read_to_string(data_dir.join(CONF)).unwrap_or_default();
        let mut conf = Self {
            values: text
                .lines()
                .filter_map(|line| line.split_once('='))
                .map(|(key, value)| (key.trim().to_owned(), value.trim().to_owned()))
                .collect(),
        };
        conf.migrate_google_client(data_dir);
        conf
    }

    /// Moves a saved Google client ID off the old AlexYoutube
    /// project onto [`GOOGLE_CLIENT_ID_CURRENT`], once: the saved
    /// ID becomes the current one, and Google tokens not recorded
    /// as issued under the current client are dropped, since a
    /// refresh token only refreshes under the client it was issued
    /// to — keeping them would fail every backup instead of asking
    /// to connect once more. Signing in again records the current
    /// ID beside the new tokens (see `store_tokens`), so this
    /// never repeats. An old ID in the environment cannot be
    /// rewritten, but it is ignored: see `client_id`.
    fn migrate_google_client(&mut self, data_dir: &Path) {
        let saved = self.get("google_client_id").map(str::to_owned);
        let stale_tokens = self.connected(Provider::GoogleDrive)
            && saved.as_deref() != Some(GOOGLE_CLIENT_ID_CURRENT);
        if saved.as_deref() == Some(GOOGLE_CLIENT_ID_CURRENT) && !stale_tokens {
            return;
        }
        if saved.is_none() && !stale_tokens {
            return;
        }
        if saved.as_deref() == Some(GOOGLE_CLIENT_ID_OLD) {
            tracing::info!("migrating the saved Google client ID off the old project");
        }
        if stale_tokens {
            for suffix in ["access", "refresh", "expiry"] {
                self.set(&format!("google_{suffix}"), None);
            }
            tracing::info!(
                "dropped Google tokens issued under the old client; connect Google again"
            );
        }
        self.set(
            "google_client_id",
            Some(GOOGLE_CLIENT_ID_CURRENT.to_owned()),
        );
        if let Err(error) = self.save(data_dir) {
            tracing::error!(%error, "could not save the migrated Google client ID");
        }
    }

    fn save(&self, data_dir: &Path) -> Result<(), BackupError> {
        let path = data_dir.join(CONF);
        let mut keys: Vec<&String> = self.values.keys().collect();
        keys.sort();
        let mut text = String::new();
        for key in keys {
            text.push_str(&format!("{key}={}\n", self.values[key]));
        }
        // Write beside and rename, so a crash cannot leave half a file
        // of tokens behind.
        let partial = data_dir.join("cloud.conf.partial");
        fs::write(&partial, text).map_err(|e| BackupError::io(&partial, e))?;
        fs::rename(&partial, &path).map_err(|e| BackupError::io(&path, e))
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.values
            .get(key)
            .map(String::as_str)
            .filter(|v| !v.is_empty())
    }

    fn set(&mut self, key: &str, value: Option<String>) {
        match value {
            Some(value) if !value.is_empty() => {
                self.values.insert(key.to_owned(), value);
            }
            _ => {
                self.values.remove(key);
            }
        }
    }

    /// The backup password kept on this computer, if one is set.
    pub(crate) fn password(&self) -> Option<&str> {
        self.get("password")
    }

    pub(crate) fn set_password(&mut self, data_dir: &Path, password: Option<&str>) {
        self.set("password", password.map(str::to_owned));
        if let Err(error) = self.save(data_dir) {
            tracing::error!(%error, "could not save the cloud settings");
        }
    }

    /// Whether `provider` is signed in (a refresh token is kept).
    pub(crate) fn connected(&self, provider: Provider) -> bool {
        self.get(&format!("{}_refresh", provider.key())).is_some()
    }

    pub(crate) fn disconnect(&mut self, data_dir: &Path, provider: Provider) {
        for suffix in ["access", "refresh", "expiry"] {
            self.set(&format!("{}_{suffix}", provider.key()), None);
        }
        if let Err(error) = self.save(data_dir) {
            tracing::error!(%error, "could not save the cloud settings");
        }
    }

    /// The OAuth client ID for `provider`. Google's is always the
    /// built-in [`GOOGLE_CLIENT_ID_CURRENT`]: an environment or
    /// `cloud.conf` override left over from the old AlexYoutube
    /// project must not resurrect its sign-in page. OneDrive's is
    /// environment first, then `cloud.conf`, then the built-in
    /// constant; `None` while it is still the placeholder.
    fn client_id(&self, provider: Provider) -> Option<String> {
        if provider == Provider::GoogleDrive {
            return Some(GOOGLE_CLIENT_ID_CURRENT.to_owned());
        }
        let id = std::env::var("YAYACHATS_ONEDRIVE_CLIENT_ID")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .or_else(|| self.get("onedrive_client_id").map(str::to_owned))
            .unwrap_or_else(|| ONEDRIVE_CLIENT_ID.to_owned());
        (!id.starts_with("REPLACE-WITH")).then_some(id)
    }

    fn client_secret(&self, provider: Provider) -> Option<String> {
        if provider != Provider::GoogleDrive {
            return None;
        }
        // The secret entered with the current client wins over an
        // environment or saved one, which may still be the old
        // project's and would not pair with the current ID. With
        // no built-in secret entered, those still supply it.
        (!GOOGLE_CLIENT_SECRET.is_empty())
            .then(|| GOOGLE_CLIENT_SECRET.to_owned())
            .or_else(|| {
                std::env::var("YAYACHATS_GOOGLE_CLIENT_SECRET")
                    .ok()
                    .filter(|v| !v.trim().is_empty())
            })
            .or_else(|| self.get("google_client_secret").map(str::to_owned))
    }

    /// Whether this build can sign in to `provider` at all.
    pub(crate) fn configured(&self, provider: Provider) -> bool {
        self.client_id(provider).is_some()
    }

    fn store_tokens(
        &mut self,
        data_dir: &Path,
        provider: Provider,
        tokens: &Tokens,
    ) -> Result<(), BackupError> {
        let key = provider.key();
        self.set(&format!("{key}_access"), Some(tokens.access_token.clone()));
        if let Some(refresh) = &tokens.refresh_token {
            self.set(&format!("{key}_refresh"), Some(refresh.clone()));
        }
        let expiry = crate::keeper::now() + tokens.expires_in.unwrap_or(3600);
        self.set(&format!("{key}_expiry"), Some(expiry.to_string()));
        if provider == Provider::GoogleDrive {
            // Record which client these tokens were issued under,
            // so the old-client migration leaves them alone.
            self.set(
                "google_client_id",
                Some(GOOGLE_CLIENT_ID_CURRENT.to_owned()),
            );
        }
        self.save(data_dir)
    }

    /// A live access token for `provider`, refreshed first when the kept
    /// one is about to run out.
    fn access_token(&mut self, data_dir: &Path, provider: Provider) -> Result<String, BackupError> {
        let key = provider.key();
        let expiry: i64 = self
            .get(&format!("{key}_expiry"))
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        if expiry > crate::keeper::now() + 60 {
            if let Some(access) = self.get(&format!("{key}_access")) {
                return Ok(access.to_owned());
            }
        }
        let refresh = self
            .get(&format!("{key}_refresh"))
            .map(str::to_owned)
            .ok_or_else(|| {
                cloud_error(format!(
                    "not signed in to {} — connect it first",
                    provider.name()
                ))
            })?;
        let client_id = self
            .client_id(provider)
            .ok_or_else(|| not_configured(provider))?;
        let mut form = vec![
            ("client_id", client_id.as_str()),
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh.as_str()),
        ];
        let secret = self.client_secret(provider);
        if let Some(secret) = &secret {
            form.push(("client_secret", secret.as_str()));
        }
        if provider == Provider::OneDrive {
            form.push(("scope", ONEDRIVE_SCOPE));
        }
        let tokens = token_request(provider, &form)?;
        self.store_tokens(data_dir, provider, &tokens)?;
        Ok(tokens.access_token)
    }
}

fn not_configured(provider: Provider) -> BackupError {
    cloud_error(format!(
        "{} is not set up in this build yet (no OAuth client ID) — \
         see the placeholders in natizap-backup's cloud module",
        provider.name()
    ))
}

const GOOGLE_SCOPE: &str = "https://www.googleapis.com/auth/drive.appdata";
const ONEDRIVE_SCOPE: &str = "Files.ReadWrite.AppFolder offline_access";

#[derive(Debug, Deserialize)]
struct Tokens {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: Option<i64>,
}

fn token_url(provider: Provider) -> &'static str {
    match provider {
        Provider::GoogleDrive => "https://oauth2.googleapis.com/token",
        Provider::OneDrive => "https://login.microsoftonline.com/common/oauth2/v2.0/token",
    }
}

fn token_request(provider: Provider, form: &[(&str, &str)]) -> Result<Tokens, BackupError> {
    let body = form
        .iter()
        .map(|(key, value)| format!("{}={}", encode(key), encode(value)))
        .collect::<Vec<_>>()
        .join("&");
    let mut response = ureq::post(token_url(provider))
        .header("User-Agent", AGENT)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .config()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(60)))
        .build()
        .send(body.as_str())
        .map_err(|e| cloud_error(format!("{} sign-in failed: {e}", provider.name())))?;
    let status = response.status().as_u16();
    let text = response
        .body_mut()
        .with_config()
        .limit(1024 * 1024)
        .read_to_string()
        .map_err(|e| cloud_error(format!("{} sign-in failed: {e}", provider.name())))?;
    if status != 200 {
        return Err(cloud_error(format!(
            "{} sign-in was refused (HTTP {status}): {}",
            provider.name(),
            brief(&text)
        )));
    }
    serde_json::from_str(&text).map_err(|_| {
        cloud_error(format!(
            "{} sent an unreadable sign-in answer",
            provider.name()
        ))
    })
}

/// The first line of a provider's error body, kept short for the page.
fn brief(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default().trim();
    line.chars().take(200).collect()
}

/// Percent-encodes for a query string or form body.
fn encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn random_text(bytes: usize) -> Result<String, BackupError> {
    let mut buf = vec![0_u8; bytes];
    getrandom::fill(&mut buf)
        .map_err(|e| cloud_error(format!("could not make a sign-in code: {e}")))?;
    Ok(URL_SAFE_NO_PAD.encode(buf))
}

/// A sign-in waiting for the browser to come back to the loopback
/// listener. The keeper opens `url`, then hands this to a background
/// thread running [`SignIn::finish`].
pub(crate) struct SignIn {
    provider: Provider,
    listener: TcpListener,
    redirect: String,
    verifier: String,
    state: String,
    pub(crate) url: String,
}

impl SignIn {
    pub(crate) fn begin(data_dir: &Path, provider: Provider) -> Result<Self, BackupError> {
        let conf = CloudConf::load(data_dir);
        let client_id = conf
            .client_id(provider)
            .ok_or_else(|| not_configured(provider))?;
        let listener = TcpListener::bind("127.0.0.1:0")
            .map_err(|e| cloud_error(format!("could not listen for the sign-in answer: {e}")))?;
        let port = listener
            .local_addr()
            .map_err(|e| cloud_error(e.to_string()))?
            .port();
        // Google accepts any loopback port for a desktop client;
        // Microsoft matches `http://localhost` ignoring the port.
        let redirect = format!("http://localhost:{port}/");
        let verifier = random_text(48)?;
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let state = random_text(24)?;
        let (base, scope, extra) = match provider {
            Provider::GoogleDrive => (
                "https://accounts.google.com/o/oauth2/v2/auth",
                GOOGLE_SCOPE,
                "&access_type=offline&prompt=consent",
            ),
            Provider::OneDrive => (
                "https://login.microsoftonline.com/common/oauth2/v2.0/authorize",
                ONEDRIVE_SCOPE,
                "&response_mode=query",
            ),
        };
        let url = format!(
            "{base}?client_id={}&redirect_uri={}&response_type=code&scope={}\
             &code_challenge={challenge}&code_challenge_method=S256&state={state}{extra}",
            encode(&client_id),
            encode(&redirect),
            encode(scope),
        );
        Ok(Self {
            provider,
            listener,
            redirect,
            verifier,
            state,
            url,
        })
    }

    /// Waits (up to five minutes) for the browser's redirect, checks the
    /// state, exchanges the code and keeps the tokens.
    pub(crate) fn finish(self, data_dir: &Path) -> Result<(), BackupError> {
        self.listener
            .set_nonblocking(true)
            .map_err(|e| cloud_error(e.to_string()))?;
        let deadline = std::time::Instant::now() + Duration::from_mins(5);
        let code = loop {
            match self.listener.accept() {
                Ok((mut stream, _)) => {
                    let mut request = [0_u8; 8192];
                    let read = stream.read(&mut request).unwrap_or(0);
                    let request = String::from_utf8_lossy(&request[..read]).into_owned();
                    let answer = self.answer(&request);
                    let page = sign_in_page(self.provider, answer.is_ok());
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n\
                         Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\n\
                         Content-Length: {}\r\nConnection: close\r\n\r\n{page}",
                        page.len()
                    );
                    break answer?;
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    if std::time::Instant::now() > deadline {
                        return Err(cloud_error(format!(
                            "{} sign-in timed out waiting for the browser",
                            self.provider.name()
                        )));
                    }
                    std::thread::sleep(Duration::from_millis(200));
                }
                Err(error) => return Err(cloud_error(error.to_string())),
            }
        };
        let mut conf = CloudConf::load(data_dir);
        let client_id = conf
            .client_id(self.provider)
            .ok_or_else(|| not_configured(self.provider))?;
        let mut form = vec![
            ("client_id", client_id.as_str()),
            ("code", code.as_str()),
            ("code_verifier", self.verifier.as_str()),
            ("grant_type", "authorization_code"),
            ("redirect_uri", self.redirect.as_str()),
        ];
        let secret = conf.client_secret(self.provider);
        if let Some(secret) = &secret {
            form.push(("client_secret", secret.as_str()));
        }
        let tokens = token_request(self.provider, &form)?;
        if tokens.refresh_token.is_none() {
            return Err(cloud_error(format!(
                "{} did not send a refresh token, so backups could not run by themselves",
                self.provider.name()
            )));
        }
        conf.store_tokens(data_dir, self.provider, &tokens)
    }

    /// The code out of the redirect's request line, state checked.
    fn answer(&self, request: &str) -> Result<String, BackupError> {
        let target = request
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .unwrap_or_default();
        let query = target.split_once('?').map(|(_, q)| q).unwrap_or_default();
        let mut code = None;
        let mut state = None;
        let mut error = None;
        for pair in query.split('&') {
            if let Some((key, value)) = pair.split_once('=') {
                match key {
                    "code" => code = Some(decode(value)),
                    "state" => state = Some(decode(value)),
                    "error" => error = Some(decode(value)),
                    _ => {}
                }
            }
        }
        if state.as_deref() != Some(self.state.as_str()) {
            return Err(cloud_error("the sign-in answer did not match the request"));
        }
        if let Some(error) = error {
            return Err(cloud_error(format!(
                "{} sign-in was refused: {error}",
                self.provider.name()
            )));
        }
        code.ok_or_else(|| cloud_error("the sign-in answer carried no code"))
    }
}

/// The page the browser lands on after the provider redirects back.
/// It never carries the authorization code, a token or the provider's
/// error detail: the code stays in the app, and the script wipes it
/// from the address bar too. On success it also tries to close the
/// tab; browsers refuse for tabs they did not open by script, so the
/// page says the tab can be closed either way.
fn sign_in_page(provider: Provider, signed_in: bool) -> String {
    let (mark, heading, note, script) = if signed_in {
        (
            "<svg viewBox=\"0 0 72 72\" aria-hidden=\"true\"><circle cx=\"36\" cy=\"36\" r=\"34\" fill=\"#12b886\"/><path d=\"M22 37.5 32 47 51 26\" fill=\"none\" stroke=\"#fff\" stroke-width=\"6\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/></svg>",
            format!("Signed in to {}", provider.name()),
            "You can close this tab and go back to YAYAChats.".to_owned(),
            "<script>history.replaceState(null, '', location.pathname);\
             setTimeout(function () { window.close(); }, 1500);</script>",
        )
    } else {
        (
            "<svg viewBox=\"0 0 72 72\" aria-hidden=\"true\"><circle cx=\"36\" cy=\"36\" r=\"34\" fill=\"#e03131\"/><path d=\"M26 26l20 20M46 26L26 46\" fill=\"none\" stroke=\"#fff\" stroke-width=\"6\" stroke-linecap=\"round\"/></svg>",
            "Sign-in did not finish".to_owned(),
            "Go back to YAYAChats and try again. You can close this tab.".to_owned(),
            "<script>history.replaceState(null, '', location.pathname);</script>",
        )
    };
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <title>{heading} \u{b7} YAYAChats</title><style>\
         :root {{ color-scheme: light dark; }}\
         body {{ margin: 0; min-height: 100vh; display: grid; place-items: center;\
         font-family: system-ui, -apple-system, 'Segoe UI', Roboto, sans-serif;\
         background: #f4f6f5; color: #1a2420; }}\
         main {{ text-align: center; padding: 40px 32px; max-width: 420px;\
         background: #fff; border-radius: 20px;\
         box-shadow: 0 12px 40px rgba(0, 0, 0, .10); margin: 16px; }}\
         .brand {{ font-size: 26px; font-weight: 800; letter-spacing: .2px;\
         margin-bottom: 24px; }}\
         .brand b {{ color: #12b886; }}\
         svg {{ width: 72px; height: 72px; }}\
         h1 {{ font-size: 22px; margin: 20px 0 8px; }}\
         p {{ margin: 0; color: #5b6b63; line-height: 1.5; }}\
         @media (prefers-color-scheme: dark) {{\
         body {{ background: #101613; color: #e8efec; }}\
         main {{ background: #1a211e; box-shadow: none; }}\
         p {{ color: #9db3a8; }} }}\
         </style></head><body><main>\
         <div class=\"brand\"><b>Y</b>AYAChats</div>{mark}\
         <h1>{heading}</h1><p>{note}</p></main>{script}</body></html>"
    )
}

/// Percent-decodes a query value (`+` is a space in a form value; an
/// authorization code never carries a literal `+` unencoded).
fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
                match u8::from_str_radix(hex, 16) {
                    Ok(byte) => {
                        out.push(byte);
                        i += 3;
                    }
                    Err(_) => {
                        out.push(bytes[i]);
                        i += 1;
                    }
                }
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// One HTTP answer, status and headers kept, body as text.
struct Answer {
    status: u16,
    location: Option<String>,
    range: Option<String>,
    body: String,
}

fn request(
    method: &str,
    url: &str,
    token: Option<&str>,
    headers: &[(&str, String)],
    body: Option<&[u8]>,
    timeout: Duration,
) -> Result<Answer, BackupError> {
    // Every request sets max_redirects(0): Google answers a
    // resumable chunk with 308 Resume Incomplete, which is also a
    // redirect status, so a client that follows redirects demands a
    // Location header Google never sends ("protocol: missing a
    // location header") and the upload dies. No cloud answer here
    // is a redirect to follow.
    let fail = |e: ureq::Error| cloud_error(format!("the cloud could not be reached: {e}"));
    let mut response = match (method, body) {
        ("GET", _) => {
            let mut builder = ureq::get(url).header("User-Agent", AGENT);
            if let Some(token) = token {
                builder = builder.header("Authorization", format!("Bearer {token}"));
            }
            for (key, value) in headers {
                builder = builder.header(*key, value.as_str());
            }
            builder
                .config()
                .http_status_as_error(false)
                .max_redirects(0)
                .timeout_global(Some(timeout))
                .build()
                .call()
                .map_err(fail)?
        }
        ("DELETE", _) => {
            let mut builder = ureq::delete(url).header("User-Agent", AGENT);
            if let Some(token) = token {
                builder = builder.header("Authorization", format!("Bearer {token}"));
            }
            for (key, value) in headers {
                builder = builder.header(*key, value.as_str());
            }
            builder
                .config()
                .http_status_as_error(false)
                .max_redirects(0)
                .timeout_global(Some(timeout))
                .build()
                .call()
                .map_err(fail)?
        }
        ("POST", body) => {
            let mut builder = ureq::post(url).header("User-Agent", AGENT);
            if let Some(token) = token {
                builder = builder.header("Authorization", format!("Bearer {token}"));
            }
            for (key, value) in headers {
                builder = builder.header(*key, value.as_str());
            }
            builder
                .config()
                .http_status_as_error(false)
                .max_redirects(0)
                .timeout_global(Some(timeout))
                .build()
                .send(body.unwrap_or_default())
                .map_err(fail)?
        }
        ("PUT", body) => {
            let mut builder = ureq::put(url).header("User-Agent", AGENT);
            if let Some(token) = token {
                builder = builder.header("Authorization", format!("Bearer {token}"));
            }
            for (key, value) in headers {
                builder = builder.header(*key, value.as_str());
            }
            builder
                .config()
                .http_status_as_error(false)
                .max_redirects(0)
                .timeout_global(Some(timeout))
                .build()
                .send(body.unwrap_or_default())
                .map_err(fail)?
        }
        _ => return Err(cloud_error(format!("unsupported request {method}"))),
    };
    let header = |name: &str| {
        response
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned)
    };
    let (location, range, status) = (
        header("location"),
        header("range"),
        response.status().as_u16(),
    );
    let body = response
        .body_mut()
        .with_config()
        .limit(4 * 1024 * 1024)
        .read_to_string()
        .unwrap_or_default();
    Ok(Answer {
        status,
        location,
        range,
        body,
    })
}

fn expect(answer: &Answer, provider: Provider, what: &str) -> Result<(), BackupError> {
    if (200..300).contains(&answer.status) {
        Ok(())
    } else {
        Err(cloud_error(format!(
            "{} refused to {what} (HTTP {}): {}",
            provider.name(),
            answer.status,
            brief(&answer.body)
        )))
    }
}

/// The backups `provider` holds, newest first (their names start with
/// the time they were taken, so they sort by it).
pub(crate) fn list(data_dir: &Path, provider: Provider) -> Result<Vec<CloudBackup>, BackupError> {
    let mut conf = CloudConf::load(data_dir);
    let token = conf.access_token(data_dir, provider)?;
    let mut backups: Vec<CloudBackup> = match provider {
        Provider::GoogleDrive => {
            let query = encode("'appDataFolder' in parents and trashed = false");
            let url = format!(
                "https://www.googleapis.com/drive/v3/files?q={query}&spaces=appDataFolder\
                 &fields=files(id,name,size,modifiedTime)&pageSize=100&orderBy=name%20desc"
            );
            let answer = request(
                "GET",
                &url,
                Some(&token),
                &[],
                None,
                Duration::from_secs(60),
            )?;
            expect(&answer, provider, "list backups")?;
            #[derive(Deserialize)]
            struct Files {
                files: Vec<DriveFile>,
            }
            #[derive(Deserialize)]
            struct DriveFile {
                id: String,
                name: String,
                size: Option<String>,
                #[serde(rename = "modifiedTime")]
                modified: Option<String>,
            }
            let files: Files = serde_json::from_str(&answer.body)
                .map_err(|_| cloud_error("Google Drive sent an unreadable list"))?;
            files
                .files
                .into_iter()
                .map(|file| CloudBackup {
                    id: file.id,
                    name: file.name,
                    size: file.size.and_then(|s| s.parse().ok()).unwrap_or(0),
                    modified: file.modified.unwrap_or_default(),
                    download_url: None,
                })
                .collect()
        }
        Provider::OneDrive => {
            let url = "https://graph.microsoft.com/v1.0/me/drive/special/approot/children?$top=100";
            let answer = request("GET", url, Some(&token), &[], None, Duration::from_secs(60))?;
            expect(&answer, provider, "list backups")?;
            #[derive(Deserialize)]
            struct Items {
                value: Vec<Item>,
            }
            #[derive(Deserialize)]
            struct Item {
                id: String,
                name: String,
                size: Option<u64>,
                #[serde(rename = "lastModifiedDateTime")]
                modified: Option<String>,
                #[serde(rename = "@microsoft.graph.downloadUrl")]
                download_url: Option<String>,
                file: Option<serde_json::Value>,
            }
            let items: Items = serde_json::from_str(&answer.body)
                .map_err(|_| cloud_error("OneDrive sent an unreadable list"))?;
            items
                .value
                .into_iter()
                .filter(|item| item.file.is_some())
                .map(|item| CloudBackup {
                    id: item.id,
                    name: item.name,
                    size: item.size.unwrap_or(0),
                    modified: item.modified.unwrap_or_default(),
                    download_url: item.download_url,
                })
                .collect()
        }
    };
    // New names and the ones from before the rename alike, so
    // an old backup still lists and restores.
    backups.retain(|backup| Kind::is_backup_name(&backup.name));
    // Newest first by the time taken, across the rename.
    backups.sort_by(|a, b| Kind::taken(&b.name).cmp(&Kind::taken(&a.name)));
    Ok(backups)
}

fn delete(data_dir: &Path, provider: Provider, id: &str) -> Result<(), BackupError> {
    let mut conf = CloudConf::load(data_dir);
    let token = conf.access_token(data_dir, provider)?;
    let url = match provider {
        Provider::GoogleDrive => format!("https://www.googleapis.com/drive/v3/files/{id}"),
        Provider::OneDrive => format!("https://graph.microsoft.com/v1.0/me/drive/items/{id}"),
    };
    let answer = request(
        "DELETE",
        &url,
        Some(&token),
        &[],
        None,
        Duration::from_secs(60),
    )?;
    if answer.status == 404 {
        return Ok(());
    }
    expect(&answer, provider, "delete an old backup")
}

/// Deletes all but the newest `kept` (1 to 4) backups of `kind`
/// that `provider` holds; the other kind is left alone.
pub(crate) fn prune(
    data_dir: &Path,
    provider: Provider,
    kind: Kind,
    kept: usize,
) -> Result<(), BackupError> {
    for old in list(data_dir, provider)?
        .into_iter()
        .filter(|backup| backup.kind() == kind)
        .skip(kept.clamp(1, 4))
    {
        delete(data_dir, provider, &old.id)?;
    }
    Ok(())
}

/// An upload in flight, kept in `cloud-upload.conf` so it survives the
/// app closing: which provider, its session address, and the staged
/// file it is sending.
#[derive(Debug, Clone)]
struct UploadState {
    provider: Provider,
    session: String,
    file: PathBuf,
    name: String,
    size: u64,
    offset: u64,
}

impl UploadState {
    fn load(data_dir: &Path) -> Option<Self> {
        let text = fs::read_to_string(data_dir.join(UPLOAD_STATE)).ok()?;
        let mut values = HashMap::new();
        for (key, value) in text.lines().filter_map(|line| line.split_once('=')) {
            values.insert(key.trim().to_owned(), value.trim().to_owned());
        }
        let provider = match values.get("provider").map(String::as_str) {
            Some("google") => Provider::GoogleDrive,
            Some("onedrive") => Provider::OneDrive,
            _ => return None,
        };
        Some(Self {
            provider,
            session: values.get("session")?.clone(),
            file: PathBuf::from(values.get("file")?),
            name: values.get("name")?.clone(),
            size: values.get("size")?.parse().ok()?,
            offset: values
                .get("offset")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0),
        })
    }

    fn save(&self, data_dir: &Path) {
        let text = format!(
            "provider={}\nsession={}\nfile={}\nname={}\nsize={}\noffset={}\n",
            self.provider.key(),
            self.session,
            self.file.display(),
            self.name,
            self.size,
            self.offset,
        );
        let path = data_dir.join(UPLOAD_STATE);
        if let Err(error) = fs::write(&path, text) {
            tracing::warn!(%error, "could not keep the upload session");
        }
    }

    fn clear(data_dir: &Path) {
        let _ = fs::remove_file(data_dir.join(UPLOAD_STATE));
    }
}

/// Which kind of backup an unfinished upload is sending.
pub(crate) fn pending_kind(data_dir: &Path) -> Option<Kind> {
    UploadState::load(data_dir)
        .filter(|state| state.file.is_file())
        .map(|state| Kind::of_name(&state.name))
}

/// Whether an upload waits to be resumed, and to where.
pub(crate) fn pending_upload(data_dir: &Path) -> Option<Provider> {
    UploadState::load(data_dir)
        .filter(|state| state.file.is_file())
        .map(|state| state.provider)
}

/// Whether `provider` still answers for this sign-in: a live
/// access token, refreshed first when the kept one has run out.
/// Asked before packing, so a sign-in that expired days ago
/// fails in a second instead of after packing a full backup
/// that then cannot leave — every half hour, silently.
pub(crate) fn check_access(data_dir: &Path, provider: Provider) -> Result<(), BackupError> {
    CloudConf::load(data_dir)
        .access_token(data_dir, provider)
        .map(|_| ())
}

/// Whether `error` says the provider no longer knows the
/// upload session: it expired, and only a fresh session can
/// send the staged file.
fn expired_session(error: &BackupError) -> bool {
    error.to_string().contains("upload session has expired")
}

/// Uploads the staged backup at `file` to `provider`, in resumable
/// chunks, telling `progress` the bytes sent of its size. The session
/// is kept on disk from the first chunk, so calling
/// [`resume_upload`] after an interruption continues it; on success
/// the staged file and the session are removed and old cloud backups
/// pruned to `kept` (1 to 4).
pub(crate) fn upload(
    data_dir: &Path,
    provider: Provider,
    file: &Path,
    kept: usize,
    progress: &dyn Fn(u64, u64),
) -> Result<(), BackupError> {
    let size = fs::metadata(file)
        .map_err(|e| BackupError::io(file, e))?
        .len();
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    // The same file already has a session: continue that one.
    if let Some(state) = UploadState::load(data_dir)
        && state.provider == provider
        && state.file == file
        && state.size == size
    {
        return send_chunks(data_dir, state, kept, progress);
    }
    let mut conf = CloudConf::load(data_dir);
    let token = conf.access_token(data_dir, provider)?;
    let session = match provider {
        Provider::GoogleDrive => {
            let metadata = serde_json::json!({
                "name": name,
                "parents": ["appDataFolder"],
            })
            .to_string();
            let answer = request(
                "POST",
                "https://www.googleapis.com/upload/drive/v3/files?uploadType=resumable",
                Some(&token),
                &[
                    ("Content-Type", "application/json; charset=UTF-8".into()),
                    ("X-Upload-Content-Type", "application/octet-stream".into()),
                    ("X-Upload-Content-Length", size.to_string()),
                ],
                Some(metadata.as_bytes()),
                Duration::from_secs(60),
            )?;
            expect(&answer, provider, "start the upload")?;
            answer
                .location
                .ok_or_else(|| cloud_error("Google Drive sent no upload session"))?
        }
        Provider::OneDrive => {
            let url = format!(
                "https://graph.microsoft.com/v1.0/me/drive/special/approot:/{}:/createUploadSession",
                encode(&name)
            );
            let body = serde_json::json!({
                "item": { "@microsoft.graph.conflictBehavior": "replace" }
            })
            .to_string();
            let answer = request(
                "POST",
                &url,
                Some(&token),
                &[("Content-Type", "application/json".into())],
                Some(body.as_bytes()),
                Duration::from_secs(60),
            )?;
            expect(&answer, provider, "start the upload")?;
            #[derive(Deserialize)]
            struct Session {
                #[serde(rename = "uploadUrl")]
                upload_url: String,
            }
            serde_json::from_str::<Session>(&answer.body)
                .map(|session| session.upload_url)
                .map_err(|_| cloud_error("OneDrive sent no upload session"))?
        }
    };
    let state = UploadState {
        provider,
        session,
        file: file.to_owned(),
        name,
        size,
        offset: 0,
    };
    state.save(data_dir);
    send_chunks(data_dir, state, kept, progress)
}

/// Continues the upload kept on disk, if there is one. Returns whether
/// there was.
pub(crate) fn resume_upload(
    data_dir: &Path,
    kept: usize,
    progress: &dyn Fn(u64, u64),
) -> Result<bool, BackupError> {
    let Some(state) = UploadState::load(data_dir).filter(|state| state.file.is_file()) else {
        UploadState::clear(data_dir);
        return Ok(false);
    };
    let (provider, file) = (state.provider, state.file.clone());
    match send_chunks(data_dir, state, kept, progress) {
        Ok(()) => Ok(true),
        // The session died while the app was away: the staged
        // file is whole, so send it under a fresh session now
        // instead of leaving a dead pending upload in front of
        // every scheduled backup that follows.
        Err(error) if expired_session(&error) => {
            tracing::warn!("the pending upload session expired; sending the staged file afresh");
            upload(data_dir, provider, &file, kept, progress)?;
            Ok(true)
        }
        Err(error) => Err(error),
    }
}

/// Asks the provider how much of the session's file it already holds.
/// `None` when the upload is already complete there.
fn session_offset(data_dir: &Path, state: &UploadState) -> Result<Option<u64>, BackupError> {
    match state.provider {
        Provider::GoogleDrive => {
            let answer = request(
                "PUT",
                &state.session,
                None,
                &[("Content-Range", format!("bytes */{}", state.size))],
                Some(&[]),
                Duration::from_secs(60),
            )?;
            match answer.status {
                200 | 201 => Ok(None),
                308 => Ok(Some(range_end(answer.range.as_deref()))),
                404 => {
                    // Dead: clear it, or every later resume asks
                    // the same dead session and no scheduled
                    // backup ever gets past it.
                    UploadState::clear(data_dir);
                    Err(cloud_error(
                        "the Google Drive upload session has expired — back up again",
                    ))
                }
                status => Err(cloud_error(format!(
                    "Google Drive would not say where the upload stopped (HTTP {status})"
                ))),
            }
        }
        Provider::OneDrive => {
            let answer = request(
                "GET",
                &state.session,
                None,
                &[],
                None,
                Duration::from_secs(60),
            )?;
            match answer.status {
                200 => Ok(Some(next_expected(&answer.body))),
                404 => {
                    UploadState::clear(data_dir);
                    Err(cloud_error(
                        "the OneDrive upload session has expired — back up again",
                    ))
                }
                status => Err(cloud_error(format!(
                    "OneDrive would not say where the upload stopped (HTTP {status})"
                ))),
            }
        }
    }
}

/// `bytes=0-123` (Google's answer) as the next byte to send.
fn range_end(range: Option<&str>) -> u64 {
    range
        .and_then(|range| range.rsplit('-').next())
        .and_then(|end| end.trim().parse::<u64>().ok())
        .map(|end| end + 1)
        .unwrap_or(0)
}

/// OneDrive's `nextExpectedRanges: ["123-"]` as the next byte to send.
fn next_expected(body: &str) -> u64 {
    #[derive(Deserialize)]
    struct Session {
        #[serde(rename = "nextExpectedRanges")]
        ranges: Option<Vec<String>>,
    }
    serde_json::from_str::<Session>(body)
        .ok()
        .and_then(|session| session.ranges)
        .and_then(|ranges| ranges.into_iter().next())
        .and_then(|range| range.split('-').next().map(str::to_owned))
        .and_then(|start| start.trim().parse().ok())
        .unwrap_or(0)
}

fn send_chunks(
    data_dir: &Path,
    mut state: UploadState,
    kept: usize,
    progress: &dyn Fn(u64, u64),
) -> Result<(), BackupError> {
    // The provider, not the kept offset, says where to continue: a
    // chunk may have landed just before the interruption.
    match session_offset(data_dir, &state)? {
        None => return finish_upload(data_dir, &state, kept),
        Some(offset) => state.offset = offset.min(state.size),
    }
    let mut file = File::open(&state.file).map_err(|e| BackupError::io(&state.file, e))?;
    progress(state.offset, state.size);
    let mut failures = 0;
    while state.offset < state.size {
        let end = (state.offset + CHUNK).min(state.size);
        let mut chunk = vec![0_u8; (end - state.offset) as usize];
        file.seek(SeekFrom::Start(state.offset))
            .and_then(|_| file.read_exact(&mut chunk))
            .map_err(|e| BackupError::io(&state.file, e))?;
        let answer = request(
            "PUT",
            &state.session,
            None,
            &[(
                "Content-Range",
                format!("bytes {}-{}/{}", state.offset, end - 1, state.size),
            )],
            Some(&chunk),
            Duration::from_secs(300),
        );
        match answer {
            Ok(answer) if answer.status == 200 || answer.status == 201 => {
                state.offset = state.size;
            }
            Ok(answer) if answer.status == 308 || answer.status == 202 => {
                state.offset = match state.provider {
                    Provider::GoogleDrive => range_end(answer.range.as_deref()).max(end),
                    Provider::OneDrive => {
                        let next = next_expected(&answer.body);
                        if next == 0 { end } else { next }
                    }
                }
                .min(state.size);
                failures = 0;
            }
            Ok(answer) if answer.status == 404 => {
                UploadState::clear(data_dir);
                return Err(cloud_error(format!(
                    "the {} upload session has expired — back up again",
                    state.provider.name()
                )));
            }
            other => {
                // A refused or lost chunk is retried from where the
                // provider says it stopped, a few times with growing
                // waits; the kept session lets a later run resume too.
                failures += 1;
                if failures > 5 {
                    state.save(data_dir);
                    return Err(match other {
                        Ok(answer) => cloud_error(format!(
                            "{} refused an upload chunk (HTTP {}): {}",
                            state.provider.name(),
                            answer.status,
                            brief(&answer.body)
                        )),
                        Err(error) => error,
                    });
                }
                std::thread::sleep(Duration::from_secs(1 << failures.min(4)));
                if let Ok(Some(offset)) = session_offset(data_dir, &state) {
                    state.offset = offset.min(state.size);
                }
                continue;
            }
        }
        state.save(data_dir);
        progress(state.offset, state.size);
    }
    finish_upload(data_dir, &state, kept)
}

fn finish_upload(data_dir: &Path, state: &UploadState, kept: usize) -> Result<(), BackupError> {
    UploadState::clear(data_dir);
    let _ = fs::remove_file(&state.file);
    // The upload is up: the staging folder has done its work. Clear
    // it (and any older leftovers in it) so a full backup does not
    // sit on disk twice; only what a resume still needs stays.
    clean_staging(data_dir);
    // The backup is up; failing to prune the old ones must not report
    // the upload itself as failed.
    if let Err(error) = prune(data_dir, state.provider, Kind::of_name(&state.name), kept) {
        tracing::warn!(%error, "could not prune old cloud backups");
    }
    Ok(())
}

/// Empties the staging folder of everything no resume needs: the
/// staged file of an upload still unfinished and a partial download
/// stay, so both can continue; packed backups whose upload already
/// succeeded (or never started), downloaded backups already restored
/// and older leftovers go. The folder itself goes when it ends
/// empty. Called when an upload succeeds and when YAYAChats starts,
/// so staging never grows past the one file a resume is waiting on.
pub(crate) fn clean_staging(data_dir: &Path) {
    let staging = data_dir.join(STAGING);
    let keep = UploadState::load(data_dir).map(|state| state.file);
    let Ok(entries) = fs::read_dir(&staging) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let resumable = keep.as_deref() == Some(path.as_path())
            || path.extension().is_some_and(|kind| kind == "partial");
        if !resumable {
            let _ = if path.is_dir() {
                fs::remove_dir_all(&path)
            } else {
                fs::remove_file(&path)
            };
        }
    }
    // Only succeeds when nothing resumable is left inside.
    let _ = fs::remove_dir(&staging);
}

/// Downloads `backup` from `provider` into the staging folder,
/// resuming a `.partial` left by an interrupted download with a
/// `Range` request, and checking the size the provider listed.
/// Returns the downloaded file, ready to restore from.
pub(crate) fn download(
    data_dir: &Path,
    provider: Provider,
    backup: &CloudBackup,
    progress: &dyn Fn(u64, u64),
) -> Result<PathBuf, BackupError> {
    let staging = data_dir.join(STAGING);
    fs::create_dir_all(&staging).map_err(|e| BackupError::io(&staging, e))?;
    let partial = staging.join(format!("{}.partial", backup.name));
    let done_file = staging.join(&backup.name);
    if backup.size > 0 && fs::metadata(&done_file).map(|m| m.len()).unwrap_or(0) == backup.size {
        progress(backup.size, backup.size);
        return Ok(done_file);
    }
    let mut conf = CloudConf::load(data_dir);
    let (url, token) = match (provider, &backup.download_url) {
        (Provider::OneDrive, Some(url)) => (url.clone(), None),
        (Provider::OneDrive, None) => (
            format!(
                "https://graph.microsoft.com/v1.0/me/drive/items/{}/content",
                backup.id
            ),
            Some(conf.access_token(data_dir, provider)?),
        ),
        (Provider::GoogleDrive, _) => (
            format!(
                "https://www.googleapis.com/drive/v3/files/{}?alt=media",
                backup.id
            ),
            Some(conf.access_token(data_dir, provider)?),
        ),
    };
    let mut failures = 0;
    loop {
        let have = fs::metadata(&partial).map(|m| m.len()).unwrap_or(0);
        if backup.size > 0 && have >= backup.size {
            break;
        }
        progress(have, backup.size);
        match fetch_range(
            &url,
            token.as_deref(),
            &partial,
            have,
            backup.size,
            progress,
        ) {
            Ok(()) => break,
            Err(error) => {
                failures += 1;
                if failures > 5 {
                    return Err(error);
                }
                std::thread::sleep(Duration::from_secs(1 << failures.min(4)));
            }
        }
    }
    let size = fs::metadata(&partial).map(|m| m.len()).unwrap_or(0);
    if backup.size > 0 && size != backup.size {
        return Err(cloud_error(format!(
            "the downloaded backup is {size} bytes, but {} listed {} — not restoring it",
            provider.name(),
            backup.size
        )));
    }
    fs::rename(&partial, &done_file).map_err(|e| BackupError::io(&done_file, e))?;
    progress(size, backup.size.max(size));
    Ok(done_file)
}

/// One `Range` fetch appended to `partial`. A provider that answers
/// 200 instead of 206 ignored the range: the file starts over.
fn fetch_range(
    url: &str,
    token: Option<&str>,
    partial: &Path,
    have: u64,
    total: u64,
    progress: &dyn Fn(u64, u64),
) -> Result<(), BackupError> {
    let mut builder = ureq::get(url).header("User-Agent", AGENT);
    if let Some(token) = token {
        builder = builder.header("Authorization", format!("Bearer {token}"));
    }
    if have > 0 {
        builder = builder.header("Range", format!("bytes={have}-"));
    }
    let mut response = builder
        .config()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(600)))
        .build()
        .call()
        .map_err(|e| cloud_error(format!("the download could not be reached: {e}")))?;
    let status = response.status().as_u16();
    let mut written = have;
    let mut file = match status {
        206 => OpenOptions::new()
            .append(true)
            .open(partial)
            .map_err(|e| BackupError::io(partial, e))?,
        200 => {
            written = 0;
            File::create(partial).map_err(|e| BackupError::io(partial, e))?
        }
        416 if total > 0 && have >= total => return Ok(()),
        _ => {
            let body = response.body_mut().read_to_string().unwrap_or_default();
            return Err(cloud_error(format!(
                "the download was refused (HTTP {status}): {}",
                brief(&body)
            )));
        }
    };
    let mut reader = response.body_mut().as_reader();
    let mut buffer = vec![0_u8; 256 * 1024];
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|e| cloud_error(format!("the download stopped: {e}")))?;
        if read == 0 {
            break;
        }
        file.write_all(&buffer[..read])
            .map_err(|e| BackupError::io(partial, e))?;
        written += read as u64;
        progress(written.min(total.max(written)), total.max(written));
    }
    file.sync_all().map_err(|e| BackupError::io(partial, e))?;
    if total > 0 && written < total {
        return Err(cloud_error("the download stopped early"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_where_an_upload_stopped() {
        assert_eq!(range_end(Some("bytes=0-5242879")), 5_242_880);
        assert_eq!(range_end(None), 0);
        assert_eq!(
            next_expected(r#"{"nextExpectedRanges":["5242880-"]}"#),
            5_242_880
        );
        assert_eq!(next_expected("{}"), 0);
    }

    #[test]
    fn staging_keeps_only_what_a_resume_needs() {
        let dir = std::env::temp_dir().join(format!("yayachats-staging-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let staging = dir.join(STAGING);
        fs::create_dir_all(&staging).expect("staging");
        for name in [
            "done.yayachats-backup",
            "waiting.yayachats-backup",
            "half.partial",
        ] {
            fs::write(staging.join(name), b"x").expect("a staged file");
        }
        UploadState {
            provider: Provider::GoogleDrive,
            session: "https://example.invalid/session".into(),
            file: staging.join("waiting.yayachats-backup"),
            name: "waiting.yayachats-backup".into(),
            size: 1,
            offset: 0,
        }
        .save(&dir);
        clean_staging(&dir);
        assert!(!staging.join("done.yayachats-backup").exists());
        assert!(staging.join("waiting.yayachats-backup").is_file());
        assert!(staging.join("half.partial").is_file());
        // With nothing left to resume, the folder itself goes.
        UploadState::clear(&dir);
        let _ = fs::remove_file(staging.join("half.partial"));
        clean_staging(&dir);
        assert!(!staging.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn knows_a_dead_upload_session() {
        assert!(expired_session(&cloud_error(
            "the Google Drive upload session has expired — back up again"
        )));
        assert!(!expired_session(&cloud_error(
            "Google Drive refused an upload chunk (HTTP 500)"
        )));
    }

    #[test]
    fn encodes_and_decodes_query_values() {
        assert_eq!(encode("a b+c/d"), "a%20b%2Bc%2Fd");
        assert_eq!(decode("a%20b%2Bc"), "a b+c");
    }
}
