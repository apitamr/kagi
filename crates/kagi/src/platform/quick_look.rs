//! Quick Look, macOS's previewer, for files Kagi can't draw.

use std::path::Path;

/// Whether this system has Quick Look.
pub const AVAILABLE: bool = cfg!(target_os = "macos");

/// Shows `path` in Quick Look; `false` where there is none or it didn't start.
pub fn show(path: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        use std::process::{Command, Stdio};
        let started = Command::new("/usr/bin/qlmanage")
            .arg("-p")
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        match started {
            Ok(mut preview) => {
                // Waited for off the UI thread, so it leaves no zombie.
                std::thread::spawn(move || preview.wait());
                true
            }
            Err(_) => false,
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        false
    }
}
