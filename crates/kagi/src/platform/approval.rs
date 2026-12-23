/*!
 * Checking it's the user (Touch ID, the Mac's password, Windows Hello) before a change runs
 * under `SafeMode::Approve`. Tests set an [`Approver`], so they never show the system's prompt.
 */

use std::rc::Rc;

use gpui::{App, Global, SharedString, Task};

/// Why a change wasn't approved, as the toast says it.
pub type Refusal = SharedString;

/// What approves in place of the system, set by tests.
#[derive(Clone)]
pub struct Approver(pub Rc<dyn Fn() -> Result<(), Refusal>>);

impl Global for Approver {}

/// Asks the system (or the [`Approver`] set) to check it's the user.
pub fn approve(cx: &mut App) -> Task<Result<(), Refusal>> {
    if let Some(approver) = cx.try_global::<Approver>() {
        return Task::ready((approver.0)());
    }
    system(cx)
}

/**
 * How long the question's sheet takes to close: a prompt asked for while
 * it does is cancelled by the system or opens behind it.
 */
#[cfg(any(target_os = "macos", windows))]
const SHEET_CLOSES: std::time::Duration = std::time::Duration::from_millis(400);

#[cfg(any(target_os = "macos", windows))]
fn system(cx: &mut App) -> Task<Result<(), Refusal>> {
    let sheet_closed = cx.background_executor().timer(SHEET_CLOSES);
    cx.background_executor().spawn(async move {
        sheet_closed.await;
        prompt().await
    })
}

#[cfg(any(target_os = "macos", windows))]
async fn prompt() -> Result<(), Refusal> {
    use std::sync::Mutex;

    use futures::channel::oneshot;
    use robius_authentication::{
        AndroidText, BiometricStrength, Context, Error, PolicyBuilder, Text, WindowsText,
    };

    let refusal = |error: Error| -> Refusal {
        match error {
            Error::UserCanceled | Error::AppCanceled | Error::SystemCanceled => {
                "The check was cancelled.".into()
            }
            Error::Authentication => "It couldn't be confirmed it's you.".into(),
            Error::Exhausted => "Too many tries: unlock it in the system first.".into(),
            Error::Unavailable => "This system can't check it's you.".into(),
            other => format!("The check failed ({other:?}).").into(),
        }
    };
    let policy = PolicyBuilder::new()
        .biometrics(Some(BiometricStrength::Strong))
        .password(true)
        .companion(true)
        .build()
        .ok_or_else(|| refusal(Error::Unavailable))?;
    let text = Text {
        android: AndroidText {
            title: "Kagi",
            subtitle: None,
            description: None,
        },
        // macOS words it "Kagi is trying to approve a change…".
        apple: "approve a change to the database",
        windows: WindowsText::new_truncated("Kagi", "Approve a change to the database"),
    };
    /*
     * The callback may be called from another thread, and only once is
     * heard.
     */
    let (sender, answer) = oneshot::channel();
    let sender = Mutex::new(Some(sender));
    Context::new(())
        .authenticate(text, &policy, move |result| {
            if let Some(sender) = sender.lock().ok().and_then(|mut s| s.take()) {
                sender.send(result).ok();
            }
        })
        .map_err(refusal)?;
    match answer.await {
        Ok(result) => result.map_err(refusal),
        Err(_) => Err("The check never answered.".into()),
    }
}

/**
 * Where the system can't check (`kagi_core::SYSTEM_APPROVAL`), approving
 * modes only ask, so this isn't reached.
 */
#[cfg(not(any(target_os = "macos", windows)))]
fn system(_: &mut App) -> Task<Result<(), Refusal>> {
    Task::ready(Ok(()))
}
