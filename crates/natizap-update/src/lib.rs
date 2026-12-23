//! Updates: natizap looks for a newer release on GitHub, downloads it in
//! the background, checked against the release's checksums, signed with
//! natizap's release key, and installs it the way this copy was installed.
//!
//! [`Updater`] does the work and draws what the title bar shows of it:
//! nothing while natizap is current, then a button to restart into the
//! new version. Without a window, [`Updater::unattended`] installs the
//! update itself and exits, for the service running natizap to start the
//! new version.

mod i18n;
mod install;
mod release;

use std::path::PathBuf;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{Context, Entity, SharedString, Task, Window, div, px, rgb};
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{Button, ButtonSize, ButtonVariant, Switch, Tr as _, fill};
use semver::Version;

use crate::install::{Install, Staged};
use crate::release::Release;

pub use i18n::PT_BR;

/// How long after natizap starts it first looks: opening comes first.
const FIRST_LOOK: Duration = Duration::from_secs(30);
/// How often it looks again while it stays open.
const LOOK_EVERY: Duration = Duration::from_hours(6);
/// While auto update is off, how often the choice is read again, so
/// turning it on in settings starts looking without a restart.
const OFF_LOOK: Duration = Duration::from_secs(60);
/// The kept choices beside the downloaded packages: auto on/off, the
/// version last run, and a version whose install was started, whose
/// "update done" the next start shows once.
const STATE: &str = "update.conf";

/// Why an update could not be found or applied.
#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    /// GitHub could not be reached, or answered with an error.
    #[error("could not reach GitHub")]
    Http(#[from] ureq::Error),
    /// The release list was not what natizap reads.
    #[error("could not read the release")]
    Json(#[from] serde_json::Error),
    /// The release is not in the YAYAChats fork, named here.
    #[error("the release is not from the YAYAChats fork: {0}")]
    WrongRepository(String),
    /// A release's tag is not a version.
    #[error("the release {0} has no version")]
    Version(String),
    /// A file the update needs is missing from the release.
    #[error("the release has no {0}")]
    Missing(String),
    /// A download does not match its checksum.
    #[error("{0} does not match its checksum")]
    Checksum(String),
    /// The release's checksums do not carry natizap's signature: the
    /// release was changed by someone without the release key.
    #[error("the release is not signed by YAYAChats")]
    Unsigned(#[from] minisign_verify::Error),
    /// The checksums were signed for another release, named here.
    #[error("the release's signature is for {0}")]
    SignedFor(String),
    /// Writing the update failed.
    #[error("could not write the update")]
    Io(#[from] std::io::Error),
    /// The package manager or installer did not install it.
    #[error("could not install the update: {0}")]
    Install(String),
}

/// Where the update stands.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Stage {
    /// natizap is current, or still looking.
    Current,
    /// A newer version is downloaded and ready.
    Ready {
        version: Version,
        staged: Staged,
        page: String,
    },
    /// The package manager is installing it.
    Installing,
    /// A newer version exists, to download by hand from `page`: this copy
    /// was not installed in a way natizap can update, or updating failed.
    Offered { version: Version, page: String },
    /// This start is the first of a newer version than the last run:
    /// "update done", shown once, until dismissed or replaced.
    Done { version: Version },
}

/// Who applies an update once it is ready.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Applied {
    /// The user, from the title bar's button.
    ByUser,
    /// natizap itself, then it exits for its service to start it again.
    Unattended,
}

/// Keeps natizap current. Draws the title bar's update button.
#[derive(Debug)]
pub struct Updater {
    install: Install,
    stage: Stage,
    applied: Applied,
    /// Auto update: look, download and install on close by itself.
    /// On unless settings turned it off.
    auto: bool,
    /// Where the choices above are kept.
    state: PathBuf,
    /// The version last run, kept so a newer start can say done once.
    seen: Version,
    /// A version the user put off with Later: hidden, and not installed
    /// on close, until the next start.
    dismissed: Option<Version>,
    _looking: Task<()>,
}

impl Updater {
    /// Starts looking for updates for the copy running from `executable`,
    /// keeping downloaded packages in `cache`.
    pub fn new(executable: &std::path::Path, cache: PathBuf, cx: &mut Context<Self>) -> Self {
        Self::start(executable, cache, Applied::ByUser, cx)
    }

    /// Like [`Updater::new`], but installs each update as soon as it is
    /// downloaded and then quits natizap: whatever runs it, a system
    /// service, starts the new version.
    pub fn unattended(
        executable: &std::path::Path,
        cache: PathBuf,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::start(executable, cache, Applied::Unattended, cx)
    }

    fn start(
        executable: &std::path::Path,
        cache: PathBuf,
        applied: Applied,
        cx: &mut Context<Self>,
    ) -> Self {
        let install = Install::detect(executable);
        let state = cache.join(STATE);
        let kept = Kept::read(&state);
        let current = current_version();
        // Done once: an install this copy started (pending), or any
        // newer start than the version last run. A first run with
        // nothing kept says nothing: a fresh install is not an update.
        let done = kept.pending.as_ref().is_some_and(|v| *v <= current)
            || kept.seen.as_ref().is_some_and(|v| *v < current);
        let mut kept = kept;
        kept.seen = Some(current.clone());
        if kept.pending.as_ref().is_some_and(|v| *v <= current) {
            kept.pending = None;
        }
        kept.write(&state);
        tracing::info!(?install, ?applied, auto = kept.auto, "updates");
        let looking = Self::look(install.clone(), cache, cx);
        Self {
            install,
            stage: if done {
                Stage::Done {
                    version: current.clone(),
                }
            } else {
                Stage::Current
            },
            applied,
            auto: kept.auto,
            state,
            seen: current,
            dismissed: None,
            _looking: looking,
        }
    }

    fn look(install: Install, cache: PathBuf, cx: &mut Context<Self>) -> Task<()> {
        let current = current_version();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FIRST_LOOK).await;
            loop {
                // Off in settings: no looking, no downloading. Read
                // again soon, so turning it on needs no restart.
                // Unattended copies always look: nobody is there to ask.
                let auto = this
                    .update(cx, |this, _| {
                        this.auto || this.applied == Applied::Unattended
                    })
                    .unwrap_or(false);
                if !auto {
                    cx.background_executor().timer(OFF_LOOK).await;
                    continue;
                }
                let (install, cache, current) = (install.clone(), cache.clone(), current.clone());
                let found = cx
                    .background_spawn(async move { find(&install, &cache, &current) })
                    .await;
                let stage = match found {
                    Ok(stage) => stage,
                    Err(error) => {
                        tracing::warn!(%error, "could not look for updates");
                        None
                    }
                };
                if let Some(stage) = stage {
                    let ready = matches!(stage, Stage::Ready { .. });
                    if this.update(cx, |this, cx| this.show(stage, cx)).is_err() || ready {
                        // A downloaded update waits for the restart.
                        return;
                    }
                }
                cx.background_executor().timer(LOOK_EVERY).await;
            }
        })
    }

    fn show(&mut self, stage: Stage, cx: &mut Context<Self>) {
        self.stage = stage;
        cx.notify();
        if self.applied == Applied::Unattended {
            match &self.stage {
                Stage::Ready { .. } => self.apply(cx),
                Stage::Offered { version, page } => {
                    tracing::warn!(%version, %page, "update by hand: this copy cannot install it");
                }
                Stage::Current | Stage::Installing | Stage::Done { .. } => {}
            }
        }
    }

    /// Whether auto update is on.
    #[must_use]
    pub fn auto(&self) -> bool {
        self.auto
    }

    /// Turns auto update on or off, kept for the next start. Off stops
    /// looking and downloading and installing on close; a version
    /// already downloaded stays offered for Restart by hand.
    pub fn set_auto(&mut self, auto: bool, cx: &mut Context<Self>) {
        if self.auto == auto {
            return;
        }
        self.auto = auto;
        self.keep();
        cx.notify();
    }

    fn keep(&self) {
        Kept {
            auto: self.auto,
            seen: Some(self.seen.clone()),
            pending: Kept::read(&self.state).pending,
        }
        .write(&self.state);
    }

    /// Puts the shown version off until the next start: Later.
    fn later(&mut self, cx: &mut Context<Self>) {
        self.dismissed = match &self.stage {
            Stage::Ready { version, .. } | Stage::Offered { version, .. } => Some(version.clone()),
            Stage::Current | Stage::Installing | Stage::Done { .. } => None,
        };
        if matches!(self.stage, Stage::Done { .. }) {
            self.stage = Stage::Current;
        }
        cx.notify();
    }

    /// The user is closing natizap for real (the close warning, when
    /// one was owed, already answered): installs a downloaded update
    /// now when auto update is on and it was not put off with Later.
    /// Whether it took the close over; false means close as usual.
    /// A failed install keeps natizap open with the Download offer,
    /// never a silent loop.
    pub fn install_on_close(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.auto || self.applied != Applied::ByUser {
            return false;
        }
        let Stage::Ready {
            version,
            staged,
            page,
        } = self.stage.clone()
        else {
            return false;
        };
        if self.dismissed.as_ref() == Some(&version) {
            return false;
        }
        tracing::info!(%version, "installing the update on close");
        self.mark_pending(&version);
        match staged {
            // Already replaced in place: closing is all it needs.
            Staged::Replaced(_) => false,
            Staged::Installer(file) if matches!(self.install, Install::Setup) => {
                match Install::run_setup(&file) {
                    Ok(()) => {
                        cx.quit();
                        true
                    }
                    Err(error) => {
                        self.failed(&error, version, page, cx);
                        true
                    }
                }
            }
            Staged::Installer(file) => {
                self.stage = Stage::Installing;
                cx.notify();
                let install = self.install.clone();
                cx.spawn(async move |this, cx| {
                    let installed = cx
                        .background_spawn(async move { install.install_package(&file) })
                        .await;
                    let _ = this.update(cx, |this, cx| match installed {
                        // Closed on purpose: do not start it again.
                        Ok(_) => cx.quit(),
                        Err(error) => this.failed(&error, version, page, cx),
                    });
                })
                .detach();
                true
            }
        }
    }

    /// Keeps that installing `version` was started, so its first start
    /// can say "update done" once.
    fn mark_pending(&self, version: &Version) {
        Kept {
            auto: self.auto,
            seen: Some(self.seen.clone()),
            pending: Some(version.clone()),
        }
        .write(&self.state);
    }

    /// Starts `executable`, the new version, in place of this one.
    fn relaunch(&self, executable: PathBuf, cx: &mut Context<Self>) {
        match self.applied {
            Applied::ByUser => {
                cx.set_restart_path(executable);
                cx.restart();
            }
            Applied::Unattended => {
                tracing::info!(executable = %executable.display(), "update installed; quitting for the service to start it");
                cx.quit();
            }
        }
    }

    /// Restarts into the update, installing it first if it is a package,
    /// or opens the release page when it must be downloaded by hand.
    fn apply(&mut self, cx: &mut Context<Self>) {
        if let Stage::Ready { version, .. } = &self.stage {
            let version = version.clone();
            self.mark_pending(&version);
        }
        match self.stage.clone() {
            Stage::Ready {
                staged: Staged::Replaced(file),
                ..
            } => self.relaunch(file, cx),
            Stage::Ready {
                staged: Staged::Installer(file),
                version,
                page,
            } => {
                if matches!(self.install, Install::Setup) {
                    match Install::run_setup(&file) {
                        Ok(()) => cx.quit(),
                        Err(error) => self.failed(&error, version, page, cx),
                    }
                    return;
                }
                self.stage = Stage::Installing;
                cx.notify();
                let install = self.install.clone();
                cx.spawn(async move |this, cx| {
                    let installed = cx
                        .background_spawn(async move { install.install_package(&file) })
                        .await;
                    let _ = this.update(cx, |this, cx| match installed {
                        Ok(executable) => this.relaunch(executable, cx),
                        Err(error) => this.failed(&error, version, page, cx),
                    });
                })
                .detach();
            }
            Stage::Offered { page, .. } => cx.open_url(&page),
            Stage::Current | Stage::Installing | Stage::Done { .. } => {}
        }
    }

    fn failed(
        &mut self,
        error: &UpdateError,
        version: Version,
        page: String,
        cx: &mut Context<Self>,
    ) {
        tracing::error!(%error, "update not installed");
        self.show(Stage::Offered { version, page }, cx);
    }
}

/// This copy's version.
fn current_version() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or(Version::new(0, 0, 0))
}

/// The choices kept in [`STATE`], one `key=value` a line.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Kept {
    auto: bool,
    seen: Option<Version>,
    pending: Option<Version>,
}

impl Kept {
    fn read(path: &std::path::Path) -> Self {
        let mut kept = Self {
            auto: true,
            seen: None,
            pending: None,
        };
        if let Ok(text) = std::fs::read_to_string(path) {
            for line in text.lines() {
                let Some((key, value)) = line.trim().split_once('=') else {
                    continue;
                };
                match key.trim() {
                    "auto" => kept.auto = value.trim() != "off",
                    "seen" => kept.seen = Version::parse(value.trim()).ok(),
                    "pending" => kept.pending = Version::parse(value.trim()).ok(),
                    _ => {}
                }
            }
        }
        kept
    }

    fn write(&self, path: &std::path::Path) {
        let mut text = format!("auto={}\n", if self.auto { "on" } else { "off" });
        if let Some(seen) = &self.seen {
            text.push_str(&format!("seen={seen}\n"));
        }
        if let Some(pending) = &self.pending {
            text.push_str(&format!("pending={pending}\n"));
        }
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(error) = std::fs::write(path, text) {
            tracing::warn!(%error, path = %path.display(), "could not keep the update choices");
        }
    }
}

/// The updates section of the settings window.
pub struct UpdateSettings {
    updater: Entity<Updater>,
}

impl std::fmt::Debug for UpdateSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UpdateSettings").finish_non_exhaustive()
    }
}

impl UpdateSettings {
    /// Shows and changes `updater`'s auto update choice.
    pub fn new(updater: Entity<Updater>, cx: &mut Context<Self>) -> Self {
        cx.observe(&updater, |_, _, cx| cx.notify()).detach();
        Self { updater }
    }
}

impl Render for UpdateSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let auto = self.updater.read(cx).auto();
        let updater = self.updater.clone();
        div().flex().flex_col().child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .px_5()
                .py_3()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(cx.tr("Auto update"))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(rgb(theme.muted))
                                .child(cx.tr(
                                    "YAYAChats looks for a new signed version, downloads it \
                                     in the background, and installs it when you close \
                                     YAYAChats or press Restart to update. After it starts \
                                     again it says update done once. Off, nothing is \
                                     looked for or downloaded.",
                                )),
                        ),
                )
                .child(
                    Switch::new("auto-update", auto).on_toggle(move |on, _, cx| {
                        updater.update(cx, |updater, cx| updater.set_auto(on, cx));
                    }),
                ),
        )
    }
}

/// The update for `install`, newer than `current`, downloaded when this
/// copy can install it; `None` when natizap is current.
fn find(
    install: &Install,
    cache: &std::path::Path,
    current: &Version,
) -> Result<Option<Stage>, UpdateError> {
    let release = Release::latest()?;
    if release.version <= *current {
        return Ok(None);
    }
    tracing::info!(version = %release.version, "a newer YAYAChats is out");
    let offered = Stage::Offered {
        version: release.version.clone(),
        page: release.page.clone(),
    };
    match install.stage(&release, cache) {
        Ok(Some(staged)) => Ok(Some(Stage::Ready {
            version: release.version,
            staged,
            page: release.page,
        })),
        Ok(None) => Ok(Some(offered)),
        Err(error) => {
            tracing::error!(%error, "could not download the update");
            Ok(Some(offered))
        }
    }
}

impl Render for Updater {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        if let Stage::Ready { version, .. } | Stage::Offered { version, .. } = &self.stage
            && self.dismissed.as_ref() == Some(version)
        {
            return div().into_any_element();
        }
        let (note, action): (SharedString, Option<&'static str>) = match &self.stage {
            Stage::Current => return div().into_any_element(),
            Stage::Done { version } => (
                fill(
                    cx.tr("Update done — YAYAChats {version}"),
                    &[("version", &version.to_string())],
                )
                .into(),
                None,
            ),
            Stage::Ready { version, .. } => (
                fill(
                    cx.tr("YAYAChats {version} is ready"),
                    &[("version", &version.to_string())],
                )
                .into(),
                Some("Restart to update"),
            ),
            Stage::Installing => (cx.tr("Installing the update…").into(), None),
            Stage::Offered { version, .. } => (
                fill(
                    cx.tr("YAYAChats {version} is out"),
                    &[("version", &version.to_string())],
                )
                .into(),
                Some("Download"),
            ),
        };
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(note),
            )
            .children(action.map(|label| {
                Button::new("update")
                    .label(cx.tr(label))
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Primary)
                    .on_click(cx.listener(|this, _, _, cx| this.apply(cx)))
            }))
            .child(
                Button::new("update-later")
                    .label(cx.tr(if matches!(self.stage, Stage::Done { .. }) {
                        "OK"
                    } else {
                        "Later"
                    }))
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Ghost)
                    .on_click(cx.listener(|this, _, _, cx| this.later(cx))),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kept_choices_round_trip_and_default_auto_on() {
        let dir = std::env::temp_dir().join(format!("natizap-update-{}", std::process::id()));
        let path = dir.join(STATE);
        // Nothing kept: auto on, no version seen, nothing pending.
        assert_eq!(
            Kept::read(&path),
            Kept {
                auto: true,
                seen: None,
                pending: None
            }
        );
        let kept = Kept {
            auto: false,
            seen: Version::parse("1.0.1").ok(),
            pending: Version::parse("1.0.2").ok(),
        };
        kept.write(&path);
        assert_eq!(Kept::read(&path), kept);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
