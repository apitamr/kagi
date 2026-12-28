/*!
 * The macOS menu bar. Each item dispatches a command the keyboard can run, so it shows that
 * command's keys and is greyed out where nothing in focus handles it.
 */

use gpui::{App, Menu, MenuItem, OsAction, SystemMenuType, actions};
use ui::edit;

use super::Quit;
use crate::views::{settings, shell, workspace};
use crate::{state::keymap::Shortcut, windows::window_options};

actions!(
    kagi,
    [
        /// Hides Kagi's windows.
        Hide,
        /// Hides the other apps' windows.
        HideOthers,
        /// Shows every app's windows again.
        ShowAll,
        /// Minimizes the front window.
        Minimize,
        /// Zooms the front window.
        Zoom,
        /// Opens the release notes.
        ReleaseNotes,
        /// Opens a new issue on the public repository.
        ReportIssue,
        /// Opens Kagi's GitHub Sponsors page.
        Sponsor
    ]
);

const RELEASES_URL: &str = "https://github.com/apitamr/kagi/releases";
const NEW_ISSUE_URL: &str = "https://github.com/apitamr/kagi/issues/new";
const SPONSOR_URL: &str = "https://github.com/sponsors/apitamr";

/// The macOS window commands that have keys; none elsewhere, where there is no menu bar.
pub(super) fn shortcuts() -> Vec<Shortcut> {
    if !cfg!(target_os = "macos") {
        return Vec::new();
    }
    vec![
        Shortcut::new("hide", "Hide Kagi", "App", "secondary-h", None, || {
            Box::new(Hide)
        }),
        Shortcut::new(
            "hide-others",
            "Hide the other apps",
            "App",
            "secondary-alt-h",
            None,
            || Box::new(HideOthers),
        ),
        Shortcut::new(
            "minimize",
            "Minimize the window",
            "App",
            "secondary-m",
            None,
            || Box::new(Minimize),
        ),
    ]
}

/// Handles the bar's own commands and sets it.
pub(super) fn init(cx: &mut App) {
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &Minimize, cx| {
        on_front_window(cx, |window| window.minimize_window());
    });
    cx.on_action(|_: &Zoom, cx| on_front_window(cx, |window| window.zoom_window()));
    cx.on_action(|_: &ReleaseNotes, cx| cx.open_url(RELEASES_URL));
    cx.on_action(|_: &ReportIssue, cx| cx.open_url(NEW_ISSUE_URL));
    cx.on_action(|_: &Sponsor, cx| cx.open_url(SPONSOR_URL));
    cx.set_menus(menus());
}

fn on_front_window(cx: &mut App, act: impl FnOnce(&mut gpui::Window)) {
    if let Some(window) = window_options::front(cx) {
        window.update(cx, |_, window, _| act(window)).ok();
    }
}

fn menus() -> Vec<Menu> {
    vec![
        Menu::new("Kagi").items([
            MenuItem::action("About Kagi", settings::OpenAbout),
            MenuItem::separator(),
            MenuItem::action("Settings\u{2026}", settings::OpenSettings),
            MenuItem::action(
                "Check for Updates\u{2026}",
                crate::platform::updater::CheckForUpdates,
            ),
            MenuItem::separator(),
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action("Hide Kagi", Hide),
            MenuItem::action("Hide Others", HideOthers),
            MenuItem::action("Show All", ShowAll),
            MenuItem::separator(),
            MenuItem::action("Quit Kagi", Quit),
        ]),
        Menu::new("File").items([
            MenuItem::action("New Connection\u{2026}", shell::NewConnection),
            MenuItem::action("New Query Tab", workspace::NewQueryTab),
            MenuItem::action("Open File\u{2026}", workspace::OpenFile),
            MenuItem::separator(),
            MenuItem::action("Save", workspace::SaveFile),
            MenuItem::action("Save As\u{2026}", workspace::SaveFileAs),
            MenuItem::action("Save as Named Query\u{2026}", workspace::SaveQuery),
            MenuItem::action("Apply Changes", workspace::ApplyChanges),
            MenuItem::separator(),
            MenuItem::action("Export Rows\u{2026}", workspace::ExportRows),
            MenuItem::separator(),
            MenuItem::action("Close Tab", ui::CloseActiveTab),
        ]),
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", edit::Undo, OsAction::Undo),
            MenuItem::os_action("Redo", edit::Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action("Cut", edit::Cut, OsAction::Cut),
            MenuItem::os_action("Copy", edit::Copy, OsAction::Copy),
            MenuItem::os_action("Paste", edit::Paste, OsAction::Paste),
            MenuItem::os_action("Select All", edit::SelectAll, OsAction::SelectAll),
            MenuItem::separator(),
            MenuItem::action("Filter Rows", workspace::ToggleFilter),
            MenuItem::action("Find in Page", workspace::FindInPage),
        ]),
        Menu::new("View").items([
            MenuItem::action("Toggle Sidebar", shell::ToggleSidebar),
            MenuItem::action("Split View", workspace::ToggleSplit),
            MenuItem::action("Focus Other Pane", workspace::FocusOtherPane),
            MenuItem::action("Connections Side by Side", shell::ToggleSides),
            MenuItem::separator(),
            MenuItem::action("Cell Value Panel", workspace::ToggleValues),
            MenuItem::action("Row Panel", workspace::ToggleRow),
            MenuItem::action("AI Assistant", workspace::ToggleAssistant),
            MenuItem::action("Fit All Columns", workspace::FitColumns),
            MenuItem::separator(),
            MenuItem::action("Reload Rows", workspace::Reload),
            MenuItem::action("Go to Anything\u{2026}", shell::OpenPalette),
        ]),
        Menu::new("Connection").items([
            MenuItem::action("Switch Connection\u{2026}", shell::OpenConnection),
            MenuItem::action("Refresh All", shell::ReloadSchema),
            MenuItem::separator(),
            MenuItem::action("Schema Diagram", workspace::OpenDiagram),
            MenuItem::action("Query History", workspace::OpenHistory),
            MenuItem::separator(),
            MenuItem::action("Commit", workspace::Commit),
            MenuItem::action("Rollback", workspace::Rollback),
            MenuItem::separator(),
            MenuItem::action("Disconnect", shell::CloseConnection),
        ]),
        Menu::new("Query").items([
            MenuItem::action("Run Statement", ui::RunStatement),
            MenuItem::action("Run Script", workspace::RunScript),
            MenuItem::action("Explain", workspace::ExplainQuery),
            MenuItem::action("Stop", workspace::StopQuery),
            MenuItem::separator(),
            MenuItem::action("Format SQL", workspace::FormatSql),
            MenuItem::action("Find in Results", workspace::FindInResults),
        ]),
        navigate_menu(),
        // Named Window, macOS lists the open windows under these.
        Menu::new("Window").items([
            MenuItem::action("Minimize", Minimize),
            MenuItem::action("Zoom", Zoom),
        ]),
        Menu::new("Help").items([
            MenuItem::action("Release Notes", ReleaseNotes),
            MenuItem::action("Report an Issue\u{2026}", ReportIssue),
            MenuItem::separator(),
            MenuItem::action("Sponsor Kagi\u{2026}", Sponsor),
        ]),
    ]
}

fn navigate_menu() -> Menu {
    Menu::new("Navigate").items([
        MenuItem::action("Home", shell::ShowHome),
        MenuItem::separator(),
        MenuItem::action("Next Tab", ui::ActivateNextTab),
        MenuItem::action("Previous Tab", ui::ActivatePrevTab),
        MenuItem::separator(),
        MenuItem::action("Next Connection", shell::NextConnection),
        MenuItem::action("Previous Connection", shell::PrevConnection),
        MenuItem::separator(),
        MenuItem::action("Go to Column\u{2026}", workspace::GoToColumn),
        MenuItem::separator(),
        MenuItem::action("Back", workspace::GoBack),
        MenuItem::action("Forward", workspace::GoForward),
    ])
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;

    use super::*;

    fn set_up(cx: &mut TestAppContext) {
        cx.update(|cx| {
            ui::init(cx);
            crate::state::app_settings::init_in_memory(kagi_core::Settings::default(), cx);
            init(cx);
        });
    }

    #[gpui::test]
    fn the_bar_has_its_menus_in_order(cx: &mut TestAppContext) {
        set_up(cx);
        let names: Vec<String> = cx.update(|cx| {
            cx.get_menus()
                .unwrap_or_default()
                .into_iter()
                .map(|menu| menu.name.to_string())
                .collect()
        });
        assert_eq!(
            names,
            [
                "Kagi",
                "File",
                "Edit",
                "View",
                "Connection",
                "Query",
                "Navigate",
                "Window",
                "Help"
            ]
        );
    }

    #[gpui::test]
    fn help_opens_the_sponsor_and_issue_pages(cx: &mut TestAppContext) {
        set_up(cx);
        cx.update(|cx| cx.dispatch_action(&Sponsor));
        assert_eq!(cx.opened_url().as_deref(), Some(SPONSOR_URL));
        cx.update(|cx| cx.dispatch_action(&ReportIssue));
        assert_eq!(cx.opened_url().as_deref(), Some(NEW_ISSUE_URL));
    }
}
