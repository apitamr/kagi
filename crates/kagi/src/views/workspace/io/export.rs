/*!
 * Exporting rows to a file, encoded and written on the background executor. A whole
 * table is read a page at a time, so it never sits in memory at once.
 */

use std::{
    fs::File,
    io::{BufWriter, Write},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use gpui::{App, Entity, SharedString, WeakEntity, Window, px};
use kagi_core::{
    BrowseRequest, Column, ResultSet, Value, Workbook, column_kinds, excel_workbook, first_spatial,
    geojson_geometry,
};
use ui::{NULL_CELL, prelude::*};

use super::copy_as::cell_kind;
use crate::state::session::LiveSession;

const DIALOG_WIDTH: f32 = 520.;
const TABLE_PAGE: usize = 5000;
const PROGRESS_EVERY: Duration = Duration::from_millis(100);

/// What can be exported from a tab.
pub struct ExportSource {
    /// The rows shown: a query's result or a table's page.
    pub shown: Arc<ResultSet>,
    /// Indexes into the shown rows of the selected ones; empty for none.
    pub selected: Vec<usize>,
    /// For a table tab: every row passing its filters, in its order.
    pub table: Option<TableRows>,
    /// Names the file, and the table of SQL `INSERT`s.
    pub name: String,
}

/// A table read a page at a time.
pub struct TableRows {
    /// The connection.
    pub session: LiveSession,
    /// The table with its filters and sort; offset and limit are set here.
    pub request: BrowseRequest,
    /// How many rows pass the filters, once counted.
    pub total: Option<u64>,
}

enum Rows {
    Loaded(Vec<Vec<Value>>),
    /// Boxed: it is large next to `Loaded`.
    Table(Box<(LiveSession, BrowseRequest)>),
}

/// Opens the export dialog for `source`.
pub fn open(source: ExportSource, window: &mut Window, cx: &mut App) {
    let columns: Vec<SharedString> = source
        .shown
        .columns
        .iter()
        .map(|c| c.name.clone().into())
        .collect();
    let shown_label = if source.table.is_some() {
        "This page"
    } else {
        "All rows shown"
    };
    let mut scopes = vec![ExportScope::new("shown", shown_label).rows(source.shown.rows.len())];
    if !source.selected.is_empty() {
        scopes.push(ExportScope::new("selected", "Selected rows").rows(source.selected.len()));
    }
    if let Some(table) = &source.table {
        let scope = ExportScope::new("table", "All rows matching the filters");
        scopes.push(match table.total.and_then(|t| usize::try_from(t).ok()) {
            Some(total) => scope.rows(total),
            None => scope,
        });
    }
    let shapes = source.shown.spatial_column().is_some();
    let panel = cx.new(|cx| ExportPanel::new(columns, scopes, window, cx).geo_json(shapes));
    let source = Arc::new(source);
    let cancel = Arc::new(AtomicBool::new(false));
    window
        .subscribe(
            &panel,
            cx,
            move |panel, event: &ExportEvent, window, cx| match event {
                ExportEvent::Start(request) => {
                    cancel.store(false, Ordering::Relaxed);
                    start(request.clone(), &source, panel, &cancel, window, cx);
                }
                ExportEvent::Cancel => cancel.store(true, Ordering::Relaxed),
            },
        )
        .detach();
    let shown = panel.clone();
    window.open_dialog(cx, move |dialog, _, _| {
        dialog
            .title("Export rows")
            .width(px(DIALOG_WIDTH))
            .child(shown.clone())
    });
}

fn start(
    mut request: ExportRequest,
    source: &Arc<ExportSource>,
    panel: Entity<ExportPanel>,
    cancel: &Arc<AtomicBool>,
    window: &mut Window,
    cx: &mut App,
) {
    if request.options.table == ExportOptions::default().table {
        request.options.table.clone_from(&source.name);
    }
    let file_name = format!("{}.{}", source.name, request.options.format.extension());
    let dir = super::save_as::save_dir();
    let chosen = cx.prompt_for_new_path(&dir, Some(&file_name));
    let (source, cancel, panel) = (source.clone(), cancel.clone(), panel.downgrade());
    window
        .spawn(cx, async move |cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                // The save panel was closed without a file.
                panel.update(cx, |panel, cx| panel.cancelled(0, cx)).ok();
                return;
            };
            let (rows, total) = rows_for(&request, &source);
            let names: Vec<SharedString> = source
                .shown
                .columns
                .iter()
                .map(|c| c.name.clone().into())
                .collect();
            let written = Arc::new(AtomicUsize::new(0));
            let finished = Arc::new(AtomicBool::new(false));
            let job = {
                let (written, finished, cancel) =
                    (written.clone(), finished.clone(), cancel.clone());
                let columns = source.shown.columns.clone();
                let path = path.clone();
                cx.background_executor().spawn(async move {
                    let outcome =
                        write_file(&path, request, &columns, &names, rows, &written, &cancel);
                    finished.store(true, Ordering::Relaxed);
                    outcome
                })
            };
            while !finished.load(Ordering::Relaxed) {
                let done = written.load(Ordering::Relaxed);
                panel
                    .update(cx, |panel, cx| panel.set_progress(done, total, cx))
                    .ok();
                cx.background_executor().timer(PROGRESS_EVERY).await;
            }
            let outcome = job.await;
            cx.update(|window, cx| {
                report(&outcome, &path, &panel, window, cx);
            })
            .ok();
        })
        .detach();
}

fn rows_for(request: &ExportRequest, source: &ExportSource) -> (Rows, Option<usize>) {
    let shown = &source.shown.rows;
    match (request.scope.as_ref(), &source.table) {
        ("table", Some(table)) => (
            Rows::Table(Box::new((
                table.session.clone(),
                BrowseRequest {
                    offset: 0,
                    limit: TABLE_PAGE,
                    ..table.request.clone()
                },
            ))),
            table.total.and_then(|t| usize::try_from(t).ok()),
        ),
        ("selected", _) => {
            let rows: Vec<_> = source
                .selected
                .iter()
                .filter_map(|ix| shown.get(*ix).cloned())
                .collect();
            let total = rows.len();
            (Rows::Loaded(rows), Some(total))
        }
        _ => (Rows::Loaded(shown.clone()), Some(shown.len())),
    }
}

/// How a run ended: rows written, and whether it was cancelled.
type Outcome = Result<(ExportStatus, usize), String>;

/// A run that fails or is cancelled removes the file, so no half export is left behind.
fn write_file(
    path: &Path,
    request: ExportRequest,
    columns: &[Column],
    names: &[SharedString],
    rows: Rows,
    written: &AtomicUsize,
    cancel: &AtomicBool,
) -> Outcome {
    let outcome = write_rows(path, request, columns, names, rows, written, cancel);
    if !matches!(outcome, Ok((ExportStatus::Done, _))) {
        std::fs::remove_file(path).ok();
    }
    outcome
}

fn write_rows(
    path: &Path,
    request: ExportRequest,
    columns: &[Column],
    names: &[SharedString],
    rows: Rows,
    written: &AtomicUsize,
    cancel: &AtomicBool,
) -> Outcome {
    let file = File::create(path).map_err(|error| error.to_string())?;
    /*
     * GeoJSON writes the first spatial column as each feature's geometry;
     * other formats, and other shape columns, keep their text.
     */
    let geometry = (request.options.format == ExportFormat::GeoJson)
        .then(|| first_spatial(columns.iter().map(|c| c.data_type.as_deref())))
        .flatten();
    let file = BufWriter::new(file);
    // An Excel workbook is a zip: the encoder writes its worksheet into it.
    let sink = if request.options.format == ExportFormat::Excel {
        Sink::Workbook(Box::new(
            excel_workbook(file).map_err(|error| error.to_string())?,
        ))
    } else {
        Sink::File(file)
    };
    let mut out = Writer {
        out: sink,
        count: 0,
        written,
        cancel,
        geometry,
    };
    // Kinds come from the first rows: a table's columns keep their types.
    let encoder = |first: &[Vec<Value>]| {
        let kinds: Vec<CellKind> = column_kinds(columns, first)
            .into_iter()
            .map(cell_kind)
            .enumerate()
            .map(|(ix, kind)| {
                if Some(ix) == geometry {
                    CellKind::Geometry
                } else {
                    kind
                }
            })
            .collect();
        RowEncoder::new(request.options.clone(), names, &request.columns).kinds(&kinds)
    };
    let mut encoder = match rows {
        Rows::Loaded(rows) => {
            let mut encoder = encoder(&rows);
            out.put(&encoder.begin())?;
            out.rows(&mut encoder, &rows)?;
            encoder
        }
        Rows::Table(table) => {
            let (session, mut request) = *table;
            let mut page = session
                .browse_blocking(&request)
                .map_err(|e| e.to_string())?;
            let mut encoder = encoder(&page.rows);
            out.put(&encoder.begin())?;
            loop {
                // Cancelled, or a full Excel sheet: no page more.
                if !out.rows(&mut encoder, &page.rows)? || !page.truncated {
                    break;
                }
                request.offset += request.limit;
                page = session
                    .browse_blocking(&request)
                    .map_err(|e| e.to_string())?;
            }
            encoder
        }
    };
    if cancel.load(Ordering::Relaxed) {
        return Ok((ExportStatus::Cancelled, out.count));
    }
    out.put(&encoder.finish())?;
    out.out.close().map_err(|error| error.to_string())?;
    Ok((ExportStatus::Done, out.count))
}

enum Sink {
    File(BufWriter<File>),
    Workbook(Box<Workbook<BufWriter<File>>>),
}

impl Sink {
    fn close(self) -> std::io::Result<()> {
        match self {
            Self::File(mut file) => file.flush(),
            Self::Workbook(workbook) => workbook.finish().map_err(std::io::Error::other)?.flush(),
        }
    }
}

impl Write for Sink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Self::File(file) => file.write(buf),
            Self::Workbook(workbook) => workbook.write(buf),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Self::File(file) => file.flush(),
            Self::Workbook(workbook) => workbook.flush(),
        }
    }
}

struct Writer<'a> {
    out: Sink,
    count: usize,
    written: &'a AtomicUsize,
    cancel: &'a AtomicBool,
    geometry: Option<usize>,
}

impl Writer<'_> {
    fn put(&mut self, text: &str) -> Result<(), String> {
        self.out
            .write_all(text.as_bytes())
            .map_err(|error| error.to_string())
    }

    /// `false` once cancelled or the format holds no more.
    fn rows(&mut self, encoder: &mut RowEncoder, rows: &[Vec<Value>]) -> Result<bool, String> {
        for row in rows {
            if self.cancel.load(Ordering::Relaxed) || encoder.is_full() {
                return Ok(false);
            }
            let cells: Vec<SharedString> = row
                .iter()
                .enumerate()
                .map(|(ix, value)| {
                    if Some(ix) == self.geometry {
                        geometry(value)
                    } else {
                        Ok(cell(value))
                    }
                })
                .collect::<Result<_, _>>()?;
            self.put(&encoder.row(&cells))?;
            self.count += 1;
            self.written.store(self.count, Ordering::Relaxed);
        }
        Ok(true)
    }
}

fn cell(value: &Value) -> SharedString {
    value
        .export_text()
        .map_or_else(|| NULL_CELL.into(), |text| text.into_owned().into())
}

/// NULL when the value isn't a shape; an error for one GeoJSON can't hold (not WGS 84's SRID).
fn geometry(value: &Value) -> Result<SharedString, String> {
    match value {
        Value::Text(text) => {
            Ok(geojson_geometry(text)?.map_or_else(|| NULL_CELL.into(), Into::into))
        }
        _ => Ok(NULL_CELL.into()),
    }
}

fn report(
    outcome: &Outcome,
    path: &Path,
    panel: &WeakEntity<ExportPanel>,
    window: &mut Window,
    cx: &mut App,
) {
    panel
        .update(cx, |panel, cx| match outcome {
            Ok((ExportStatus::Done, rows)) => panel.finish(*rows, cx),
            Ok((ExportStatus::Cancelled, rows)) => panel.cancelled(*rows, cx),
            Err(message) => panel.fail(message.clone(), cx),
        })
        .ok();
    if let Ok((ExportStatus::Done, rows)) = outcome {
        let noun = if *rows == 1 { "row" } else { "rows" };
        window.close_dialog(cx);
        window.push_toast(
            cx,
            Toast::new(format!("Exported {rows} {noun}"))
                .description(path.display().to_string())
                .variant(ToastVariant::Success),
        );
    }
}

/// The rows of a grid's selected cells, as indexes into its rows.
pub fn selected_rows(grid: Option<&Entity<Table>>, cx: &App) -> Vec<usize> {
    grid.and_then(|grid| grid.read(cx).selected_range())
        .map_or_default(|range| range.rows)
}

#[cfg(test)]
mod tests {
    use kagi_core::{Browse, ConnectionId, ConnectionProfile, Engine, QueryRequest, TableDef};
    use kagi_drivers::driver_for;

    use super::*;

    fn table(dir: &Path) -> (LiveSession, TableDef) {
        let path = dir.join("a.db");
        std::fs::write(&path, b"").unwrap();
        let profile = ConnectionProfile {
            group: None,
            id: ConnectionId("e".into()),
            name: "e".into(),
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
        for sql in [
            "CREATE TABLE t (id INTEGER PRIMARY KEY, code TEXT, n REAL)",
            "INSERT INTO t (code, n) VALUES ('007', 1.5), ('a,b', NULL), ('x', 3), ('y', 4), ('z', 5)",
        ] {
            session
                .execute(&QueryRequest {
                    text: sql.into(),
                    row_limit: None,
                })
                .unwrap();
        }
        let catalog = session.catalog().unwrap();
        let def = catalog.table("main", "t").unwrap().clone();
        (LiveSession::new(session), def)
    }

    fn request(format: ExportFormat) -> ExportRequest {
        ExportRequest {
            scope: "table".into(),
            columns: vec![0, 1, 2],
            options: ExportOptions {
                format,
                table: "t".into(),
                ..ExportOptions::default()
            },
        }
    }

    fn export(path: &Path, request: ExportRequest, rows: Rows, cancel: bool) -> Outcome {
        let columns = ["id", "code", "n"].map(|name| Column {
            name: name.into(),
            data_type: None,
        });
        let names: Vec<SharedString> = columns.iter().map(|c| c.name.clone().into()).collect();
        let (written, cancel) = (AtomicUsize::new(0), AtomicBool::new(cancel));
        write_file(path, request, &columns, &names, rows, &written, &cancel)
    }

    #[test]
    fn shapes_export_as_geojson_features() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stops.geojson");
        let columns =
            [("id", "integer"), ("place", "geometry(Point,4326)")].map(|(name, ty)| Column {
                name: name.into(),
                data_type: Some(ty.into()),
            });
        let names: Vec<SharedString> = columns.iter().map(|c| c.name.clone().into()).collect();
        let rows = Rows::Loaded(vec![
            vec![
                Value::Int(1),
                Value::Text("SRID=4326;POINT(106.8 -6.2)".into()),
            ],
            vec![Value::Int(2), Value::Null],
        ]);
        let request = ExportRequest {
            scope: "shown".into(),
            columns: vec![0, 1],
            options: ExportOptions {
                format: ExportFormat::GeoJson,
                ..ExportOptions::default()
            },
        };
        let (written, cancel) = (AtomicUsize::new(0), AtomicBool::new(false));
        let outcome = write_file(&path, request, &columns, &names, rows, &written, &cancel);
        assert_eq!(outcome, Ok((ExportStatus::Done, 2)));
        let text = std::fs::read_to_string(&path).unwrap();
        let read = kagi_core::read_geojson(&text).expect("valid GeoJSON");
        assert_eq!(read.properties, ["id"]);
        assert_eq!(
            read.rows[0].geometry.as_deref(),
            Some("SRID=4326;POINT(106.8 -6.2)")
        );
        assert_eq!(read.rows[1].geometry, None);

        let rows = Rows::Loaded(vec![vec![
            Value::Int(1),
            Value::Text("SRID=3857;POINT(11880000 -690000)".into()),
        ]]);
        let request = ExportRequest {
            scope: "shown".into(),
            columns: vec![0, 1],
            options: ExportOptions {
                format: ExportFormat::GeoJson,
                ..ExportOptions::default()
            },
        };
        let outcome = write_file(&path, request, &columns, &names, rows, &written, &cancel);
        assert!(outcome.is_err_and(|why| why.contains("SRID 3857")));
        assert!(!path.exists());
    }

    #[test]
    fn a_table_is_read_a_page_at_a_time_in_key_order() {
        let dir = tempfile::tempdir().unwrap();
        let (session, def) = table(dir.path());
        let browse = Browse {
            filters: vec![vec![(
                "id".into(),
                kagi_core::Filter::Compare(kagi_core::CompareOp::Ge, "1".into()),
            )]],
            ..Browse::default()
        };
        let rows = Rows::Table(Box::new((session, browse.request(Some("main"), &def, 2))));
        let path = dir.path().join("t.csv");
        let outcome = export(&path, request(ExportFormat::Csv), rows, false);
        assert_eq!(outcome, Ok((ExportStatus::Done, 5)));
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            text,
            "id,code,n\n1,007,1.5\n2,\"a,b\",\n3,x,3\n4,y,4\n5,z,5\n"
        );
    }

    #[test]
    fn json_keeps_text_that_reads_as_a_number_a_string() {
        let dir = tempfile::tempdir().unwrap();
        let (session, def) = table(dir.path());
        let page = session
            .browse_blocking(&Browse::default().request(Some("main"), &def, 10))
            .unwrap();
        let path = dir.path().join("t.json");
        let rows = Rows::Loaded(page.rows[..1].to_vec());
        export(&path, request(ExportFormat::Json), rows, false).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.contains(r#"{"id": 1, "code": "007", "n": 1.5}"#),
            "{text}"
        );
    }

    #[test]
    fn a_table_page_exports_as_markdown_and_as_a_picture() {
        let dir = tempfile::tempdir().unwrap();
        let (session, def) = table(dir.path());
        let page = session
            .browse_blocking(&Browse::default().request(Some("main"), &def, 10))
            .unwrap();
        let path = dir.path().join("t.md");
        let rows = Rows::Loaded(page.rows[..2].to_vec());
        export(&path, request(ExportFormat::Markdown), rows, false).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "| id | code | n |\n| ---: | --- | ---: |\n| 1 | 007 | 1.5 |\n| 2 | a,b |  |\n"
        );
        let path = dir.path().join("t.svg");
        let rows = Rows::Loaded(page.rows[..2].to_vec());
        export(&path, request(ExportFormat::Svg), rows, false).unwrap();
        let svg = std::fs::read_to_string(&path).unwrap();
        assert!(svg.starts_with("<svg") && svg.contains(">007<"), "{svg}");
    }

    #[test]
    fn a_table_exports_as_an_excel_workbook() {
        use std::io::Read;
        let dir = tempfile::tempdir().unwrap();
        let (session, def) = table(dir.path());
        let rows = Rows::Table(Box::new((
            session,
            Browse::default().request(Some("main"), &def, 2),
        )));
        let path = dir.path().join("t.xlsx");
        let outcome = export(&path, request(ExportFormat::Excel), rows, false);
        assert_eq!(outcome, Ok((ExportStatus::Done, 5)));
        let mut workbook = zip::ZipArchive::new(File::open(&path).unwrap()).unwrap();
        assert!(workbook.by_name("xl/workbook.xml").is_ok());
        let mut sheet = String::new();
        workbook
            .by_name("xl/worksheets/sheet1.xml")
            .unwrap()
            .read_to_string(&mut sheet)
            .unwrap();
        assert_eq!(sheet.matches("<row>").count(), 6, "{sheet}");
        assert!(sheet.contains(">007</t>"), "{sheet}");
        assert!(sheet.contains("<v>1.5</v>"), "{sheet}");
        assert!(sheet.contains("a,b</t></is></c><c/>"), "{sheet}");
        assert!(sheet.ends_with("</worksheet>"));
    }

    #[test]
    fn a_cancelled_export_leaves_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.csv");
        let rows = Rows::Loaded(vec![vec![Value::Int(1)]]);
        let outcome = export(&path, request(ExportFormat::Csv), rows, true);
        assert_eq!(outcome, Ok((ExportStatus::Cancelled, 0)));
        assert!(!path.exists());
    }
}
