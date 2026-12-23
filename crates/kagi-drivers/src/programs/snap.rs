/*!
 * What Kagi's snap lacks until a permission is connected: the password manager
 * and the SSH keys are plugs the user connects once, until the Store connects
 * them itself.
 */

use std::process::Stdio;

/// The snap's interface for saved passwords (the Secret Service).
pub const PASSWORDS: &str = "password-manager-service";
/// The snap's interface for `~/.ssh` (keys, config, known hosts).
pub const SSH_KEYS: &str = "ssh-keys";

/**
 * How to connect `plug` when this copy is the snap and it isn't connected;
 * `None` anywhere else.
 */
pub fn missing_plug_hint(plug: &str) -> Option<String> {
    std::env::var_os("SNAP")?;
    (!is_connected(plug)).then(|| hint(plug))
}

/**
 * Of [`PASSWORDS`] and [`SSH_KEYS`], those off in this snap; none anywhere
 * else.
 */
pub fn missing_plugs() -> Vec<&'static str> {
    if std::env::var_os("SNAP").is_none() {
        return Vec::new();
    }
    [PASSWORDS, SSH_KEYS]
        .into_iter()
        .filter(|plug| !is_connected(plug))
        .collect()
}

/// The command that connects `plug`, for the user to run.
pub fn connect_command(plug: &str) -> String {
    format!("sudo snap connect kagi:{plug}")
}

fn is_connected(plug: &str) -> bool {
    crate::background_command("snapctl")
        .args(["is-connected", plug])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

fn hint(plug: &str) -> String {
    format!(
        "Kagi's snap needs this connected once: turn it on in Settings, Apps, Kagi, or run `{}` in a terminal, then try again.",
        connect_command(plug)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hint_names_the_command_and_only_the_snap_gets_one() {
        assert_eq!(
            hint(SSH_KEYS),
            "Kagi's snap needs this connected once: turn it on in Settings, Apps, Kagi, or run `sudo snap connect kagi:ssh-keys` in a terminal, then try again."
        );
        // Tests don't run as the snap.
        if std::env::var_os("SNAP").is_none() {
            assert_eq!(missing_plug_hint(PASSWORDS), None);
            assert_eq!(missing_plugs(), Vec::<&str>::new());
        }
    }
}
