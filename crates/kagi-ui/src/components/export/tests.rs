use std::{cell::RefCell, rc::Rc};

use gpui::{Entity, Focusable, Modifiers, TestAppContext, VisualTestContext};

use super::*;

type Events = Rc<RefCell<Vec<ExportEvent>>>;

fn open(cx: &mut TestAppContext) -> (Entity<ExportPanel>, &mut VisualTestContext, Events) {
    cx.update(crate::init);
    let (panel, cx) = cx.add_window_view(|window, cx| {
        ExportPanel::new(
            vec!["id".into(), "name".into(), "email".into()],
            vec![
                ExportScope::new("all", "All rows").rows(1200),
                ExportScope::new("selected", "Selected rows").rows(3),
            ],
            window,
            cx,
        )
    });
    let events = Events::default();
    let sink = events.clone();
    cx.update(|window, cx| {
        window.activate_window();
        cx.subscribe(&panel, move |_, event: &ExportEvent, _| {
            sink.borrow_mut().push(event.clone());
        })
        .detach();
    });
    cx.run_until_parked();
    (panel, cx, events)
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let at = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} not drawn"))
        .center();
    cx.simulate_click(at, Modifiers::none());
}

#[test]
fn delimiters_are_parsed_from_what_is_typed() {
    assert_eq!(parse_delimiter(""), None);
    assert_eq!(parse_delimiter(";"), Some(';'));
    assert_eq!(parse_delimiter("\\t"), Some('\t'));
    assert_eq!(parse_delimiter("tab"), Some('\t'));
    assert_eq!(parse_delimiter("||"), Some('|'));
}

#[gpui::test]
fn start_sends_the_choices_and_shows_the_run(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    click(cx, "export-action");
    let request = match events.borrow().last() {
        Some(ExportEvent::Start(request)) => request.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(request.scope.as_ref(), "all");
    assert_eq!(request.columns, [0, 1, 2]);
    let svg = cx.update(|_, cx| std::sync::Arc::new(svg_look(cx)));
    assert_eq!(
        request.options,
        ExportOptions {
            svg,
            ..ExportOptions::default()
        }
    );
    assert_eq!(request.options.svg.font, FONT_FAMILY, "a monospace picture");
    panel.read_with(cx, |p, _| {
        assert_eq!(
            *p.state(),
            ExportState::Running {
                done: 0,
                total: Some(1200)
            }
        );
    });
}

#[gpui::test]
fn unchecking_columns_narrows_the_request_and_none_disables_start(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    click(cx, "export-column-1");
    click(cx, "export-action");
    match events.borrow().last() {
        Some(ExportEvent::Start(request)) => assert_eq!(request.columns, [0, 2]),
        other => panic!("{other:?}"),
    }
    panel.update(cx, |p, cx| p.finish(10, cx));
    click(cx, "export-none");
    panel.read_with(cx, |p, _| {
        assert_eq!(p.chosen_columns(), Vec::<usize>::new());
    });
    let before = events.borrow().len();
    click(cx, "export-action");
    assert_eq!(events.borrow().len(), before, "no columns, no start");
    click(cx, "export-all");
    panel.read_with(cx, |p, _| {
        assert_eq!(p.chosen_columns(), [0, 1, 2]);
    });
}

#[gpui::test]
fn while_running_the_button_cancels_and_progress_shows(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    click(cx, "export-action");
    panel.update(cx, |p, cx| p.set_progress(300, Some(1200), cx));
    cx.run_until_parked();
    click(cx, "export-action");
    assert_eq!(events.borrow().last(), Some(&ExportEvent::Cancel));
    let count = events.borrow().len();
    panel.update(cx, ExportPanel::start);
    assert_eq!(events.borrow().len(), count);
    panel.update(cx, |p, cx| p.cancelled(300, cx));
    panel.read_with(cx, |p, _| {
        assert_eq!(*p.state(), ExportState::Cancelled(300));
    });
    panel.update(cx, |p, cx| p.fail("disk full", cx));
    panel.read_with(cx, |p, _| {
        assert_eq!(*p.state(), ExportState::Failed("disk full".into()));
    });
}

#[gpui::test]
fn the_format_decides_which_options_show_and_typing_updates_them(cx: &mut TestAppContext) {
    let (panel, cx, _) = open(cx);
    panel.update(cx, |p, cx| {
        p.edit(cx, |o| o.format = ExportFormat::SqlInserts);
    });
    cx.run_until_parked();
    let table = panel.read_with(cx, |p, _| p.table.clone());
    table.update(cx, |t, cx| t.set_text("", cx));
    cx.update(|window, cx| window.focus(&table.focus_handle(cx), cx));
    cx.simulate_input("users");
    panel.read_with(cx, |p, _| {
        assert_eq!(p.options().table, "users");
    });
}

#[gpui::test]
fn an_empty_scope_list_cannot_start(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (panel, cx) =
        cx.add_window_view(|window, cx| ExportPanel::new(vec!["a".into()], vec![], window, cx));
    panel.update(cx, ExportPanel::start);
    panel.read_with(cx, |p, _| {
        assert_eq!(*p.state(), ExportState::Idle);
    });
}
