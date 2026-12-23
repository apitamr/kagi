//! Comparing a table's rows on both sides, matched by the source's primary key.

use gpui::{App, SharedString, Task};
use kagi_core::{BrowseRequest, Dialect, Error, ResultSet, TableDef};
use ui::{NULL_CELL, Quoting, ResultSet as RowSet, ScriptOptions};

use super::CompareSide;

/// Rows read at most a side: more is refused, as a cut would report the rest as added or removed.
pub(super) const MAX_ROWS: usize = 10_000;

/// The tables of `namespace` in `side` with a primary key, which rows are matched by.
pub(super) fn keyed_tables(side: &CompareSide, namespace: &str, cx: &App) -> Vec<String> {
    side.catalog
        .read(cx)
        .namespaces
        .iter()
        .find(|ns| ns.name == namespace)
        .map_or_default(|ns| {
            ns.base_tables()
                .filter(|table| table.columns.iter().any(|c| c.primary_key))
                .map(|table| table.name.clone())
                .collect()
        })
}

/// `table` of `namespace` in `side`, as its catalog has it.
pub(super) fn table(
    side: &CompareSide,
    namespace: &str,
    table: &str,
    cx: &App,
) -> Option<TableDef> {
    side.catalog
        .read(cx)
        .namespaces
        .iter()
        .find(|ns| ns.name == namespace)?
        .tables
        .iter()
        .find(|t| t.name == table)
        .cloned()
}

/// Reads every row of `table`; refused past [`MAX_ROWS`].
pub(super) fn read(
    side: &CompareSide,
    namespace: &str,
    table: TableDef,
    cx: &App,
) -> Task<Result<RowSet, SharedString>> {
    let name = table.name.clone();
    let read = side.session.browse(
        BrowseRequest {
            namespace: Some(namespace.to_owned()),
            table,
            sort: Vec::new(),
            filters: Vec::new(),
            offset: 0,
            limit: MAX_ROWS,
        },
        cx,
    );
    cx.background_executor().spawn(async move {
        let (result, _) = read
            .await
            .map_err(|error: Error| SharedString::from(error.to_string()))?;
        // A page asks one row more than it shows: that row says there are more.
        if result.rows.len() > MAX_ROWS {
            return Err(
                format!("{name} has more than {MAX_ROWS} rows, more than Compare reads.").into(),
            );
        }
        Ok(row_set(&result))
    })
}

fn row_set(result: &ResultSet) -> RowSet {
    RowSet::new(
        result
            .columns
            .iter()
            .map(|column| SharedString::from(column.name.clone()))
            .collect(),
        result
            .rows
            .iter()
            .map(|row| {
                row.iter()
                    .map(|value| {
                        value
                            .export_text()
                            .map_or_else(|| NULL_CELL.into(), |text| text.into_owned().into())
                    })
                    .collect()
            })
            .collect(),
    )
}

/// How the target's statements name `namespace.table`.
pub(super) fn script_options(dialect: Dialect, namespace: &str, table: &str) -> ScriptOptions {
    let quoting = match dialect {
        Dialect::Mysql | Dialect::Clickhouse => Quoting::Backtick,
        Dialect::Sqlserver => Quoting::Bracket,
        Dialect::Postgres | Dialect::Sqlite | Dialect::Duckdb | Dialect::Trino => Quoting::Double,
    };
    ScriptOptions {
        quoting,
        ..ScriptOptions::new(format!("{namespace}.{table}"))
    }
}
