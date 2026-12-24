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

/// Puts `staged` in `app`'s place and starts it with `open`; if either fails, `app` stays as it was.
pub fn replace(
    app: &Path,
    staged: &Path,
    open: impl FnOnce(&Path) -> io::Result<()>,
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
    if let Err(error) = open(app) {
        fs::rename(app, staged)?;
        fs::rename(&old, app)?;
        return Err(error);
    }
    // Another account's files may not be ours to delete; the update is in place all the same.
    remove(&old).ok();
    Ok(())
}

/// Starts `app` as a second copy, as this one is still quitting; an error if macOS refuses it.
pub fn open(app: &Path) -> io::Result<()> {
    let output = Command::new("/usr/bin/open").arg("-n").arg(app).output()?;
    if output.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&output.stderr);
    Err(io::Error::other(said.trim().to_owned()))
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
        assert_eq!(names(folder.path()), ["Kagi.app"]);

        assert!(
            replace(&current, &staged, |_| Ok(())).is_err(),
            "nothing staged"
        );
        assert_eq!(version(&current), "new", "left as it was");
        assert!(!replaceable(&folder.path().join("missing/Kagi.app")));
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
