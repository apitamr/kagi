//! A Flatpak updating itself through the Flatpak portal, without leaving the sandbox.

use kagi_core::{Error, Result};

const NOT_FROM_THE_REPOSITORY: &str = "Flatpak found no newer Kagi where this copy came from. \
    If the release is minutes old, try again shortly. A copy installed from an old .flatpak \
    file may not update itself: install the newest .flatpak once, and it does after that.";

/// Installs the newest version where this app came from, waiting until Flatpak is done.
#[cfg(target_os = "linux")]
pub fn update() -> Result<()> {
    use ashpd::flatpak::{
        CreateUpdateMonitorOptions, Flatpak,
        update_monitor::{UpdateOptions, UpdateStatus},
    };
    use futures::StreamExt as _;

    let failed = |error: ashpd::Error| Error::Update(format!("Flatpak can't update Kagi: {error}"));
    futures::executor::block_on(async {
        let portal = Flatpak::new().await.map_err(failed)?;
        let monitor = portal
            .create_update_monitor(CreateUpdateMonitorOptions::default())
            .await
            .map_err(failed)?;
        let mut progress = monitor.receive_progress().await.map_err(failed)?;
        monitor
            .update(None, UpdateOptions::default())
            .await
            .map_err(failed)?;
        let outcome = loop {
            let Some(step) = progress.next().await else {
                break Err(Error::Update(
                    "Flatpak stopped answering before the update was done.".into(),
                ));
            };
            match step.status() {
                Some(UpdateStatus::Done) => break Ok(()),
                Some(UpdateStatus::Empty) => {
                    break Err(Error::Update(NOT_FROM_THE_REPOSITORY.into()));
                }
                Some(UpdateStatus::Failed) => {
                    break Err(Error::Update(format!(
                        "Flatpak couldn't install the update: {}",
                        step.error_message().unwrap_or("it failed")
                    )));
                }
                Some(UpdateStatus::Running) | None => {}
            }
        };
        // Best effort: the outcome is what matters.
        monitor.close().await.ok();
        outcome
    })
}

/// Off Linux there is no Flatpak.
#[cfg(not(target_os = "linux"))]
pub fn update() -> Result<()> {
    Err(Error::Update(NOT_FROM_THE_REPOSITORY.into()))
}

/// Starts the version just installed: the running one keeps the old files until it quits.
pub fn restart() -> std::io::Result<()> {
    std::process::Command::new("flatpak-spawn")
        .args(["--latest-version", "kagi"])
        .spawn()
        .map(drop)
}
