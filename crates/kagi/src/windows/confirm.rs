//! Questions asked before going on, in the system's own alert.

use gpui::{App, PromptButton, PromptLevel, Window};

const SQL_LINES: usize = 20;

/// Asks `title` with `action` and Cancel; `then` runs only when `action` is chosen.
pub fn confirm(
    level: PromptLevel,
    title: &str,
    detail: &str,
    action: &str,
    then: impl FnOnce(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    choose(
        level,
        title,
        detail,
        &[action],
        move |_, window, cx| then(window, cx),
        window,
        cx,
    );
}

/// Asks `title` with `actions` and Cancel; `then` gets the index of the one chosen.
pub fn choose(
    level: PromptLevel,
    title: &str,
    detail: &str,
    actions: &[&str],
    then: impl FnOnce(usize, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let mut buttons: Vec<PromptButton> = actions
        .iter()
        .map(|action| PromptButton::new((*action).to_owned()))
        .collect();
    buttons.push(PromptButton::cancel("Cancel"));
    let detail = Some(detail).filter(|detail| !detail.is_empty());
    let answer = window.prompt(level, title, detail, &buttons, cx);
    let count = actions.len();
    window
        .spawn(cx, async move |cx| {
            if let Ok(ix) = answer.await
                && ix < count
            {
                cx.update(|window, cx| then(ix, window, cx)).ok();
            }
        })
        .detach();
}

/// `detail`, then `statements` a line each, cut after [`SQL_LINES`] lines.
pub fn with_statements(detail: &str, statements: &[String]) -> String {
    let lines: Vec<String> = statements
        .iter()
        .flat_map(|statement| {
            let text = format!("{};", statement.trim_end_matches(';'));
            text.lines().map(str::to_owned).collect::<Vec<_>>()
        })
        .collect();
    let mut shown: Vec<String> = lines.iter().take(SQL_LINES).cloned().collect();
    if lines.len() > SQL_LINES {
        shown.push(format!("\u{2026} {} more lines", lines.len() - SQL_LINES));
    }
    [detail.to_owned(), shown.join("\n")]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statements_follow_the_detail_cut_after_their_limit() {
        assert_eq!(
            with_statements("Gone for good.", &["DROP TABLE t".into()]),
            "Gone for good.\n\nDROP TABLE t;"
        );
        assert_eq!(with_statements("", &["SELECT 1;".into()]), "SELECT 1;");
        assert_eq!(with_statements("Only words.", &[]), "Only words.");
        let many: Vec<String> = (0..25).map(|n| format!("DELETE FROM t{n}")).collect();
        let text = with_statements("", &many);
        assert_eq!(text.lines().count(), SQL_LINES + 1);
        assert!(text.ends_with("\u{2026} 5 more lines"), "{text}");
    }
}
