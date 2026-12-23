use std::{cell::RefCell, rc::Rc};

use gpui::{Entity, Focusable, Modifiers, TestAppContext, VisualTestContext};

use super::*;
use crate::components::NULL_CELL;

type Events = Rc<RefCell<Vec<ImportEvent>>>;

fn open(cx: &mut TestAppContext) -> (Entity<ImportPanel>, &mut VisualTestContext, Events) {
    cx.update(crate::init);
    let (panel, cx) = cx.add_window_view(|window, cx| {
        ImportPanel::new(vec!["id".into(), "name".into(), "email".into()], window, cx)
    });
    let events = Events::default();
    let sink = events.clone();
    cx.update(|window, cx| {
        window.activate_window();
        cx.subscribe(&panel, move |_, event: &ImportEvent, _| {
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

#[gpui::test]
fn setting_the_source_reads_guesses_and_maps(cx: &mut TestAppContext) {
    let (panel, cx, _) = open(cx);
    panel.update(cx, |p, cx| {
        p.set_source("ID;Name;extra\n1;Ada;x\n2;Grace;y", cx);
    });
    cx.run_until_parked();
    panel.read_with(cx, |p, _| {
        let data = p.data().unwrap();
        assert_eq!(data.columns, ["ID", "Name", "extra"]);
        assert_eq!(data.rows.len(), 2, "the ; delimiter was guessed");
        assert_eq!(p.mapping(), [Some(0), Some(1), None]);
    });
    assert!(cx.debug_bounds("import-preview").is_some());
    assert!(cx.debug_bounds("import-map-2").is_some());
}

#[gpui::test]
fn json_is_detected_and_flattened(cx: &mut TestAppContext) {
    let (panel, cx, _) = open(cx);
    panel.update(cx, |p, cx| {
        p.set_source(
            r#"[{"id": 1, "name": "Ada"}, {"id": 2, "email": null}]"#,
            cx,
        );
    });
    panel.read_with(cx, |p, _| {
        let data = p.data().unwrap();
        assert_eq!(data.columns, ["id", "name", "email"]);
        assert_eq!(data.rows[1][1].as_ref(), NULL_CELL);
    });
}

#[gpui::test]
fn a_bad_file_shows_the_error_and_cannot_import(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    panel.update(cx, |p, cx| p.set_source("[{\"a\": }]", cx));
    cx.run_until_parked();
    panel.read_with(cx, |p, _| {
        assert!(p.data().is_err());
        assert!(!p.can_import());
        assert!(p.status().1, "shown as a failure");
    });
    assert!(cx.debug_bounds("import-preview").is_none());
    click(cx, "import-action");
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn import_sends_the_mapping_and_the_rows_follow_it(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    panel.update(cx, |p, cx| {
        p.set_source("name,id\nAda,1\nGrace,2", cx);
    });
    cx.run_until_parked();
    click(cx, "import-action");
    assert_eq!(
        *events.borrow(),
        [ImportEvent::Import(ImportRequest {
            mapping: vec![Some(1), Some(0)]
        })]
    );
    panel.read_with(cx, |p, _| {
        let rows = p.mapped_rows();
        assert_eq!(rows[0], ["1", "Ada", NULL_CELL]);
        assert_eq!(rows[1], ["2", "Grace", NULL_CELL]);
    });
}

#[gpui::test]
fn remapping_a_column_takes_the_target_from_its_old_owner(cx: &mut TestAppContext) {
    let (panel, cx, _) = open(cx);
    panel.update(cx, |p, cx| {
        p.set_source("id,name\n1,Ada", cx);
        p.map_column(1, Some(0), cx);
    });
    panel.read_with(cx, |p, _| assert_eq!(p.mapping(), [None, Some(0)]));
    panel.update(cx, |p, cx| {
        p.map_column(0, Some(99), cx);
        p.map_column(1, None, cx);
    });
    panel.read_with(cx, |p, _| {
        assert_eq!(p.mapping(), [None, None], "unknown target ignored");
    });
    assert!(
        !panel.read_with(cx, |p, _| p.can_import()),
        "nothing mapped"
    );
}

#[gpui::test]
fn the_header_switch_and_the_delimiter_box_reread_the_text(cx: &mut TestAppContext) {
    let (panel, cx, _) = open(cx);
    panel.update(cx, |p, cx| p.set_source("1,2\n3,4", cx));
    panel.update(cx, |p, cx| {
        p.options.header = false;
        p.reparse(cx);
    });
    panel.read_with(cx, |p, _| {
        let data = p.data().unwrap();
        assert_eq!(data.columns, ["column1", "column2"]);
        assert_eq!(data.rows.len(), 2);
    });
    let delimiter = panel.read_with(cx, |p, _| p.delimiter.clone());
    delimiter.update(cx, |d, cx| d.set_text("", cx));
    cx.update(|window, cx| window.focus(&delimiter.focus_handle(cx), cx));
    cx.simulate_input(";");
    panel.read_with(cx, |p, _| {
        assert_eq!(
            p.data().unwrap().columns.len(),
            1,
            "split on ; now: one column"
        );
    });
}

#[gpui::test]
fn an_empty_panel_has_nothing_to_import(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    click(cx, "import-action");
    assert_eq!(*events.borrow(), []);
    panel.read_with(cx, |p, _| {
        assert!(!p.can_import());
        assert_eq!(p.mapped_rows(), Vec::<Vec<SharedString>>::new());
    });
}

#[gpui::test]
fn rows_read_already_show_as_they_are_with_no_format_to_choose(cx: &mut TestAppContext) {
    let (panel, cx, _) = open(cx);
    let data = ImportData {
        columns: vec!["name".into(), "shape".into()],
        rows: vec![vec!["Monas".into(), "POINT(1 2)".into()]],
        ragged: 0,
    };
    panel.update(cx, |panel, cx| {
        panel.set_data(data.clone(), "Shapefile", cx);
    });
    cx.run_until_parked();
    panel.read_with(cx, |panel, _| {
        assert_eq!(panel.data(), Ok(&data));
        assert_eq!(panel.mapping(), [Some(1), None], "name maps to name");
    });
    assert!(cx.debug_bounds("import-read-as").is_some());
}
