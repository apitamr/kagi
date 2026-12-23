//! The documents scenes' connection: the snapshot's file, its pages as MongoDB documents.

use gpui::{AnyWindowHandle, Entity, HeadlessAppContext};
use kagi_core::{
    BrowseRequest, Canceller, Catalog, EditTarget, QueryRequest, ResultSet, RowChange, Session,
    TableStructure, column_kinds, row_json,
};

use super::{LiveSession, Result, Workspace, open_workspace, saved_profiles};

struct AsDocuments(Box<dyn Session>);

impl Session for AsDocuments {
    fn canceller(&self) -> std::sync::Arc<dyn Canceller> {
        self.0.canceller()
    }
    fn catalog(&mut self) -> kagi_core::Result<Catalog> {
        self.0.catalog()
    }
    fn structure(
        &mut self,
        namespace: Option<&str>,
        table: &str,
    ) -> kagi_core::Result<TableStructure> {
        self.0.structure(namespace, table)
    }
    fn execute(&mut self, request: &QueryRequest) -> kagi_core::Result<ResultSet> {
        self.0.execute(request)
    }
    fn browse(&mut self, request: &BrowseRequest) -> kagi_core::Result<ResultSet> {
        let mut page = self.0.browse(request)?;
        let kinds = column_kinds(&page.columns, &page.rows);
        let documents = page
            .rows
            .iter()
            .enumerate()
            .map(|(at, row)| {
                let texts: Vec<_> = row.iter().map(kagi_core::Value::export_text).collect();
                let cells: Vec<Option<&str>> = texts.iter().map(Option::as_deref).collect();
                let fields = row_json(&page.columns, &kinds, &cells);
                let id = format!(r#""_id":{{"$oid":"6650a1f3c2b4e8d91f0c{at:04x}"}}"#);
                match fields.strip_prefix('{') {
                    Some(rest) if rest.trim() != "}" => format!("{{{id},{rest}"),
                    _ => format!("{{{id}}}"),
                }
            })
            .collect();
        page.documents = Some(documents);
        Ok(page)
    }
    fn count(&mut self, request: &BrowseRequest) -> kagi_core::Result<u64> {
        self.0.count(request)
    }
    fn apply(&mut self, target: &EditTarget, changes: &[RowChange]) -> kagi_core::Result<u64> {
        self.0.apply(target, changes)
    }
}

/// A workspace window on `database` whose pages are documents.
pub fn open(
    cx: &mut HeadlessAppContext,
    database: &std::path::Path,
) -> Result<(AnyWindowHandle, Entity<Workspace>)> {
    let saved = saved_profiles(database);
    let profile = saved.first().ok_or("no profile")?.clone();
    let driver = kagi_drivers::driver_for(kagi_core::Engine::Sqlite).ok_or("no SQLite driver")?;
    let mut session = driver.connect(&profile, None)?;
    let catalog = session.catalog()?;
    let front = profile.id.clone();
    let connected = vec![(
        profile.clone(),
        LiveSession::new(Box::new(AsDocuments(session))),
        catalog,
        None,
    )];
    open_workspace(cx, vec![profile], connected, &front, false)
}
