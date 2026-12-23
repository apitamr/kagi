//! MongoDB's database tools, which Kagi can download: picks this machine's build from MongoDB's feed.

use serde::Deserialize;

use crate::{Cpu, Error, Result};

/// MongoDB's list of the tools' releases and their builds.
pub const MONGO_TOOLS_FEED: &str = "https://downloads.mongodb.org/tools/db/release.json";

/// Where every build is served from; a build named elsewhere is refused.
const DOWNLOAD_SITE: &str = "https://fastdl.mongodb.org/";

/**
 * MongoDB's public key for its tools' releases, from <https://pgp.mongodb.com/server-Tools.asc>,
 * fingerprint `D4E45C292A5C94962F0D10E13132835C1D925D5B`.
 */
const SIGNING_KEY: &str = include_str!("mongodb-tools.asc");

/// MongoDB's Apple developer team, which signs the macOS builds' programs.
pub const MONGO_APPLE_TEAM: &str = "4XWMY46275";

/// How a downloaded build is checked as MongoDB's own, beyond its checksum.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolSigning {
    /// A detached PGP signature at this address, by MongoDB's tools key: Linux's and Windows' builds.
    Pgp(String),
    /// The programs are code-signed by MongoDB's Apple developer team: macOS's builds.
    AppleTeam,
}

/// The programs taken from the archive.
pub const MONGO_TOOLS: [&str; 2] = ["mongodump", "mongorestore"];

/// Builds tried on a Linux whose own isn't in the feed, best first, as their C library is old enough.
const LINUX_FALLBACK: [&str; 2] = ["ubuntu2204", "ubuntu2004"];

/// Whether Kagi can download `program` itself.
#[must_use]
pub fn is_downloadable(program: &str) -> bool {
    MONGO_TOOLS.contains(&program)
}

/// The system the build is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolSystem {
    /// macOS.
    Mac,
    /// Windows.
    Windows,
    /// Linux, with its `/etc/os-release`'s text (empty where it has none).
    Linux(String),
}

/// A build of the tools to download.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolBuild {
    /// The tools' version (`100.20.1`).
    pub version: String,
    /// The archive's address, on MongoDB's download site.
    pub url: String,
    /// The archive's SHA-256, in lowercase hex.
    pub sha256: String,
    /// How it is checked as MongoDB's.
    pub signing: ToolSigning,
}

impl ToolBuild {
    /// The archive's file name, the last part of its address.
    #[must_use]
    pub fn file_name(&self) -> &str {
        self.url.rsplit('/').next().unwrap_or(&self.url)
    }

    /// Whether the archive is a gzipped tarball (Linux's), not a zip.
    #[must_use]
    pub fn is_tarball(&self) -> bool {
        let name = std::path::Path::new(self.file_name());
        name.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("tgz") || e.eq_ignore_ascii_case("gz"))
    }
}

#[derive(Deserialize)]
struct Feed {
    versions: Vec<FeedVersion>,
}

#[derive(Deserialize)]
struct FeedVersion {
    version: String,
    downloads: Vec<FeedDownload>,
}

#[derive(Deserialize)]
struct FeedDownload {
    name: String,
    arch: String,
    archive: FeedArchive,
}

#[derive(Deserialize)]
struct FeedArchive {
    url: String,
    sha256: String,
}

/**
 * The newest build in `feed` (MongoDB's JSON) for `system` on `cpu`.
 *
 * # Errors
 * [`Error::Update`] when the feed can't be read or has no build for this machine.
 */
pub fn pick_tool_build(feed: &str, system: &ToolSystem, cpu: Cpu) -> Result<ToolBuild> {
    let feed: Feed = serde_json::from_str(feed)
        .map_err(|error| Error::Update(format!("MongoDB's list of downloads: {error}")))?;
    let names = platform_names(system);
    let arches = arch_names(cpu);
    for version in &feed.versions {
        let builds: Vec<&FeedDownload> = version
            .downloads
            .iter()
            .filter(|d| arches.contains(&d.arch.as_str()))
            .filter(|d| d.archive.url.starts_with(DOWNLOAD_SITE))
            .filter(|d| d.archive.sha256.len() == 64)
            .collect();
        let found = names.iter().find_map(|wanted| {
            /*
             * An exact name first, else the newest of its family (`rhel9`
             * takes `rhel93`).
             */
            builds.iter().find(|d| d.name == wanted.name).or_else(|| {
                builds
                    .iter()
                    .filter(|d| wanted.family && d.name.starts_with(&wanted.name))
                    .max_by(|a, b| a.name.cmp(&b.name))
            })
        });
        if let Some(build) = found {
            let signing = match system {
                ToolSystem::Mac => ToolSigning::AppleTeam,
                ToolSystem::Windows | ToolSystem::Linux(_) => {
                    ToolSigning::Pgp(format!("{}.sig", build.archive.url))
                }
            };
            return Ok(ToolBuild {
                version: version.version.clone(),
                url: build.archive.url.clone(),
                sha256: build.archive.sha256.to_ascii_lowercase(),
                signing,
            });
        }
    }
    Err(Error::Update(
        "MongoDB publishes no database tools for this system: install them from its package \
         manager"
            .into(),
    ))
}

/**
 * Checks that `signature` (an armored detached PGP signature) is MongoDB's tools key's over `archive`.
 *
 * # Errors
 * [`Error::Update`] when the signature can't be read or isn't that key's over these bytes.
 */
pub fn verify_tool_signature(archive: &[u8], signature: &str) -> Result<()> {
    use pgp::composed::{Deserializable as _, DetachedSignature, SignedPublicKey};
    let refused = |why: &dyn std::fmt::Display| {
        Error::Update(format!(
            "The download isn't signed by MongoDB's tools key, so it wasn't used: {why}"
        ))
    };
    let (key, _) = SignedPublicKey::from_string(SIGNING_KEY).map_err(|e| refused(&e))?;
    let (signature, _) = DetachedSignature::from_string(signature).map_err(|e| refused(&e))?;
    signature.verify(&key, archive).map_err(|e| refused(&e))
}

/// The program an archive's entry at `path` is, where it is one of [`MONGO_TOOLS`] in its `bin` folder.
#[must_use]
pub fn tool_in_archive(path: &str) -> Option<&'static str> {
    let path = path.replace('\\', "/");
    let mut parts = path.rsplit('/');
    let file = parts.next()?;
    if parts.next()? != "bin" {
        return None;
    }
    let program = file.strip_suffix(".exe").unwrap_or(file);
    MONGO_TOOLS.into_iter().find(|tool| *tool == program)
}

struct Wanted {
    name: String,
    /// Whether a longer name starting with it will do (a minor release).
    family: bool,
}

fn exact(name: impl Into<String>) -> Wanted {
    Wanted {
        name: name.into(),
        family: false,
    }
}

fn platform_names(system: &ToolSystem) -> Vec<Wanted> {
    match system {
        ToolSystem::Mac => vec![exact("macos")],
        ToolSystem::Windows => vec![exact("windows")],
        ToolSystem::Linux(os_release) => {
            let mut names = linux_names(os_release);
            names.extend(LINUX_FALLBACK.map(exact));
            names
        }
    }
}

fn linux_names(os_release: &str) -> Vec<Wanted> {
    let field = |key: &str| {
        os_release.lines().find_map(|line| {
            let value = line.strip_prefix(key)?.strip_prefix('=')?;
            Some(value.trim().trim_matches(['"', '\'']).to_owned())
        })
    };
    let id = field("ID").unwrap_or_default();
    let like = field("ID_LIKE").unwrap_or_default();
    let version = field("VERSION_ID").unwrap_or_default();
    let major = version.split('.').next().unwrap_or_default().to_owned();
    let is = |name: &str| id == name || like.split_whitespace().any(|l| l == name);
    if version.is_empty() {
        return Vec::new();
    }
    if id == "ubuntu" {
        vec![exact(format!("ubuntu{}", version.replace('.', "")))]
    } else if id == "debian" {
        vec![exact(format!("debian{major}"))]
    } else if id == "amzn" {
        vec![exact(format!("amazon{version}"))]
    } else if is("rhel") || is("centos") || id == "ol" {
        vec![Wanted {
            name: format!("rhel{major}"),
            family: true,
        }]
    } else if is("suse") || id.starts_with("sles") || id.starts_with("opensuse") {
        vec![exact(format!("suse{major}"))]
    } else {
        Vec::new()
    }
}

/// The feed's names for `cpu`: it names 64-bit ARM both ways.
fn arch_names(cpu: Cpu) -> &'static [&'static str] {
    match cpu {
        Cpu::X86_64 => &["x86_64"],
        Cpu::Aarch64 => &["arm64", "aarch64"],
    }
}

#[cfg(test)]
mod tests;
