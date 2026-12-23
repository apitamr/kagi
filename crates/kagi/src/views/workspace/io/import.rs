/*!
 * Importing a CSV, JSON, GeoJSON, Shapefile, GeoPackage or KML file into a table: ui's
 * `ImportPanel` maps its columns, then every row is inserted in one transaction, all or nothing.
 */

use std::{cell::Cell, path::Path, rc::Rc};

use gpui::{App, PathPromptOptions, SharedString, Window, px};
use kagi_core::{
    CellInput, EditTarget, Records, ShapefileFiles, first_spatial, geojson_as_records,
    geopackage_records, insert_changes, is_geopackage, is_kml, is_shapefile, kml_records, read_kml,
    shapefile_records,
};
use ui::{ImportData, NULL_CELL, prelude::*};

use crate::state::session::LiveSession;
use crate::views::workspace::ddl::{Question, Warning, confirm_statement};

const DIALOG_WIDTH: f32 = 680.;
/// The whole file is read and parsed in memory.
const MAX_BYTES: u64 = kagi_core::MAX_SOURCE_BYTES;

/// Called with the rows written once an import succeeds.
pub type OnImported = Rc<dyn Fn(u64, &mut Window, &mut App)>;

/// Asks for a file, then shows it ready to import into `target`.
pub fn start(
    session: LiveSession,
    target: EditTarget,
    on_imported: OnImported,
    window: &mut Window,
    cx: &mut App,
) {
    let picked = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some("Import".into()),
    });
    window
        .spawn(cx, async move |cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let read_path = path.clone();
            let spatial = Spatial::of(&target);
            let table = target.table.clone();
            let text = cx
                .background_executor()
                .spawn(async move { read_import(&read_path, &table, &spatial) })
                .await;
            cx.update(|window, cx| match text {
                Ok(read) => show(read, &path, session, target, on_imported, window, cx),
                Err(message) => {
                    window.push_toast(
                        cx,
                        Toast::new("Could not read the file")
                            .description(message)
                            .variant(ToastVariant::Destructive),
                    );
                }
            })
            .ok();
        })
        .detach();
}

/// The import dialog over the file at `path`, for the snapshots, which can't drive the file picker.
#[cfg(feature = "snapshot")]
pub fn preview(
    path: &Path,
    session: LiveSession,
    target: EditTarget,
    window: &mut Window,
    cx: &mut App,
) -> Result<(), String> {
    let read = read_import(path, &target.table, &Spatial::of(&target))?;
    let on_imported: OnImported = Rc::new(|_, _, _| {});
    show(read, path, session, target, on_imported, window, cx);
    Ok(())
}

/**
 * The table's first spatial column and its type; named `geometry` when there is
 * none, so a shape maps nowhere by itself.
 */
#[derive(Debug, Clone)]
struct Spatial {
    name: String,
    data_type: Option<String>,
}

impl Spatial {
    fn of(target: &EditTarget) -> Self {
        let column = first_spatial(target.columns.iter().map(|c| Some(c.data_type.as_str())))
            .and_then(|ix| target.columns.get(ix));
        Self {
            name: column.map_or_else(|| "geometry".to_owned(), |c| c.name.clone()),
            data_type: column.map(|c| c.data_type.clone()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RecordsFrom {
    GeoJson,
    Shapefile,
    /// A GeoPackage's layer, by its name.
    GeoPackage(String),
    Kml,
}

impl RecordsFrom {
    fn label(&self) -> SharedString {
        match self {
            Self::GeoJson => "GeoJSON".into(),
            Self::Shapefile => "Shapefile".into(),
            Self::GeoPackage(layer) => format!("GeoPackage · {layer}").into(),
            Self::Kml => "KML".into(),
        }
    }
}

enum Read {
    /// CSV or JSON text, which the panel reads.
    Text(String),
    Records(Records, RecordsFrom),
}

impl Read {
    fn fill(self, panel: &mut ImportPanel, cx: &mut Context<ImportPanel>) {
        match self {
            Self::Text(text) => panel.set_source(text, cx),
            Self::Records(records, from) => panel.set_data(import_data(records), from.label(), cx),
        }
    }
}

fn import_data(records: Records) -> ImportData {
    ImportData {
        columns: records.columns.into_iter().map(Into::into).collect(),
        rows: records
            .rows
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .map(|value| value.map_or(NULL_CELL.into(), Into::into))
                    .collect()
            })
            .collect(),
        ragged: 0,
    }
}

fn read_import(path: &Path, table: &str, spatial: &Spatial) -> Result<Read, String> {
    let column_type = spatial.data_type.as_deref();
    if is_geopackage(path) {
        let layer = geopackage_records(path, table, &spatial.name, column_type)?;
        return Ok(Read::Records(
            layer.records,
            RecordsFrom::GeoPackage(layer.name),
        ));
    }
    if is_kml(path) {
        let records = kml_records(&read_kml(path)?, &spatial.name, column_type)?;
        return Ok(Read::Records(records, RecordsFrom::Kml));
    }
    if is_shapefile(path) {
        let files = ShapefileFiles::read(path)?;
        let records = shapefile_records(&files, &spatial.name, column_type)?;
        return Ok(Read::Records(records, RecordsFrom::Shapefile));
    }
    let text = read_text(path)?;
    Ok(match geojson_as_records(&text, &spatial.name) {
        Some(records) => Read::Records(records?, RecordsFrom::GeoJson),
        None => Read::Text(text),
    })
}

fn read_text(path: &Path) -> Result<String, String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > MAX_BYTES {
        return Err(format!(
            "{} is {} MB; files up to {} MB can be imported",
            path.display(),
            size / (1024 * 1024),
            MAX_BYTES / (1024 * 1024)
        ));
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let text = String::from_utf8(bytes).map_err(|_| {
        format!(
            "{} isn't UTF-8 text; save it as UTF-8 first",
            path.display()
        )
    })?;
    Ok(text
        .strip_prefix('\u{feff}')
        .map(str::to_owned)
        .unwrap_or(text))
}

fn show(
    read: Read,
    path: &Path,
    session: LiveSession,
    target: EditTarget,
    on_imported: OnImported,
    window: &mut Window,
    cx: &mut App,
) {
    let columns: Vec<SharedString> = target
        .columns
        .iter()
        .map(|c| c.name.clone().into())
        .collect();
    let panel = cx.new(|cx| {
        let mut panel = ImportPanel::new(columns, window, cx);
        read.fill(&mut panel, cx);
        panel
    });
    let title = format!(
        "Import {} into {}",
        path.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned()
        ),
        target.table
    );
    // One import at a time: a second press waits for the first to end.
    let importing = Rc::new(Cell::new(false));
    window
        .subscribe(&panel, cx, move |panel, event: &ImportEvent, window, cx| {
            let ImportEvent::Import(request) = event;
            if importing.get() {
                return;
            }
            let Ok(data) = panel.read(cx).data() else {
                return;
            };
            let rows: Vec<Vec<CellInput>> = data.rows.iter().map(|row| cells(row)).collect();
            if request.mapping.iter().all(Option::is_none) {
                window.push_toast(
                    cx,
                    Toast::new("Choose a column to import into").variant(ToastVariant::Warning),
                );
                return;
            }
            let changes = insert_changes(&target, &request.mapping, &rows);
            ask_then_write(
                session.clone(),
                target.clone(),
                changes,
                importing.clone(),
                on_imported.clone(),
                window,
                cx,
            );
        })
        .detach();
    window.open_dialog(cx, move |dialog, _, _| {
        dialog
            .title(title.clone())
            .width(px(DIALOG_WIDTH))
            .child(panel.clone())
    });
}

fn ask_then_write(
    session: LiveSession,
    target: EditTarget,
    changes: Vec<kagi_core::RowChange>,
    importing: Rc<Cell<bool>>,
    on_imported: OnImported,
    window: &mut Window,
    cx: &mut App,
) {
    let count = changes.len();
    let mode = session.safe_mode();
    let question = mode.asks().then(|| Question {
        warning: Warning::SafeMode(mode),
        title: format!(
            "Import {count} {} into \u{201c}{}\u{201d}?",
            if count == 1 { "row" } else { "rows" },
            target.table
        )
        .into(),
        description: "This connection asks before anything that changes data.".into(),
        sql: None,
        action: "Import",
        destructive: false,
    });
    let go = move |window: &mut Window, cx: &mut App| {
        // Another press may have started one while this was asked.
        if importing.replace(true) {
            return;
        }
        write(
            &session,
            &target,
            changes,
            &importing,
            &on_imported,
            window,
            cx,
        );
    };
    match question {
        Some(question) => confirm_statement(question, go, window, cx),
        None => go(window, cx),
    }
}

/// The dialog stays open on failure, so the mapping can be fixed and tried again.
fn write(
    session: &LiveSession,
    target: &EditTarget,
    changes: Vec<kagi_core::RowChange>,
    importing: &Rc<Cell<bool>>,
    on_imported: &OnImported,
    window: &mut Window,
    cx: &mut App,
) {
    let count = changes.len();
    let noun = if count == 1 { "row" } else { "rows" };
    let toast = window.push_toast(
        cx,
        Toast::new(format!("Importing {count} {noun}\u{2026}")).variant(ToastVariant::Loading),
    );
    let (_, task) = session.apply(target.clone(), changes, cx);
    let (importing, on_imported) = (importing.clone(), on_imported.clone());
    window
        .spawn(cx, async move |cx| {
            let outcome = task.await;
            cx.update(|window, cx| {
                importing.set(false);
                let shown = match &outcome {
                    Ok(rows) => {
                        window.close_dialog(cx);
                        on_imported(*rows, window, cx);
                        let noun = if *rows == 1 { "row" } else { "rows" };
                        Toast::new(format!("Imported {rows} {noun}")).variant(ToastVariant::Success)
                    }
                    Err(error) => Toast::new("Nothing was imported")
                        .description(error.to_string())
                        .variant(ToastVariant::Destructive),
                };
                let replaced =
                    toast.is_some_and(|toast| window.update_toast(cx, toast, shown.clone()));
                if !replaced {
                    window.push_toast(cx, shown);
                }
            })
            .ok();
        })
        .detach();
}

fn cells(row: &[SharedString]) -> Vec<CellInput> {
    row.iter()
        .map(|cell| (cell.as_ref() != NULL_CELL).then(|| cell.to_string()))
        .collect()
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, div};
    use kagi_core::{ConnectionId, ConnectionProfile, Engine, Error, QueryRequest, Value};
    use kagi_drivers::driver_for;

    use super::*;

    fn table(dir: &Path) -> (LiveSession, EditTarget) {
        table_made(
            dir,
            "CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT NOT NULL, born DATE)",
        )
    }

    fn table_made(dir: &Path, create: &str) -> (LiveSession, EditTarget) {
        let path = dir.join("a.db");
        std::fs::write(&path, b"").unwrap();
        let profile = ConnectionProfile {
            group: None,
            id: ConnectionId("i".into()),
            name: "i".into(),
            engine: Engine::Sqlite,
            host: path.to_string_lossy().into_owned(),
            port: None,
            database: None,
            username: None,
            password: None,
            color: None,
            srv: false,
            ssh: None,
            tls: kagi_core::TlsOptions::default(),
            safe_mode: kagi_core::SafeMode::Off,
            commit: kagi_core::CommitMode::Auto,
            via: None,
            database_type: None,
            object_store: None,
            mqtt: None,
            nats: None,
            kafka: None,
        };
        let mut session = driver_for(Engine::Sqlite)
            .unwrap()
            .connect(&profile, None)
            .unwrap();
        session
            .execute(&QueryRequest {
                text: create.into(),
                row_limit: None,
            })
            .unwrap();
        let def = session
            .catalog()
            .unwrap()
            .table("main", create.split_whitespace().nth(2).unwrap())
            .unwrap()
            .clone();
        let target = EditTarget {
            namespace: Some("main".into()),
            table: def.name.clone(),
            columns: def.columns,
        };
        (LiveSession::new(session), target)
    }

    async fn import(
        session: &LiveSession,
        target: &EditTarget,
        csv: &str,
        mapping: &[Option<usize>],
        cx: &mut TestAppContext,
    ) -> kagi_core::Result<u64> {
        let data = import_read(csv, &ImportOptions::default()).unwrap();
        let rows: Vec<_> = data.rows.iter().map(|row| cells(row)).collect();
        let changes = insert_changes(target, mapping, &rows);
        cx.update(|cx| session.apply(target.clone(), changes, cx).1)
            .await
    }

    #[gpui::test]
    async fn a_geojson_files_features_import_with_their_shapes(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (session, target) = table_made(
            dir.path(),
            "CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT, area geometry)",
        );
        assert_eq!(Spatial::of(&target).name, "area");
        let file = r#"{"type":"FeatureCollection","features":[
            {"type":"Feature","properties":{"name":"Monas"},
             "geometry":{"type":"Point","coordinates":[106.8272,-6.1754]}}]}"#;
        let records = geojson_as_records(file, &Spatial::of(&target).name)
            .expect("GeoJSON")
            .unwrap();
        let data = import_data(records);
        let mapping: Vec<Option<usize>> = data
            .columns
            .iter()
            .map(|name| target.columns.iter().position(|c| c.name == name.as_ref()))
            .collect();
        assert_eq!(mapping, [Some(1), Some(2)]);
        let rows_in: Vec<_> = data.rows.iter().map(|row| cells(row)).collect();
        let changes = insert_changes(&target, &mapping, &rows_in);
        cx.update(|cx| session.apply(target.clone(), changes, cx).1)
            .await
            .unwrap();
        let request = QueryRequest {
            text: "SELECT name, area FROM t".into(),
            row_limit: None,
        };
        let (_, task) = cx.update(|cx| session.run(request, cx));
        assert_eq!(
            task.await.unwrap().0.rows,
            [vec![
                Value::Text("Monas".into()),
                Value::Text("SRID=4326;POINT(106.8272 -6.1754)".into())
            ]]
        );
    }

    #[gpui::test]
    async fn a_zipped_shapefile_imports_with_its_attributes_and_shapes(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (session, target) = table_made(
            dir.path(),
            "CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT, pop INTEGER, spot geometry)",
        );
        let zip = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../kagi-core/src/geo/shapefile/fixtures/places.zip");
        let Ok(Read::Records(records, RecordsFrom::Shapefile)) =
            read_import(&zip, &target.table, &Spatial::of(&target))
        else {
            panic!("a Shapefile's records");
        };
        let data = import_data(records);
        let mapping: Vec<Option<usize>> = data
            .columns
            .iter()
            .map(|name| target.columns.iter().position(|c| c.name == name.as_ref()))
            .collect();
        let rows_in: Vec<_> = data.rows.iter().map(|row| cells(row)).collect();
        let changes = insert_changes(&target, &mapping, &rows_in);
        cx.update(|cx| session.apply(target.clone(), changes, cx).1)
            .await
            .unwrap();
        let request = QueryRequest {
            text: "SELECT name, pop, spot FROM t ORDER BY id".into(),
            row_limit: None,
        };
        let (_, task) = cx.update(|cx| session.run(request, cx));
        let got = task.await.unwrap().0.rows;
        assert_eq!(got.len(), 3);
        assert_eq!(
            got[0],
            [
                Value::Text("Jakarta".into()),
                Value::Int(10_562_088),
                Value::Text("SRID=4326;POINT(106.8456 -6.2088)".into())
            ]
        );
        assert_eq!(got[1][1], Value::Null, "an empty number");
        assert_eq!(got[2][2], Value::Null, "no shape");
    }

    async fn imported(
        file: &str,
        session: &LiveSession,
        target: &EditTarget,
        select: &str,
        cx: &mut TestAppContext,
    ) -> (RecordsFrom, Vec<Vec<Value>>) {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../kagi-core/src/geo")
            .join(file);
        let Ok(Read::Records(records, from)) =
            read_import(&path, &target.table, &Spatial::of(target))
        else {
            panic!("{file}'s records");
        };
        let data = import_data(records);
        let mapping: Vec<Option<usize>> = data
            .columns
            .iter()
            .map(|name| target.columns.iter().position(|c| c.name == name.as_ref()))
            .collect();
        let rows_in: Vec<_> = data.rows.iter().map(|row| cells(row)).collect();
        let changes = insert_changes(target, &mapping, &rows_in);
        cx.update(|cx| session.apply(target.clone(), changes, cx).1)
            .await
            .unwrap();
        let request = QueryRequest {
            text: select.into(),
            row_limit: None,
        };
        let (_, task) = cx.update(|cx| session.run(request, cx));
        (from, task.await.unwrap().0.rows)
    }

    #[gpui::test]
    async fn a_geopackage_imports_its_layer_named_like_the_table(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (session, target) = table_made(
            dir.path(),
            "CREATE TABLE routes (id INTEGER PRIMARY KEY, code TEXT, line geometry)",
        );
        let (from, got) = imported(
            "geopackage/fixtures/transit.gpkg",
            &session,
            &target,
            "SELECT code, line FROM routes",
            cx,
        )
        .await;
        assert_eq!(from.label().as_ref(), "GeoPackage · routes");
        assert_eq!(
            got,
            [vec![
                Value::Text("1A".into()),
                Value::Text("SRID=32748;LINESTRING(701000 9317000 12.5,702500 9318250 30)".into()),
            ]]
        );
    }

    #[gpui::test]
    async fn a_kmz_imports_its_placemarks(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (session, target) = table_made(
            dir.path(),
            "CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT, height INTEGER, spot geometry)",
        );
        let (from, got) = imported(
            "kml/fixtures/earth.kmz",
            &session,
            &target,
            "SELECT name, height, spot FROM t ORDER BY id",
            cx,
        )
        .await;
        assert_eq!(from, RecordsFrom::Kml);
        assert_eq!(got.len(), 5);
        assert_eq!(
            got[0],
            [
                Value::Text("Summit".into()),
                Value::Int(2958),
                Value::Text("SRID=4326;POINT(106.9832 -6.7818 2958)".into())
            ]
        );
        assert_eq!(got[4][2], Value::Null, "a track has no shape here");
    }

    async fn rows(session: &LiveSession, cx: &mut TestAppContext) -> Vec<Vec<Value>> {
        let request = QueryRequest {
            text: "SELECT id, name, born FROM t ORDER BY id".into(),
            row_limit: None,
        };
        let (_, task) = cx.update(|cx| session.run(request, cx));
        task.await.unwrap().0.rows
    }

    struct Blank;

    impl Render for Blank {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            div()
        }
    }

    #[gpui::test]
    async fn a_connection_that_asks_imports_once_agreed(cx: &mut TestAppContext) {
        cx.update(|cx| {
            ui::init(cx);
            crate::state::app_settings::init_in_memory(kagi_core::Settings::default(), cx);
        });
        let dir = tempfile::tempdir().unwrap();
        let (session, target) = table(dir.path());
        cx.update(|cx| session.set_safe_mode(Engine::Sqlite, kagi_core::SafeMode::Ask, cx));
        let window = cx.add_window(|window, cx| {
            let blank = cx.new(|_| Blank);
            ui::Root::new(blank, window, cx)
        });
        let data = import_read("name\nana\n", &ImportOptions::default()).unwrap();
        let rows_in: Vec<_> = data.rows.iter().map(|row| cells(row)).collect();
        let changes = insert_changes(&target, &[Some(1)], &rows_in);
        let importing = Rc::new(Cell::new(false));
        let on_imported: OnImported = Rc::new(|_, _, _| {});
        let ask = |cx: &mut TestAppContext| {
            let (session, target, changes) = (session.clone(), target.clone(), changes.clone());
            let (importing, on_imported) = (importing.clone(), on_imported.clone());
            window
                .update(cx, move |_, window, cx| {
                    ask_then_write(session, target, changes, importing, on_imported, window, cx);
                })
                .unwrap();
            cx.run_until_parked();
        };

        ask(cx);
        assert!(cx.has_pending_prompt(), "it asks");
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert!(rows(&session, cx).await.is_empty(), "nothing imported");
        assert!(!importing.get(), "a cancelled import doesn't hold the next");

        ask(cx);
        cx.simulate_prompt_answer("Import");
        cx.run_until_parked();
        assert_eq!(rows(&session, cx).await.len(), 1, "agreed, imported");
    }

    #[gpui::test]
    async fn rows_go_in_with_defaults_for_unmapped_columns(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (session, target) = table(dir.path());
        let csv = "full name,birthday\nAna,1990-01-02\n\"Bo, Jr\",\n";
        let written = import(&session, &target, csv, &[Some(1), Some(2)], cx).await;
        assert_eq!(written, Ok(2));
        assert_eq!(
            rows(&session, cx).await,
            [
                vec![
                    Value::Int(1),
                    Value::Text("Ana".into()),
                    Value::Text("1990-01-02".into())
                ],
                vec![Value::Int(2), Value::Text("Bo, Jr".into()), Value::Null],
            ]
        );
    }

    #[gpui::test]
    async fn one_bad_row_imports_nothing(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (session, target) = table(dir.path());
        // The second row's name is NULL: NOT NULL fails, so neither goes in.
        let csv = "name\nAna\n";
        let mut data = import_read(csv, &ImportOptions::default()).unwrap();
        data.rows.push(vec![NULL_CELL.into()]);
        let rows_in: Vec<_> = data.rows.iter().map(|row| cells(row)).collect();
        let changes = insert_changes(&target, &[Some(1)], &rows_in);
        let outcome = cx
            .update(|cx| session.apply(target.clone(), changes, cx).1)
            .await;
        assert!(matches!(outcome, Err(Error::Query(_))), "{outcome:?}");
        assert_eq!(rows(&session, cx).await, Vec::<Vec<Value>>::new());
    }

    #[test]
    fn a_byte_order_mark_is_dropped_and_other_encodings_refused() {
        let dir = tempfile::tempdir().unwrap();
        let bom = dir.path().join("bom.csv");
        std::fs::write(&bom, "\u{feff}a,b\n1,2\n").unwrap();
        assert_eq!(read_text(&bom).unwrap(), "a,b\n1,2\n");
        let latin1 = dir.path().join("latin1.csv");
        std::fs::write(&latin1, [b'a', 0xe9, b'\n']).unwrap();
        assert!(read_text(&latin1).unwrap_err().contains("UTF-8"));
    }
}
