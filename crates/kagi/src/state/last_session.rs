//! The connections open when the app last quit and the recently opened ones, as a GPUI global.

use std::{
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use gpui::{App, Global};
use kagi_core::{ConnectionId, Error, LastSession, RecentConnection, Result, Version};

use crate::{dev::demo, platform::storage};

struct Kept {
    session: LastSession,
    /**
     * `None` when nothing must be written: demo mode, or a session file
     * that could not be read (so it is never overwritten).
     */
    path: Option<PathBuf>,
}

impl Global for Kept {}

/// Loads the last session into the global; returns it and why it could not be read, if so.
pub fn init(cx: &mut App) -> (LastSession, Option<Error>) {
    let (session, path, error) = if demo::enabled() {
        (LastSession::default(), None, None)
    } else {
        match storage::session_path().and_then(|path| Ok((LastSession::load(&path)?, path))) {
            Ok((session, path)) => (session, Some(path), None),
            Err(error) => (LastSession::default(), None, Some(error)),
        }
    };
    cx.set_global(Kept {
        session: session.clone(),
        path,
    });
    (session, error)
}

/// Installs `session` without a file, so nothing is read or written.
#[cfg(any(test, feature = "snapshot"))]
pub fn init_in_memory(session: LastSession, cx: &mut App) {
    cx.set_global(Kept {
        session,
        path: None,
    });
}

/// Keeps `connections` as the ones open now, unless they already are.
pub fn record(connections: Vec<ConnectionId>, cx: &mut App) -> Result<()> {
    let Some(kept) = cx.try_global::<Kept>() else {
        return Ok(());
    };
    if kept.session.connections == connections {
        return Ok(());
    }
    let session = LastSession {
        connections,
        ..kept.session.clone()
    };
    write(session, cx)
}

/// Notes that connection `id` was opened now, so it heads the recent ones.
pub fn opened(id: &ConnectionId, cx: &mut App) -> Result<()> {
    let Some(kept) = cx.try_global::<Kept>() else {
        return Ok(());
    };
    let mut session = kept.session.clone();
    session.opened(id, now());
    write(session, cx)
}

/**
 * [`LastSession::runs`], written. An update that couldn't be kept isn't returned either, as every
 * start would tell of it again.
 */
pub fn updated_from(version: Version, cx: &mut App) -> Option<Version> {
    let mut session = cx.try_global::<Kept>()?.session.clone();
    if session.ran == Some(version) {
        return None;
    }
    let before = session.runs(version);
    write(session, cx).ok()?;
    before
}

/// The connections opened lately, the latest first.
pub fn recent(cx: &App) -> Vec<RecentConnection> {
    cx.try_global::<Kept>()
        .map_or_default(|kept| kept.session.recent.clone())
}

/// Seconds since the Unix epoch; 0 on a clock set before it.
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// Kept only once written, so a failed write is tried again next time.
fn write(session: LastSession, cx: &mut App) -> Result<()> {
    if let Some(path) = cx.try_global::<Kept>().and_then(|kept| kept.path.clone()) {
        session.save(&path)?;
    }
    if cx.has_global::<Kept>() {
        cx.global_mut::<Kept>().session = session;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;

    use super::*;

    #[gpui::test]
    fn an_update_is_kept_and_one_that_cant_be_is_not_told(cx: &mut TestAppContext) {
        let version = |text: &str| text.parse::<Version>().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.toml");
        let start = |text: &str, path: PathBuf, cx: &mut TestAppContext| {
            cx.update(|cx| {
                let session = LastSession {
                    ran: Some(version("1.0.0")),
                    ..LastSession::default()
                };
                cx.set_global(Kept {
                    session,
                    path: Some(path),
                });
                updated_from(version(text), cx)
            })
        };
        assert_eq!(start("1.2.0", path.clone(), cx), Some(version("1.0.0")));
        assert_eq!(
            LastSession::load(&path).unwrap().ran,
            Some(version("1.2.0"))
        );
        // A file stands where its folder should be.
        assert_eq!(start("1.2.0", path.join("session.toml"), cx), None);
    }
}
