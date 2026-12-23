use super::*;

const FEED: &str = r#"{"versions": [
  {"version": "100.20.1", "downloads": [
    {"name": "macos", "arch": "arm64", "archive": {"url": "https://fastdl.mongodb.org/tools/db/mongodb-database-tools-macos-arm64-100.20.1.zip", "sha256": "2D49B4BD58470000000000000000000000000000000000000000000000000000"}},
    {"name": "macos", "arch": "x86_64", "archive": {"url": "https://fastdl.mongodb.org/tools/db/mongodb-database-tools-macos-x86_64-100.20.1.zip", "sha256": "de677258cb2d0000000000000000000000000000000000000000000000000000"}},
    {"name": "ubuntu2404", "arch": "arm64", "archive": {"url": "https://fastdl.mongodb.org/tools/db/mongodb-database-tools-ubuntu2404-arm64-100.20.1.tgz", "sha256": "7644e12e351b0000000000000000000000000000000000000000000000000000"}},
    {"name": "ubuntu2204", "arch": "x86_64", "archive": {"url": "https://fastdl.mongodb.org/tools/db/mongodb-database-tools-ubuntu2204-x86_64-100.20.1.tgz", "sha256": "1111111111110000000000000000000000000000000000000000000000000000"}},
    {"name": "rhel88", "arch": "x86_64", "archive": {"url": "https://fastdl.mongodb.org/tools/db/rhel88.tgz", "sha256": "8888888888880000000000000000000000000000000000000000000000000000"}},
    {"name": "rhel93", "arch": "aarch64", "archive": {"url": "https://fastdl.mongodb.org/tools/db/rhel93.tgz", "sha256": "9393939393930000000000000000000000000000000000000000000000000000"}},
    {"name": "debian12", "arch": "x86_64", "archive": {"url": "https://elsewhere.example/debian12.tgz", "sha256": "1212121212120000000000000000000000000000000000000000000000000000"}}
  ]},
  {"version": "100.19.0", "downloads": [
    {"name": "windows", "arch": "x86_64", "archive": {"url": "https://fastdl.mongodb.org/tools/db/mongodb-database-tools-windows-x86_64-100.19.0.zip", "sha256": "5a1a8aa2c87c0000000000000000000000000000000000000000000000000000"}}
  ]}
]}"#;

fn linux(os_release: &str) -> ToolSystem {
    ToolSystem::Linux(os_release.into())
}

#[test]
fn a_mac_gets_its_processors_build() {
    let build = pick_tool_build(FEED, &ToolSystem::Mac, Cpu::Aarch64).unwrap();
    assert_eq!(build.version, "100.20.1");
    assert_eq!(
        build.file_name(),
        "mongodb-database-tools-macos-arm64-100.20.1.zip"
    );
    assert!(build.sha256.starts_with("2d49b4bd5847"), "lowercased");
    assert!(!build.is_tarball());
    let intel = pick_tool_build(FEED, &ToolSystem::Mac, Cpu::X86_64).unwrap();
    assert!(intel.url.contains("x86_64"));
}

#[test]
fn an_older_version_serves_a_platform_the_newest_lacks() {
    let build = pick_tool_build(FEED, &ToolSystem::Windows, Cpu::X86_64).unwrap();
    assert_eq!(build.version, "100.19.0");
    assert!(pick_tool_build(FEED, &ToolSystem::Windows, Cpu::Aarch64).is_err());
}

#[test]
fn linux_picks_by_its_os_release() {
    let ubuntu = "NAME=\"Ubuntu\"\nID=ubuntu\nID_LIKE=debian\nVERSION_ID=\"24.04\"\n";
    let build = pick_tool_build(FEED, &linux(ubuntu), Cpu::Aarch64).unwrap();
    assert!(build.url.contains("ubuntu2404-arm64"));
    assert!(build.is_tarball());

    let rocky = "ID=\"rocky\"\nID_LIKE=\"rhel centos fedora\"\nVERSION_ID=\"9.4\"\n";
    let build = pick_tool_build(FEED, &linux(rocky), Cpu::Aarch64).unwrap();
    assert!(
        build.url.ends_with("rhel93.tgz"),
        "a minor release of its family"
    );
    let alma8 = "ID=almalinux\nID_LIKE=\"rhel centos fedora\"\nVERSION_ID=8.10\n";
    let build = pick_tool_build(FEED, &linux(alma8), Cpu::X86_64).unwrap();
    assert!(build.url.ends_with("rhel88.tgz"));
}

#[test]
fn an_unknown_linux_falls_back_to_an_old_ubuntu() {
    let arch = "NAME=\"Arch Linux\"\nID=arch\n";
    let build = pick_tool_build(FEED, &linux(arch), Cpu::X86_64).unwrap();
    assert!(build.url.contains("ubuntu2204-x86_64"));
    let build = pick_tool_build(FEED, &linux(""), Cpu::X86_64).unwrap();
    assert!(build.url.contains("ubuntu2204"));
}

#[test]
fn builds_served_elsewhere_are_refused() {
    let debian = "ID=debian\nVERSION_ID=\"12\"\n";
    let build = pick_tool_build(FEED, &linux(debian), Cpu::X86_64).unwrap();
    assert!(
        build.url.contains("ubuntu2204"),
        "not elsewhere.example: {}",
        build.url
    );
}

#[test]
fn a_feed_that_isnt_one_says_so() {
    assert!(matches!(
        pick_tool_build("<html>", &ToolSystem::Mac, Cpu::X86_64),
        Err(Error::Update(_))
    ));
    assert!(pick_tool_build(r#"{"versions": []}"#, &ToolSystem::Mac, Cpu::X86_64).is_err());
}

#[test]
fn only_the_tools_in_bin_are_taken() {
    let top = "mongodb-database-tools-macos-arm64-100.20.1";
    assert_eq!(
        tool_in_archive(&format!("{top}/bin/mongodump")),
        Some("mongodump")
    );
    assert_eq!(
        tool_in_archive(&format!("{top}\\bin\\mongorestore.exe")),
        Some("mongorestore")
    );
    assert_eq!(tool_in_archive(&format!("{top}/bin/bsondump")), None);
    assert_eq!(tool_in_archive(&format!("{top}/mongodump")), None);
    assert_eq!(tool_in_archive(&format!("{top}/bin/")), None);
    assert_eq!(tool_in_archive("mongodump"), None);
    assert!(is_downloadable("mongodump"));
    assert!(!is_downloadable("pg_dump"));
}

#[test]
fn macs_are_checked_by_code_signing_and_the_rest_by_pgp() {
    let mac = pick_tool_build(FEED, &ToolSystem::Mac, Cpu::Aarch64).unwrap();
    assert_eq!(mac.signing, ToolSigning::AppleTeam);
    let ubuntu =
        pick_tool_build(FEED, &linux("ID=ubuntu\nVERSION_ID=24.04\n"), Cpu::Aarch64).unwrap();
    assert_eq!(
        ubuntu.signing,
        ToolSigning::Pgp(format!("{}.sig", ubuntu.url))
    );
}

#[test]
fn a_signature_not_by_mongodbs_key_is_refused() {
    let refused = verify_tool_signature(b"anything", "not a signature").unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("isn't signed by MongoDB's tools key")
    );
    /*
     * MongoDB's own signature over its 100.20.1 Ubuntu 24.04 archive: a
     * real signature, over other bytes than these.
     */
    let real = include_str!("ubuntu2404-100.20.1.sig");
    assert!(verify_tool_signature(b"other bytes", real).is_err());
}
