use std::{cell::RefCell, rc::Rc};

use gpui::{
    AppContext as _, Context, Entity, IntoElement, Render, SharedString, TestAppContext,
    VisualTestContext, Window, div,
};

use super::{
    Command, CommandPalette, CommandPaletteEvent, cap_groups, command_matches, group_together,
};
use crate::prelude::*;

fn commands() -> Vec<Command> {
    vec![
        Command::new("new-file", "New file").group("File"),
        Command::new("save", "Save").group("File").shortcut("⌘S"),
        Command::new("theme", "Toggle theme")
            .group("View")
            .keywords(["dark", "light"]),
        Command::new("zoom", "Zoom in").group("View").disabled(true),
        Command::new("quit", "Quit").description("Close every window"),
    ]
}

fn ids(commands: &[Command], order: &[usize]) -> Vec<String> {
    order
        .iter()
        .map(|&ix| commands[ix].id.to_string())
        .collect()
}

#[test]
fn command_matches_ranks_labels_before_keywords() {
    let commands = commands();
    let matches = |query| ids(&commands, &command_matches(&commands, query));
    assert_eq!(matches("").len(), 5);
    assert_eq!(matches("t"), ["theme", "quit"], "prefix, then substring");
    assert_eq!(matches("dark"), ["theme"], "keywords match");
    assert_eq!(matches("window"), ["quit"], "descriptions match");
    assert_eq!(matches("view"), ["theme", "zoom"], "groups match");
    assert!(matches("xyz").is_empty());
}

#[test]
fn group_together_keeps_rank_within_groups() {
    let commands = commands();
    // Ranked: theme (View), save (File), zoom (View), new-file (File).
    let order = group_together(&commands, &[2, 1, 3, 0]);
    assert_eq!(
        ids(&commands, &order),
        ["theme", "zoom", "save", "new-file"]
    );
}

#[derive(Default)]
struct Log {
    runs: Vec<SharedString>,
}

struct Empty;

impl Render for Empty {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}

fn open(
    cx: &mut TestAppContext,
) -> (
    Entity<CommandPalette>,
    Rc<RefCell<Log>>,
    Entity<Root>,
    &mut VisualTestContext,
) {
    open_with(commands, cx)
}

fn open_with(
    commands: fn() -> Vec<Command>,
    cx: &mut TestAppContext,
) -> (
    Entity<CommandPalette>,
    Rc<RefCell<Log>>,
    Entity<Root>,
    &mut VisualTestContext,
) {
    cx.update(crate::init);
    let log = Rc::new(RefCell::new(Log::default()));
    let slot = Rc::new(RefCell::new(None));
    let (view_log, view_slot) = (log.clone(), slot.clone());
    let (root, cx) = cx.add_window_view(move |window, cx| {
        let palette = cx.new(|cx| CommandPalette::new(window, cx).commands(commands()));
        let log = view_log.clone();
        cx.subscribe(&palette, move |_, _, event: &CommandPaletteEvent, _| {
            log.borrow_mut().runs.push(match event {
                CommandPaletteEvent::Run(id) => id.clone(),
                CommandPaletteEvent::Submit { id, argument } => format!("{id}={argument}").into(),
            });
        })
        .detach();
        *view_slot.borrow_mut() = Some(palette);
        Root::new(cx.new(|_| Empty), window, cx)
    });
    let palette = slot.borrow_mut().take().unwrap();
    reopen(&palette, cx);
    (palette, log, root, cx)
}

fn reopen(palette: &Entity<CommandPalette>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| CommandPalette::open(palette, window, cx));
    cx.run_until_parked();
}

fn layers(root: &Entity<Root>, cx: &mut VisualTestContext) -> usize {
    cx.update(|_, cx| root.read(cx).dialog_count())
}

#[gpui::test]
fn enter_runs_the_first_match_and_closes(cx: &mut TestAppContext) {
    /*
     * Drops the test's handle: the dialog holds the only one, and closing
     * it must not lose the event.
     */
    let (_, log, root, cx) = open(cx);
    assert_eq!(layers(&root, cx), 1);
    cx.simulate_input("dark");
    cx.simulate_keystrokes("enter");
    assert_eq!(log.borrow().runs, ["theme"]);
    assert_eq!(layers(&root, cx), 0, "running closes the dialog");
}

#[gpui::test]
fn arrows_skip_disabled_commands_and_wrap(cx: &mut TestAppContext) {
    let (palette, log, _, cx) = open(cx);
    // Rows: new-file, save, theme, zoom (disabled), quit.
    cx.simulate_keystrokes("down down down enter");
    assert_eq!(log.borrow().runs, ["quit"]);

    reopen(&palette, cx);
    cx.simulate_keystrokes("up up enter");
    assert_eq!(
        log.borrow().runs,
        ["quit", "theme"],
        "up wraps and skips zoom"
    );
}

#[gpui::test]
fn escape_closes_without_running(cx: &mut TestAppContext) {
    let (_, log, root, cx) = open(cx);
    cx.simulate_input("sa");
    cx.simulate_keystrokes("escape");
    assert_eq!(layers(&root, cx), 0);
    assert!(log.borrow().runs.is_empty());
}

#[gpui::test]
fn reopening_clears_the_search(cx: &mut TestAppContext) {
    let (palette, log, _, cx) = open(cx);
    cx.simulate_input("sa");
    cx.simulate_keystrokes("escape");
    reopen(&palette, cx);
    assert_eq!(cx.update(|_, cx| palette.read(cx).query(cx)), "");
    // With an empty search, Enter runs the first command, not "Save".
    cx.simulate_keystrokes("enter");
    assert_eq!(log.borrow().runs, ["new-file"]);
}

struct Inline {
    palette: Entity<CommandPalette>,
}

impl Render for Inline {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().w(gpui::px(400.)).child(self.palette.clone())
    }
}

#[gpui::test]
fn fit_list_shrinks_to_content_up_to_the_height(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let list_height = |fit: bool, cx: &mut TestAppContext| {
        let (_, cx) = cx.add_window_view(move |window, cx| Inline {
            palette: cx.new(|cx| {
                CommandPalette::new(window, cx)
                    .commands(commands())
                    .list_height(gpui::px(400.))
                    .fit_list(fit)
            }),
        });
        cx.run_until_parked();
        cx.debug_bounds("command-list")
            .expect("list rendered")
            .size
            .height
    };
    assert_eq!(list_height(false, cx), gpui::px(400.));
    let fitted = list_height(true, cx);
    assert!(
        fitted > gpui::px(100.) && fitted < gpui::px(400.),
        "five rows and two headings fit well under 400px, got {fitted:?}"
    );
}

fn nested_commands() -> Vec<Command> {
    vec![
        Command::new("theme", "Theme")
            .subcommands([Command::new("light", "Light"), Command::new("dark", "Dark")]),
        Command::new("rename", "Rename").subcommands([
            Command::new("rename-a", "a.txt").argument("New name"),
            Command::new("rename-b", "b.txt").argument("New name"),
        ]),
        Command::new("goto", "Go to line").argument("Line number"),
        Command::new("quit", "Quit"),
    ]
}

fn breadcrumb(palette: &Entity<CommandPalette>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|_, cx| palette.read(cx).breadcrumb())
        .iter()
        .map(ToString::to_string)
        .collect()
}

#[gpui::test]
fn subcommands_open_a_page_searched_on_its_own(cx: &mut TestAppContext) {
    let (palette, log, root, cx) = open_with(nested_commands, cx);
    cx.simulate_input("them");
    cx.simulate_keystrokes("enter");
    assert!(log.borrow().runs.is_empty(), "a page, not a run");
    assert_eq!(breadcrumb(&palette, cx), ["Theme"]);
    assert_eq!(cx.update(|_, cx| palette.read(cx).query(cx)), "");
    cx.simulate_input("quit");
    cx.simulate_keystrokes("enter");
    assert!(log.borrow().runs.is_empty());
    cx.simulate_keystrokes("secondary-a backspace");
    cx.simulate_input("da");
    cx.simulate_keystrokes("enter");
    assert_eq!(log.borrow().runs, ["dark"]);
    assert_eq!(layers(&root, cx), 0);
}

#[gpui::test]
fn escape_and_backspace_go_back_a_page(cx: &mut TestAppContext) {
    let (palette, log, root, cx) = open_with(nested_commands, cx);
    cx.simulate_input("ren");
    cx.simulate_keystrokes("enter");
    cx.simulate_keystrokes("down enter");
    assert_eq!(breadcrumb(&palette, cx), ["Rename", "b.txt"]);

    cx.simulate_input("x");
    cx.simulate_keystrokes("backspace");
    assert_eq!(
        breadcrumb(&palette, cx),
        ["Rename", "b.txt"],
        "backspace deletes text first"
    );
    cx.simulate_keystrokes("backspace");
    assert_eq!(breadcrumb(&palette, cx), ["Rename"]);

    cx.simulate_keystrokes("escape");
    assert!(breadcrumb(&palette, cx).is_empty());
    assert_eq!(
        cx.update(|_, cx| palette.read(cx).query(cx)),
        "ren",
        "the search is restored"
    );
    assert_eq!(layers(&root, cx), 1, "escape went back, not closed");
    cx.simulate_keystrokes("enter");
    assert_eq!(breadcrumb(&palette, cx), ["Rename"]);

    cx.simulate_keystrokes("escape escape");
    assert_eq!(layers(&root, cx), 0, "escape on the first page closes");
    assert!(log.borrow().runs.is_empty());
}

#[gpui::test]
fn arguments_submit_trimmed_non_empty_text(cx: &mut TestAppContext) {
    let (palette, log, root, cx) = open_with(nested_commands, cx);
    cx.simulate_input("go to");
    cx.simulate_keystrokes("enter");
    assert_eq!(breadcrumb(&palette, cx), ["Go to line"]);
    cx.simulate_input("  ");
    cx.simulate_keystrokes("enter");
    assert!(log.borrow().runs.is_empty(), "blank text isn't submitted");
    assert_eq!(layers(&root, cx), 1);
    cx.simulate_input("42 ");
    cx.simulate_keystrokes("enter");
    assert_eq!(log.borrow().runs, ["goto=42"]);
    assert_eq!(layers(&root, cx), 0);

    reopen(&palette, cx);
    assert!(breadcrumb(&palette, cx).is_empty());
}

#[gpui::test]
fn multi_step_command_picks_then_asks(cx: &mut TestAppContext) {
    let (_, log, _, cx) = open_with(nested_commands, cx);
    cx.simulate_input("rename");
    cx.simulate_keystrokes("enter enter");
    cx.simulate_input("c.txt");
    cx.simulate_keystrokes("enter");
    assert_eq!(log.borrow().runs, ["rename-a=c.txt"]);
}

#[test]
fn a_group_cap_keeps_the_best_and_counts_the_rest() {
    let commands: Vec<Command> = (0..5)
        .map(|i| Command::new(format!("t{i}"), format!("table {i}")).group("Tables"))
        .chain([Command::new("new", "New query").group("Actions")])
        .collect();
    let order = command_matches(&commands, "");
    let grouped = group_together(&commands, &order);
    let (kept, hidden) = cap_groups(&commands, &grouped, 2);
    assert_eq!(ids(&commands, &kept), ["t0", "t1", "new"]);
    assert_eq!(hidden, [(Some("Tables".into()), 3)]);
}
