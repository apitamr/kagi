//! The macOS app replacing itself with the one in a downloaded disk image.

use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};

use kagi_core::{Error, Result};

/**
 * The app bundle `exe` runs from, if it can be replaced: one in an Applications folder. Not one
 * opened from the disk image, moved aside by Gatekeeper, or built by hand.
 */
pub fn bundle(exe: &Path, home: Option<&Path>) -> Option<PathBuf> {
    let app = exe.ancestors().nth(3)?;
    let folder = app.parent()?;
    let installed = folder == Path::new("/Applications")
        || home.is_some_and(|home| folder == home.join("Applications"));
    let is_app = app.extension().is_some_and(|extension| extension == "app");
    (installed && is_app).then(|| app.to_path_buf())
}

/// Whether this user may put another app in `app`'s place, found by trying.
pub fn replaceable(app: &Path) -> bool {
    let probe = beside(app, "probe");
    fs::create_dir(&probe)
        .and_then(|()| fs::remove_dir(&probe))
        .is_ok()
}

/// A hidden path in `app`'s folder that no other running copy uses.
fn beside(app: &Path, what: &str) -> PathBuf {
    app.with_file_name(format!(".Kagi-{what}-{}.app", std::process::id()))
}

/// A disk image attached at a folder of its own, let go of when dropped.
struct Attached(PathBuf);

impl Attached {
    fn new(image: &Path) -> Result<Self> {
        let at = std::env::temp_dir().join(format!("kagi-update-{}", std::process::id()));
        fs::create_dir_all(&at).map_err(|error| failed(&error))?;
        let attached = Self(at);
        run(Command::new("/usr/bin/hdiutil")
            .args(["attach", "-quiet", "-nobrowse", "-readonly", "-mountpoint"])
            .arg(&attached.0)
            .arg(image))?;
        Ok(attached)
    }
}

impl Drop for Attached {
    fn drop(&mut self) {
        run(Command::new("/usr/bin/hdiutil")
            .args(["detach", "-quiet", "-force"])
            .arg(&self.0))
        .ok();
        // Only ever an empty folder: a disk still attached here keeps its files.
        fs::remove_dir(&self.0).ok();
    }
}

/**
 * Copies the new app out of `image` to beside `app`, and returns where. The running one is left
 * alone until [`replace`]: macOS checks its signature on the disk while it runs, before it hands
 * over a password.
 */
pub fn stage(image: &Path, app: &Path) -> Result<PathBuf> {
    let staged = app.with_file_name(".Kagi-update.app");
    // Named so only once whole: an earlier update's Restart may still be pressed meanwhile.
    let part = beside(app, "part");
    let copied = copy_out(image, &part).and_then(|()| {
        remove(&staged)
            .and_then(|()| fs::rename(&part, &staged))
            .map_err(|error| failed(&error))
    });
    if copied.is_err() {
        remove(&part).ok();
    }
    copied.map(|()| staged)
}

fn copy_out(image: &Path, to: &Path) -> Result<()> {
    remove(to).map_err(|error| failed(&error))?;
    let attached = Attached::new(image)?;
    run(Command::new("/usr/bin/ditto")
        .arg(attached.0.join("Kagi.app"))
        .arg(to))?;
    // macOS won't run an app whose signature is broken.
    run(Command::new("/usr/bin/codesign")
        .args(["--verify", "--deep"])
        .arg(to))
}

/**
 * Puts `staged` in `app`'s place, then has `restart` see to the rest, given where the old one is
 * now; if either fails, `app` stays as it was.
 */
pub fn replace(
    app: &Path,
    staged: &Path,
    restart: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    if !staged.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "the downloaded app is gone",
        ));
    }
    let old = beside(app, "old");
    fs::rename(app, &old)?;
    if let Err(error) = fs::rename(staged, app) {
        fs::rename(&old, app)?;
        return Err(error);
    }
    if let Err(error) = restart(&old) {
        fs::rename(app, staged)?;
        fs::rename(&old, app)?;
        return Err(error);
    }
    Ok(())
}

/**
 * Waits for the process `$0` to quit, then opens the app `$1`: opened sooner, it gets a second
 * icon in the Dock. The old one at `$3` is deleted, or put back and opened if macOS refuses the
 * new one, which goes back to `$2`. Opening is tried twice, as macOS may still be letting go of
 * the one that quit, and with `-n`, or another copy still running would come to the front instead.
 */
const RESTART: &str = r#"
while kill -0 "$0" 2>/dev/null; do sleep 0.1; done
if open -n "$1" || { sleep 1; open -n "$1"; }; then
    rm -rf "$3"
elif mv "$1" "$2" && mv "$3" "$1"; then
    open -n "$1"
    osascript -e 'display alert "Kagi couldn’t be updated" message "macOS didn’t open the new version, so the one you had is back. You can install the new one from the release page."'
fi
"#;

/// Starts the new `app` once this one has quit, from a shell that outlives it.
pub fn restart(app: &Path, staged: &Path, old: &Path) -> io::Result<()> {
    restarter(std::process::id(), app, staged, old)
        .spawn()
        .map(drop)
}

fn restarter(quitting: u32, app: &Path, staged: &Path, old: &Path) -> Command {
    let mut shell = Command::new("/bin/sh");
    shell
        .args(["-c", RESTART, &quitting.to_string()])
        .args([app, staged, old]);
    // macOS may end what is left of an app's process group when it quits.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut shell, 0);
    shell
}

fn remove(app: &Path) -> io::Result<()> {
    match fs::remove_dir_all(app) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

fn run(command: &mut Command) -> Result<()> {
    let output = command.output().map_err(|error| failed(&error))?;
    if output.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&output.stderr);
    Err(failed(&said.trim()))
}

fn failed(why: &dyn std::fmt::Display) -> Error {
    Error::Update(format!(
        "The update can't be installed: {why}. Install it from the release page."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(at: &Path, says: &str) {
        fs::create_dir_all(at.join("Contents")).unwrap();
        fs::write(at.join("Contents/version"), says).unwrap();
    }

    fn version(app: &Path) -> String {
        fs::read_to_string(app.join("Contents/version")).unwrap()
    }

    #[test]
    fn only_an_installed_app_is_replaced() {
        let home = Path::new("/Users/me");
        let of = |app: &str| bundle(&Path::new(app).join("Contents/MacOS/kagi"), Some(home));
        for installed in ["/Applications/Kagi.app", "/Users/me/Applications/Kagi.app"] {
            assert_eq!(of(installed).as_deref(), Some(Path::new(installed)));
        }
        for other in [
            "/Volumes/Kagi 0.2.0/Kagi.app",
            "/private/var/folders/x/AppTranslocation/y/d/Kagi.app",
            "/Users/me/kagi/target/release/bundle/Kagi.app",
        ] {
            assert_eq!(of(other), None, "{other}");
        }
        assert_eq!(bundle(Path::new("/Applications/kagi"), Some(home)), None);
        assert_eq!(bundle(Path::new("kagi"), None), None);
    }

    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn the_new_app_takes_the_old_ones_place_unless_it_cant_start() {
        let folder = tempfile::tempdir().unwrap();
        let current = folder.path().join("Kagi.app");
        let staged = folder.path().join(".Kagi-update.app");
        app(&current, "old");
        app(&staged, "new");
        assert!(replaceable(&current));

        let refused = replace(&current, &staged, |_| Err(io::Error::other("refused")));
        assert!(refused.is_err());
        assert_eq!(version(&current), "old", "put back");
        assert_eq!(names(folder.path()), [".Kagi-update.app", "Kagi.app"]);

        replace(&current, &staged, |_| Ok(())).unwrap();
        assert_eq!(version(&current), "new");
        let old = beside(&current, "old");
        assert_eq!(version(&old), "old", "kept until the new one has opened");

        assert!(
            replace(&current, &staged, |_| Ok(())).is_err(),
            "nothing staged"
        );
        assert_eq!(version(&current), "new", "left as it was");
        assert!(!replaceable(&folder.path().join("missing/Kagi.app")));
    }

    /// Restarts into a new app with a stand-in for `open`; returns what it opened, and the folder.
    #[cfg(target_os = "macos")]
    fn restarted(open: &str) -> (String, tempfile::TempDir) {
        use std::os::unix::fs::PermissionsExt as _;
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        app(&at("Kagi.app"), "new");
        app(&at("old.app"), "old");
        fs::create_dir(at("bin")).unwrap();
        let stub = |name: &str, script: &str| {
            let path = at("bin").join(name);
            fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        };
        stub("osascript", r#"echo ,told >> "$LOG""#);
        stub(
            "open",
            &format!(
                r#"kill -0 $QUITTING && echo early >> "$LOG"
                shift # -n
                cat "$1/Contents/version" >> "$LOG"
                {open}"#
            ),
        );

        let mut quitting = Command::new("/bin/sleep").arg("0.2").spawn().unwrap();
        let mut shell = restarter(
            quitting.id(),
            &at("Kagi.app"),
            &at("staged.app"),
            &at("old.app"),
        )
        .env("PATH", format!("{}:/usr/bin:/bin", at("bin").display()))
        .env("QUITTING", quitting.id().to_string())
        .env("LOG", at("log"))
        .spawn()
        .unwrap();
        quitting.wait().unwrap();
        shell.wait().unwrap();
        (fs::read_to_string(at("log")).unwrap(), folder)
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_new_app_opens_once_the_old_one_has_quit() {
        let (opened, folder) = restarted("exit 0");
        assert_eq!(opened, "new");
        assert_eq!(names(folder.path()), ["Kagi.app", "bin", "log"]);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_old_app_is_back_if_the_new_one_is_refused() {
        let (opened, folder) = restarted("grep -q old \"$1/Contents/version\"");
        assert_eq!(opened, "newnewold,told\n");
        assert_eq!(version(&folder.path().join("Kagi.app")), "old");
        assert_eq!(version(&folder.path().join("staged.app")), "new");
        assert!(!folder.path().join("old.app").exists());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_app_is_copied_out_of_the_disk_image_if_its_signature_holds() {
        let folder = tempfile::tempdir().unwrap();
        let source = folder.path().join("source");
        let new = source.join("Kagi.app");
        app(&new, "new");
        fs::create_dir_all(new.join("Contents/MacOS")).unwrap();
        fs::copy("/usr/bin/true", new.join("Contents/MacOS/kagi")).unwrap();
        fs::write(
            new.join("Contents/Info.plist"),
            "<plist version=\"1.0\"><dict><key>CFBundleExecutable</key><string>kagi</string>\
             <key>CFBundleIdentifier</key><string>dev.kagi.test</string></dict></plist>",
        )
        .unwrap();
        fs::create_dir(new.join("Contents/Resources")).unwrap();
        fs::rename(
            new.join("Contents/version"),
            new.join("Contents/Resources/version"),
        )
        .unwrap();
        run(Command::new("/usr/bin/codesign")
            .args(["--force", "--sign", "-"])
            .arg(&new))
        .unwrap();
        let pack = |image: &Path| {
            run(Command::new("/usr/bin/hdiutil")
                .args(["create", "-quiet", "-srcfolder"])
                .arg(&source)
                .arg(image))
            .unwrap();
        };
        let apps = folder.path().join("apps");
        let current = apps.join("Kagi.app");
        app(&current, "old");
        app(&apps.join(".Kagi-update.app"), "never restarted into");

        let image = folder.path().join("good.dmg");
        pack(&image);
        let staged = stage(&image, &current).unwrap();
        let copied = fs::read_to_string(staged.join("Contents/Resources/version")).unwrap();
        assert_eq!((copied, version(&current)), ("new".into(), "old".into()));

        fs::write(new.join("Contents/Resources/version"), "changed").unwrap();
        let image = folder.path().join("broken.dmg");
        pack(&image);
        assert!(stage(&image, &current).is_err());
        assert_eq!(
            names(&apps),
            [".Kagi-update.app", "Kagi.app"],
            "nothing half copied is left, and the whole one before it is"
        );
    }
}
