//! Updates: reading the latest GitHub release and deciding what this install can do with it.

use std::{fmt, str::FromStr};

use serde::Deserialize;

use crate::{Error, Result};

/// A release version, `major.minor.patch`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    /// Incompatible changes.
    pub major: u32,
    /// New features.
    pub minor: u32,
    /// Fixes.
    pub patch: u32,
}

impl FromStr for Version {
    type Err = Error;

    /// A pre-release (`1.2.3-rc1`) is refused, so one is never offered.
    fn from_str(text: &str) -> Result<Self> {
        let invalid = || Error::Update(format!("\u{201c}{text}\u{201d} is not a version"));
        let mut parts = text.strip_prefix('v').unwrap_or(text).split('.');
        let mut next = || {
            parts
                .next()
                .and_then(|part| part.parse::<u32>().ok())
                .ok_or_else(invalid)
        };
        let version = Self {
            major: next()?,
            minor: next()?,
            patch: next()?,
        };
        if parts.next().is_some() {
            return Err(invalid());
        }
        Ok(version)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// How this copy of the app was installed, which decides how it updates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Package {
    /// A Linux AppImage: the new one replaces the file.
    AppImage,
    /// The Windows installer: the new one upgrades it.
    Msi,
    /// The .deb (Ubuntu, Debian): apt installs the new one.
    Deb,
    /// The Arch package (`kagi-bin`): pacman installs the new one.
    Pacman,
    /// A Flatpak from Kagi's repository: Flatpak installs the new one from there.
    Flatpak,
    /// The macOS app: the one in the new disk image replaces it.
    Dmg,
    /// Installed by a package manager (or built by hand): only told.
    Managed,
}

/// The processor a release's file is built for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cpu {
    /// Intel and AMD, 64-bit.
    X86_64,
    /// 64-bit ARM: ARM laptops and servers, Linux on Apple silicon.
    Aarch64,
}

impl Cpu {
    /// This build's, when releases are built for it.
    #[must_use]
    pub fn current() -> Option<Self> {
        if cfg!(target_arch = "x86_64") {
            Some(Self::X86_64)
        } else if cfg!(target_arch = "aarch64") {
            Some(Self::Aarch64)
        } else {
            None
        }
    }

    fn kernel(self) -> &'static str {
        match self {
            Self::X86_64 => "x86_64",
            Self::Aarch64 => "aarch64",
        }
    }

    fn debian(self) -> &'static str {
        match self {
            Self::X86_64 => "amd64",
            Self::Aarch64 => "arm64",
        }
    }
}

/// A file attached to a release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseAsset {
    /// The file's name, e.g. `kagi-0.2.0-x86_64.AppImage`.
    pub name: String,
    /// Where to download it.
    pub url: String,
    /// Its SHA-256 as lowercase hex, to check the download against.
    pub sha256: String,
}

/// The latest published release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// Its version, from the tag.
    pub version: Version,
    /// Its page, with the notes.
    pub page: String,
    /// Its notes as written (Markdown); empty without any.
    pub notes: String,
    /// Its files that have a checksum; any other can't be checked, so it isn't installed.
    pub assets: Vec<ReleaseAsset>,
}

impl Release {
    /**
     * Reads GitHub's `releases/latest` answer.
     *
     * # Errors
     * [`Error::Update`] if it isn't one, or its tag isn't a version.
     */
    pub fn from_github(json: &str) -> Result<Self> {
        #[derive(Deserialize)]
        struct Answer {
            tag_name: String,
            html_url: String,
            #[serde(default)]
            body: Option<String>,
            #[serde(default)]
            assets: Vec<Asset>,
        }
        #[derive(Deserialize)]
        struct Asset {
            name: String,
            browser_download_url: String,
            digest: Option<String>,
        }
        let answer: Answer = serde_json::from_str(json)
            .map_err(|error| Error::Update(format!("GitHub's answer can't be read: {error}")))?;
        Ok(Self {
            version: answer.tag_name.parse()?,
            page: answer.html_url,
            notes: answer.body.unwrap_or_default().trim().to_owned(),
            assets: answer
                .assets
                .into_iter()
                .filter_map(|asset| {
                    let digest = asset.digest?;
                    Some(ReleaseAsset {
                        sha256: digest.strip_prefix("sha256:")?.to_lowercase(),
                        name: asset.name,
                        url: asset.browser_download_url,
                    })
                })
                .collect(),
        })
    }

    /// The file that updates `package` on a `cpu` machine, if the release has one.
    #[must_use]
    pub fn asset_for(&self, package: Package, cpu: Cpu) -> Option<&ReleaseAsset> {
        let (version, kernel, debian) = (self.version, cpu.kernel(), cpu.debian());
        let name = match (package, cpu) {
            (Package::AppImage, _) => format!("kagi-{version}-{kernel}.AppImage"),
            (Package::Msi, Cpu::X86_64) => format!("kagi-{version}-x64.msi"),
            (Package::Deb, _) => format!("kagi_{version}_{debian}.deb"),
            (Package::Pacman, Cpu::X86_64) => format!("kagi-bin-{version}-1-x86_64.pkg.tar.zst"),
            (Package::Flatpak, _) => format!("kagi-{version}-{kernel}.flatpak"),
            (Package::Dmg, Cpu::Aarch64) => format!("kagi-{version}.dmg"),
            (Package::Msi | Package::Pacman, Cpu::Aarch64)
            | (Package::Dmg, Cpu::X86_64)
            | (Package::Managed, _) => return None,
        };
        self.assets.iter().find(|asset| asset.name == name)
    }
}

/// What to offer when a newer release is out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Offer {
    /// Download `asset` and install it.
    Install {
        /// The new version.
        version: Version,
        /// The file to install.
        asset: ReleaseAsset,
    },
    /// Say it's out, with its page, for the package manager to update.
    Announce {
        /// The new version.
        version: Version,
        /// The release's page.
        page: String,
    },
}

impl Offer {
    /// The version offered.
    #[must_use]
    pub fn version(&self) -> Version {
        match self {
            Self::Install { version, .. } | Self::Announce { version, .. } => *version,
        }
    }
}

/// What `release` offers a `package` install on `cpu` running `current`: nothing unless it's newer.
#[must_use]
pub fn offer(current: Version, release: &Release, package: Package, cpu: Cpu) -> Option<Offer> {
    if release.version <= current {
        return None;
    }
    Some(match release.asset_for(package, cpu) {
        Some(asset) => Offer::Install {
            version: release.version,
            asset: asset.clone(),
        },
        None => Offer::Announce {
            version: release.version,
            page: release.page.clone(),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(text: &str) -> Version {
        text.parse().unwrap()
    }

    const ANSWER: &str = r#"{
        "tag_name": "v0.2.0",
        "html_url": "https://github.com/apitamr/kagi/releases/tag/v0.2.0",
        "body": "- **Something**, fixed.\n",
        "assets": [
            {"name": "kagi-0.2.0-x86_64.AppImage", "browser_download_url": "https://x/a", "digest": "sha256:AB12"},
            {"name": "kagi-0.2.0-x64.msi", "browser_download_url": "https://x/m", "digest": null},
            {"name": "kagi_0.2.0_amd64.deb", "browser_download_url": "https://x/d"},
            {"name": "kagi-bin-0.2.0-1-x86_64.pkg.tar.zst", "browser_download_url": "https://x/p", "digest": "sha256:cd34"},
            {"name": "kagi-0.2.0-aarch64.AppImage", "browser_download_url": "https://x/aa", "digest": "sha256:ef56"},
            {"name": "kagi_0.2.0_arm64.deb", "browser_download_url": "https://x/ad", "digest": "sha256:0178"},
            {"name": "kagi-0.2.0.dmg", "browser_download_url": "https://x/mac", "digest": "sha256:9abc"}
        ]
    }"#;

    #[test]
    fn versions_read_tags_and_order_by_number() {
        assert_eq!(v("v0.10.0").to_string(), "0.10.0");
        assert!(v("0.10.0") > v("0.9.9"));
        assert!(v("1.0.0") > v("0.99.99"));
        for bad in ["", "1", "1.2", "1.2.3.4", "1.2.3-rc1", "v", "a.b.c", "1..3"] {
            assert!(bad.parse::<Version>().is_err(), "{bad}");
        }
    }

    #[test]
    fn a_release_is_read_from_github_with_its_checksums() {
        let release = Release::from_github(ANSWER).unwrap();
        assert_eq!(release.version, v("0.2.0"));
        assert_eq!(release.notes, "- **Something**, fixed.", "trimmed");
        let appimage = release.asset_for(Package::AppImage, Cpu::X86_64).unwrap();
        assert_eq!(appimage.url, "https://x/a");
        assert_eq!(appimage.sha256, "ab12");
        assert_eq!(release.asset_for(Package::Msi, Cpu::X86_64), None);
        assert_eq!(release.asset_for(Package::Managed, Cpu::X86_64), None);
        assert_eq!(
            release.asset_for(Package::Deb, Cpu::X86_64),
            None,
            "no checksum either"
        );
        let arch = release.asset_for(Package::Pacman, Cpu::X86_64).unwrap();
        assert_eq!(
            (arch.url.as_str(), arch.sha256.as_str()),
            ("https://x/p", "cd34")
        );
        assert!(Release::from_github("{}").is_err());
        assert!(Release::from_github(r#"{"tag_name":"nightly","html_url":""}"#).is_err());
    }

    #[test]
    fn only_a_newer_release_is_offered_and_installed_only_when_checkable() {
        let release = Release::from_github(ANSWER).unwrap();
        assert_eq!(
            offer(v("0.2.0"), &release, Package::AppImage, Cpu::X86_64),
            None
        );
        assert_eq!(
            offer(v("0.3.0"), &release, Package::AppImage, Cpu::X86_64),
            None
        );
        assert!(matches!(
            offer(v("0.1.0"), &release, Package::AppImage, Cpu::X86_64),
            Some(Offer::Install { asset, .. }) if asset.url == "https://x/a"
        ));
        let announce = Offer::Announce {
            version: v("0.2.0"),
            page: release.page.clone(),
        };
        assert_eq!(
            offer(v("0.1.0"), &release, Package::Msi, Cpu::X86_64),
            Some(announce.clone())
        );
        assert_eq!(
            offer(v("0.1.0"), &release, Package::Managed, Cpu::X86_64),
            Some(announce)
        );
    }

    #[test]
    fn an_arm_machine_takes_the_arm_files_and_none_built_for_x86_only() {
        let release = Release::from_github(ANSWER).unwrap();
        let url = |package| {
            release
                .asset_for(package, Cpu::Aarch64)
                .map(|a| a.url.as_str())
        };
        assert_eq!(url(Package::AppImage), Some("https://x/aa"));
        assert_eq!(url(Package::Deb), Some("https://x/ad"));
        assert_eq!(url(Package::Pacman), None, "Arch's is x86-64 only");
        assert_eq!(url(Package::Msi), None);
        assert_eq!(url(Package::Flatpak), None, "not in this release");
        assert_eq!(url(Package::Dmg), Some("https://x/mac"));
        assert_eq!(release.asset_for(Package::Dmg, Cpu::X86_64), None);
    }
}
