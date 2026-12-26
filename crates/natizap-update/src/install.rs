//! How this copy of natizap was installed, which decides how an update
//! reaches it: an AppImage or an unpacked archive is replaced in place, a
//! system package goes through the package manager, Windows through its
//! installer.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::UpdateError;
use crate::release::Release;

/// Where a package says which kind it is, relative to the executable's
/// directory: each package installs it with its own kind written in it.
const PACKAGE_MARK: &str = "../lib/natizap/install-kind";
/// Where the Linux archive says so, beside the executable it unpacks.
const ARCHIVE_MARK: &str = "install-kind";
/// The executable's name inside the Linux archive.
const ARCHIVED_EXECUTABLE: &str = "natizap";

/// How this copy was installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Install {
    /// A single AppImage file.
    AppImage(PathBuf),
    /// The Linux archive unpacked by hand, and the executable it holds.
    Archive(PathBuf),
    /// A system package, and the executable it installed.
    Package(Package, PathBuf),
    /// Installed on Windows with natizap's installer.
    Setup,
    /// Built or unpacked by hand, or on a platform without release builds:
    /// only the release page is offered.
    Manual,
}

/// A processor releases are built for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Arch {
    X86_64,
    Aarch64,
}

impl Arch {
    /// The one natizap runs on, if releases are built for it.
    fn current() -> Option<Self> {
        match std::env::consts::ARCH {
            "x86_64" => Some(Self::X86_64),
            "aarch64" => Some(Self::Aarch64),
            _ => None,
        }
    }
}

/// A system package format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Package {
    Deb,
    Rpm,
    Pacman,
}

/// An update downloaded and ready to apply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Staged {
    /// Already in place: restarting runs it.
    Replaced(PathBuf),
    /// A package or installer to run.
    Installer(PathBuf),
}

impl Install {
    /// How the copy running from `executable` was installed.
    pub(crate) fn detect(executable: &Path) -> Self {
        // Releases are built for these alone.
        if Arch::current().is_none() {
            return Self::Manual;
        }
        if cfg!(windows) {
            // The installer leaves its uninstaller beside the executable.
            let installed = executable
                .parent()
                .is_some_and(|dir| dir.join("unins000.exe").exists());
            return if installed { Self::Setup } else { Self::Manual };
        }
        // The AppImage runtime names the file it runs from.
        if let Some(image) = std::env::var_os("APPIMAGE") {
            return Self::AppImage(PathBuf::from(image));
        }
        let kind = executable.parent().and_then(|dir| {
            std::fs::read_to_string(dir.join(ARCHIVE_MARK))
                .or_else(|_| std::fs::read_to_string(dir.join(PACKAGE_MARK)))
                .ok()
        });
        match kind.as_deref().map(str::trim) {
            Some("archive") => Self::Archive(executable.to_owned()),
            Some("deb") => Self::Package(Package::Deb, executable.to_owned()),
            Some("rpm") => Self::Package(Package::Rpm, executable.to_owned()),
            Some("pacman") => Self::Package(Package::Pacman, executable.to_owned()),
            _ => Self::Manual,
        }
    }

    /// The end of the name of the release file this copy updates from.
    fn suffix(&self) -> Option<String> {
        let arch = Arch::current()?;
        let (x86, arm) = match self {
            Self::AppImage(_) => ("-x86_64.AppImage", "-aarch64.AppImage"),
            Self::Archive(_) => ("-x86_64-linux.tar.gz", "-aarch64-linux.tar.gz"),
            // Debian calls them amd64 and arm64.
            Self::Package(Package::Deb, _) => ("_amd64.deb", "_arm64.deb"),
            Self::Package(Package::Rpm, _) => (".x86_64.rpm", ".aarch64.rpm"),
            Self::Package(Package::Pacman, _) => ("-x86_64.pkg.tar.zst", "-aarch64.pkg.tar.zst"),
            Self::Setup => ("-x86_64-setup.exe", "-arm64-setup.exe"),
            Self::Manual => return None,
        };
        Some(
            match arch {
                Arch::X86_64 => x86,
                Arch::Aarch64 => arm,
            }
            .to_owned(),
        )
    }

    /// Downloads `release` for this copy: an AppImage straight over the
    /// running one, which keeps running from memory, and an archive's
    /// executable likewise; a package or installer into `cache`. `None`
    /// for a copy updated by hand.
    pub(crate) fn stage(
        &self,
        release: &Release,
        cache: &Path,
    ) -> Result<Option<Staged>, UpdateError> {
        let Some(suffix) = self.suffix() else {
            return Ok(None);
        };
        let asset = release
            .asset(&suffix)
            .ok_or_else(|| UpdateError::Missing(suffix.clone()))?;
        if let Self::AppImage(image) = self {
            // Beside it, so the rename over it stays on one file system.
            let part = image.with_extension("AppImage.part");
            release.download(asset, &part)?;
            make_executable(&part)?;
            std::fs::rename(&part, image)?;
            return Ok(Some(Staged::Replaced(image.clone())));
        }
        std::fs::create_dir_all(cache)?;
        let file = cache.join(&asset.name);
        release.download(asset, &file)?;
        if let Self::Archive(executable) = self {
            let part = executable.with_extension("part");
            // The archive goes only once its executable is out:
            // kept on a failed unpack, the next look reuses it
            // instead of downloading the package again.
            unpack_executable(&file, &part)?;
            std::fs::remove_file(&file)?;
            make_executable(&part)?;
            std::fs::rename(&part, executable)?;
            return Ok(Some(Staged::Replaced(executable.clone())));
        }
        Ok(Some(Staged::Installer(file)))
    }

    /// Installs `file`, a staged package, asking for the administrator's
    /// password through polkit, and waits for it. Returns the executable to
    /// start again.
    pub(crate) fn install_package(&self, file: &Path) -> Result<PathBuf, UpdateError> {
        let Self::Package(package, executable) = self else {
            return Err(UpdateError::Install("not a package install".into()));
        };
        let mut command = Command::new("pkexec");
        match package {
            // apt also installs dependencies a new version gained.
            Package::Deb => command.args(["apt-get", "install", "-y"]),
            Package::Rpm => command.args(["rpm", "-U", "--replacepkgs"]),
            Package::Pacman => command.args(["pacman", "-U", "--noconfirm"]),
        };
        let status = command.arg(file).status()?;
        if status.success() {
            Ok(executable.clone())
        } else {
            Err(UpdateError::Install(format!(
                "the package manager exited with {status}"
            )))
        }
    }

    /// Starts the Windows installer `file` without its wizard; it closes
    /// natizap, updates it and starts it again.
    pub(crate) fn run_setup(file: &Path) -> Result<(), UpdateError> {
        Command::new(file)
            .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"])
            .spawn()?;
        Ok(())
    }
}

/// Writes the executable the gzipped tar `archive` holds to `into`.
fn unpack_executable(archive: &Path, into: &Path) -> Result<(), UpdateError> {
    let gzip = flate2::read::GzDecoder::new(std::fs::File::open(archive)?);
    let mut archive = tar::Archive::new(gzip);
    for entry in archive.entries()? {
        let mut entry = entry?;
        let path = entry.path()?;
        if path.file_name() == Some(std::ffi::OsStr::new(ARCHIVED_EXECUTABLE)) {
            let mut file = std::fs::File::create(into)?;
            std::io::copy(&mut entry, &mut file)?;
            return Ok(());
        }
    }
    Err(UpdateError::Missing(format!(
        "{ARCHIVED_EXECUTABLE} in the archive"
    )))
}

#[cfg(unix)]
fn make_executable(file: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755))
}

#[cfg(not(unix))]
fn make_executable(_: &Path) -> std::io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_package_is_told_by_the_mark_it_installs() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("natizap-install-{}", std::process::id()));
        std::fs::create_dir_all(root.join("usr/bin"))?;
        std::fs::create_dir_all(root.join("usr/lib/natizap"))?;
        let executable = root.join("usr/bin/natizap");
        let unmarked = Install::detect(&executable);
        std::fs::write(root.join("usr/lib/natizap/install-kind"), "rpm\n")?;
        let marked = Install::detect(&executable);
        std::fs::remove_dir_all(&root)?;
        if std::env::var_os("APPIMAGE").is_none() && cfg!(not(windows)) {
            assert_eq!(unmarked, Install::Manual);
            assert_eq!(marked, Install::Package(Package::Rpm, executable));
        }
        Ok(())
    }

    #[test]
    fn an_archive_is_told_by_the_mark_beside_its_executable() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("natizap-archive-{}", std::process::id()));
        std::fs::create_dir_all(&root)?;
        let executable = root.join("natizap");
        std::fs::write(root.join("install-kind"), "archive\n")?;
        let marked = Install::detect(&executable);
        std::fs::remove_dir_all(&root)?;
        if std::env::var_os("APPIMAGE").is_none() && cfg!(not(windows)) {
            assert_eq!(marked, Install::Archive(executable));
        }
        Ok(())
    }

    #[test]
    fn unpacks_the_executable_and_nothing_else() -> Result<(), UpdateError> {
        let root = std::env::temp_dir().join(format!("natizap-unpack-{}", std::process::id()));
        std::fs::create_dir_all(&root)?;
        let archive = root.join("natizap.tar.gz");
        let gzip = flate2::write::GzEncoder::new(
            std::fs::File::create(&archive)?,
            flate2::Compression::fast(),
        );
        let mut builder = tar::Builder::new(gzip);
        for (name, body) in [
            ("natizap-9.9.9/natizap.desktop", &b"[Desktop Entry]"[..]),
            ("natizap-9.9.9/natizap", &b"new natizap"[..]),
        ] {
            let mut header = tar::Header::new_gnu();
            header.set_size(body.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            builder.append_data(&mut header, name, body)?;
        }
        builder.into_inner()?.finish()?;
        let into = root.join("natizap.part");
        let unpacked = unpack_executable(&archive, &into);
        let written = std::fs::read(&into);
        std::fs::remove_dir_all(&root)?;
        unpacked?;
        assert_eq!(written?, b"new natizap");
        Ok(())
    }
}
