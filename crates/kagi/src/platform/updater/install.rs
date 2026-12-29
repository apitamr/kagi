//! The blocking side of updating: asking GitHub, downloading with the checksum checked, installing.

use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::OnceLock,
    time::Duration,
};

use kagi_core::{Durability, Error, Package, PartFile, Release, ReleaseAsset, Result};
use ureq::Agent;

use crate::platform::http::{Hashing, Timeouts};

/// Kagi's latest release.
const LATEST: &str = "https://api.github.com/repos/apitamr/kagi/releases/latest";
const TIMEOUTS: Timeouts = Timeouts {
    connect: Duration::from_secs(15),
    answer: Duration::from_secs(30),
    body: Duration::from_mins(15),
};

/// How this copy was installed, which decides how it updates.
#[derive(Debug)]
pub enum Install {
    /// An AppImage, running from this file.
    AppImage(PathBuf),
    /// The Windows installer's, under Program Files.
    Msi,
    /// The .deb's, at this path: apt installs the new one.
    Deb(PathBuf),
    /// The Arch package's, at this path: pacman installs the new one.
    Pacman(PathBuf),
    /// A Flatpak's: Flatpak installs the new one where it came from.
    Flatpak,
    /// The snap's: the Snap Store installs the new one by itself, so it's only told.
    Snap,
    /// Another package manager's, or built by hand: only told.
    Managed,
    /// The macOS app, in this bundle in an Applications folder: the new one replaces it.
    Mac(PathBuf),
    /// The macOS app run from anywhere else, or by who can't write there: only told.
    Dmg,
}

impl Install {
    /// What core's rules call it.
    pub fn package(&self) -> Package {
        match self {
            Self::AppImage(_) => Package::AppImage,
            Self::Msi => Package::Msi,
            Self::Deb(_) => Package::Deb,
            Self::Pacman(_) => Package::Pacman,
            Self::Flatpak => Package::Flatpak,
            Self::Mac(_) => Package::Dmg,
            Self::Snap | Self::Managed | Self::Dmg => Package::Managed,
        }
    }

    /// How a copy that's only told gets the new version, for the toast.
    pub fn brings_it(&self) -> &'static str {
        match self {
            Self::Snap => {
                "the Snap Store installs it by itself within a few hours, or now with \
                 `sudo snap refresh kagi`"
            }
            Self::Mac(_) | Self::Dmg => "download it from its release page",
            _ => "your package manager brings the new one",
        }
    }

    /// Where a copy that's only told goes: the snap's App Center page, else the release's `page`.
    pub fn where_to_update(&self, page: &str) -> String {
        match self {
            Self::Snap => "snap://kagi".to_owned(),
            _ => page.to_owned(),
        }
    }
}

/// How this copy was installed, read once. Anything releases aren't built for is only told.
pub fn installed() -> &'static Install {
    static INSTALLED: OnceLock<Install> = OnceLock::new();
    INSTALLED.get_or_init(|| {
        if cfg!(target_os = "macos") {
            std::env::current_exe()
                .ok()
                .and_then(|exe| super::mac::bundle(&exe, dirs::home_dir().as_deref()))
                .filter(|app| super::mac::replaceable(app))
                .map_or(Install::Dmg, Install::Mac)
        } else if kagi_core::Cpu::current().is_none() {
            Install::Managed
        } else if let Some(running) = std::env::var_os("APPIMAGE") {
            // Set by the AppImage's runtime to the file it runs from.
            Install::AppImage(running.into())
        } else if cfg!(windows) && installed_by_msi() {
            Install::Msi
        } else if std::env::var_os("FLATPAK_ID").is_some() {
            // Set by Flatpak in every app it runs.
            Install::Flatpak
        } else if std::env::var_os("SNAP").is_some() {
            // Set by snapd in every snap it runs.
            Install::Snap
        } else if let Ok(exe) = std::env::current_exe()
            && cfg!(target_os = "linux")
        {
            system_package(&exe, Path::new("/")).unwrap_or(Install::Managed)
        } else {
            Install::Managed
        }
    })
}

fn installed_by_msi() -> bool {
    let (Ok(exe), Some(programs)) = (std::env::current_exe(), std::env::var_os("ProgramFiles"))
    else {
        return false;
    };
    exe.starts_with(programs)
}

/// The system package `exe` was installed from, looking under `root`; `None` for anything else.
fn system_package(exe: &Path, root: &Path) -> Option<Install> {
    // Both put it here, as their packages are made (`scripts/linux`).
    if exe != Path::new("/usr/bin/kagi") {
        return None;
    }
    if root.join("var/lib/dpkg/info/kagi.list").is_file() {
        return Some(Install::Deb(exe.to_path_buf()));
    }
    let pacman = std::fs::read_dir(root.join("var/lib/pacman/local")).ok()?;
    pacman
        .flatten()
        .any(|entry| entry.file_name().to_string_lossy().starts_with("kagi-bin-"))
        .then(|| Install::Pacman(exe.to_path_buf()))
}

fn agent() -> Agent {
    crate::platform::http::agent(TIMEOUTS)
}

/// Asks GitHub for the latest release.
pub fn latest() -> Result<Release> {
    let mut response = agent()
        .get(LATEST)
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|error| match error {
            ureq::Error::StatusCode(404) => Error::Update("No published release was found.".into()),
            other => Error::Update(format!("GitHub can't be reached: {other}")),
        })?;
    let json = response
        .body_mut()
        .read_to_string()
        .map_err(|error| Error::Update(format!("GitHub's answer can't be read: {error}")))?;
    Release::from_github(&json)
}

/// A downloaded update, ready for [`Staged::launch`].
#[derive(Debug, Clone)]
pub enum Staged {
    /// The AppImage, already replaced: launching starts the new one.
    AppImage(PathBuf),
    /// The installer, downloaded: launching runs it, then the app.
    Msi(PathBuf),
    /// Installed by the package manager already: launching starts the program at this path.
    Installed(PathBuf),
    /// Installed by Flatpak: launching starts the new version.
    Flatpak,
    /// The macOS app, copied to `staged`: launching puts it in `app`'s place, to open
    /// once this one has quit.
    Mac { app: PathBuf, staged: PathBuf },
}

impl Staged {
    /// Starts the new version: the app quits right after.
    pub fn launch(&self) -> Result<()> {
        let started = match self {
            Self::AppImage(path) => std::process::Command::new(path).spawn().map(drop),
            Self::Msi(installer) => run_installer(installer),
            Self::Installed(program) => std::process::Command::new(program).spawn().map(drop),
            Self::Flatpak => super::flatpak::restart(),
            Self::Mac { app, staged } => {
                super::mac::replace(app, staged, |old| super::mac::restart(app, staged, old))
            }
        };
        started.map_err(|error| Error::Update(format!("The update can't be started: {error}")))
    }
}

/**
 * Downloads `asset` for `install` and checks its checksum; an AppImage then replaces the
 * running one's file.
 */
pub fn download(asset: &ReleaseAsset, install: &Install) -> Result<Staged> {
    match install {
        /*
         * Written beside the AppImage, so putting it in place is a rename;
         * a failed or wrong download leaves the running one untouched.
         */
        Install::AppImage(running) => {
            let failed = |error: std::io::Error| {
                Error::Update(format!("{} can't be replaced: {error}", running.display()))
            };
            let mut part = PartFile::create(running).map_err(failed)?;
            fetch(asset, &mut part)?;
            part.executable().map_err(failed)?;
            part.commit(Durability::Durable).map_err(failed)?;
            Ok(Staged::AppImage(running.clone()))
        }
        Install::Msi => {
            let path = std::env::temp_dir().join(&asset.name);
            fetch_to(asset, &path)?;
            Ok(Staged::Msi(path))
        }
        Install::Deb(program) | Install::Pacman(program) => {
            let path = std::env::temp_dir().join(&asset.name);
            let installed = fetch_to(asset, &path).and_then(|()| install_package(install, &path));
            std::fs::remove_file(&path).ok();
            installed.map(|()| Staged::Installed(program.clone()))
        }
        Install::Mac(app) => {
            let image = std::env::temp_dir().join(&asset.name);
            let staged = fetch_to(asset, &image).and_then(|()| super::mac::stage(&image, app));
            std::fs::remove_file(&image).ok();
            staged.map(|staged| Staged::Mac {
                app: app.clone(),
                staged,
            })
        }
        // Nothing to download: Flatpak brings it from the repository.
        Install::Flatpak => super::flatpak::update().map(|()| Staged::Flatpak),
        Install::Snap | Install::Managed | Install::Dmg => {
            Err(Error::Update("This copy doesn't update itself.".into()))
        }
    }
}

/// [`fetch`] into a file at `path`, put there only once whole and checked.
fn fetch_to(asset: &ReleaseAsset, path: &Path) -> Result<()> {
    let failed = |error: std::io::Error| Error::Update(format!("The download failed: {error}"));
    let mut part = PartFile::create(path).map_err(failed)?;
    fetch(asset, &mut part)?;
    part.commit(Durability::Cache).map_err(failed)
}

/// As root through pkexec: the system asks for the password in its own dialog, never in the app.
fn install_package(install: &Install, path: &Path) -> Result<()> {
    let Some(command) = package_command(install, path) else {
        return Err(Error::Update("This copy doesn't update itself.".into()));
    };
    let status = std::process::Command::new("pkexec")
        .args(&command)
        .status()
        .map_err(|error| {
            Error::Update(format!(
                "The update can't be installed: pkexec didn't start ({error}). \
                 Install it from the release page."
            ))
        })?;
    match status.code() {
        Some(0) => Ok(()),
        // pkexec's own: the password dialog was dismissed, or refused.
        Some(126 | 127) => Err(Error::Update(
            "The update wasn't installed: the password wasn't given.".into(),
        )),
        _ => Err(Error::Update(format!(
            "The update wasn't installed: {} exited with {status}.",
            command
                .first()
                .map_or("the package manager", String::as_str)
        ))),
    }
}

fn package_command(install: &Install, path: &Path) -> Option<Vec<String>> {
    let path = path.display().to_string();
    match install {
        Install::Deb(_) => Some(vec!["apt-get".into(), "install".into(), "-y".into(), path]),
        Install::Pacman(_) => Some(vec![
            "pacman".into(),
            "-U".into(),
            "--noconfirm".into(),
            path,
        ]),
        Install::AppImage(_)
        | Install::Msi
        | Install::Flatpak
        | Install::Snap
        | Install::Managed
        | Install::Mac(_)
        | Install::Dmg => None,
    }
}

fn fetch(asset: &ReleaseAsset, out: &mut impl Write) -> Result<()> {
    let failed = |error: std::io::Error| Error::Update(format!("The download failed: {error}"));
    let mut response = agent()
        .get(&asset.url)
        .call()
        .map_err(|error| Error::Update(format!("The download failed: {error}")))?;
    let mut hashing = Hashing::new(out);
    std::io::copy(&mut response.body_mut().as_reader(), &mut hashing).map_err(failed)?;
    if hashing.finish(&asset.sha256).1 {
        Ok(())
    } else {
        Err(Error::Update(format!(
            "{} doesn't match its checksum; it wasn't installed.",
            asset.name
        )))
    }
}

/// From a hidden shell that outlives the app, which quits so its files can be replaced.
#[cfg(windows)]
fn run_installer(installer: &Path) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt as _;
    let exe = std::env::current_exe()?;
    kagi_drivers::background_command("cmd")
        .raw_arg(installer_command(installer, &exe))
        .spawn()
        .map(drop)
}

#[cfg(not(windows))]
fn run_installer(_: &Path) -> std::io::Result<()> {
    Err(std::io::Error::other("the installer runs on Windows only"))
}

/**
 * `cmd`'s arguments for [`run_installer`]: with `/S` it runs what's
 * between the outer quotes as written. It waits a few seconds first, for
 * the app to have quit and let go of its files (`timeout` needs a console
 * this `cmd` lacks, so `ping`). The app starts again whether the install
 * worked or was cancelled.
 */
#[cfg(any(windows, test))]
fn installer_command(installer: &Path, exe: &Path) -> String {
    format!(
        r#"/S /C "ping -n 4 127.0.0.1 >nul & start "" /wait msiexec /i "{}" /passive & start "" "{}"""#,
        installer.display(),
        exe.display()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest as _, Sha256};

    #[test]
    fn checksums_print_as_github_reports_them() {
        assert_eq!(
            format!("{:x}", Sha256::digest(b"kagi")),
            "d80b4f1b596b87ac1979c8dab09af199512127a3f09610ba759eca693a61691d"
        );
    }

    #[test]
    fn the_installer_waits_then_starts_the_app_again() {
        assert_eq!(
            installer_command(
                Path::new(r"C:\Temp\kagi-0.2.0-x64.msi"),
                Path::new(r"C:\Program Files\kagi\kagi.exe")
            ),
            r#"/S /C "ping -n 4 127.0.0.1 >nul & start "" /wait msiexec /i "C:\Temp\kagi-0.2.0-x64.msi" /passive & start "" "C:\Program Files\kagi\kagi.exe"""#
        );
    }

    #[test]
    fn a_system_package_is_told_by_its_package_manager() {
        let root = tempfile::tempdir().unwrap();
        let exe = Path::new("/usr/bin/kagi");
        assert!(system_package(exe, root.path()).is_none(), "neither's");
        let pacman = root.path().join("var/lib/pacman/local");
        std::fs::create_dir_all(pacman.join("kagi-bin-0.4.0-1")).unwrap();
        assert!(matches!(
            system_package(exe, root.path()),
            Some(Install::Pacman(_))
        ));
        let dpkg = root.path().join("var/lib/dpkg/info");
        std::fs::create_dir_all(&dpkg).unwrap();
        std::fs::write(dpkg.join("kagi.list"), "/usr/bin/kagi\n").unwrap();
        assert!(matches!(
            system_package(exe, root.path()),
            Some(Install::Deb(_))
        ));
        assert!(system_package(Path::new("/home/me/kagi"), root.path()).is_none());
    }

    #[test]
    fn packages_install_with_their_package_manager() {
        let deb = Path::new("/tmp/kagi_0.5.0_amd64.deb");
        assert_eq!(
            package_command(&Install::Deb(PathBuf::new()), deb).unwrap(),
            ["apt-get", "install", "-y", "/tmp/kagi_0.5.0_amd64.deb"]
        );
        let arch = Path::new("/tmp/kagi-bin-0.5.0-1-x86_64.pkg.tar.zst");
        assert_eq!(
            package_command(&Install::Pacman(PathBuf::new()), arch).unwrap(),
            [
                "pacman",
                "-U",
                "--noconfirm",
                "/tmp/kagi-bin-0.5.0-1-x86_64.pkg.tar.zst"
            ]
        );
        assert!(package_command(&Install::Managed, deb).is_none());
    }

    #[test]
    fn a_snap_is_told_the_store_brings_it() {
        assert!(Install::Snap.brings_it().contains("sudo snap refresh kagi"));
        assert_eq!(
            Install::Managed.brings_it(),
            "your package manager brings the new one"
        );
        assert_eq!(
            Install::Snap.package(),
            Package::Managed,
            "nothing to download"
        );
        let page = "https://github.com/apitamr/kagi/releases/tag/v0.5.5";
        assert_eq!(Install::Snap.where_to_update(page), "snap://kagi");
        assert_eq!(Install::Managed.where_to_update(page), page);
    }

    #[test]
    fn the_mac_app_updates_itself_only_once_installed() {
        let installed = Install::Mac(PathBuf::new());
        assert_eq!(installed.package(), Package::Dmg);
        assert_eq!(installed.brings_it(), Install::Dmg.brings_it());
        assert_eq!(Install::Dmg.package(), Package::Managed);
        assert_eq!(
            Install::Dmg.brings_it(),
            "download it from its release page"
        );
        let page = "https://github.com/apitamr/kagi/releases/tag/v0.5.5";
        assert_eq!(Install::Dmg.where_to_update(page), page);
    }
}
