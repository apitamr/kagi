//! Comparing the two schemas' tables, and the SQL that brings the target's in line.

use std::collections::BTreeMap;

use gpui::{App, Context, SharedString, Task};
use kagi_core::{SchemaTables, compare_schemas, schema_text, sync_script};
use ui::prelude::*;

use super::{CompareSide, CompareTab, Mode, Outcome};

/// A bigger schema is refused rather than cut: a cut would misreport the rest.
const MAX_TABLES: usize = 300;

impl CompareTab {
    /// Reads both schemas' tables and diffs them.
    pub(super) fn compare_schemas(
        &mut self,
        target: CompareSide,
        target_namespace: String,
        cx: &mut Context<Self>,
    ) {
        let reads = read_side(&self.source, &self.source_namespace, cx)
            .and_then(|source| Ok((source, read_side(&target, &target_namespace, cx)?)));
        let (source_read, target_read) = match reads {
            Ok(reads) => reads,
            Err(tables) => {
                self.outcome = Outcome::Refused(
                    format!(
                        "A schema of {tables} tables is more than Compare reads ({MAX_TABLES})."
                    )
                    .into(),
                );
                cx.notify();
                return;
            }
        };
        let source_dialect = self.source.dialect;
        let titles = (
            SharedString::from(format!("{} \u{b7} {target_namespace} (now)", target.label)),
            SharedString::from(format!(
                "{} \u{b7} {} (in line)",
                self.source.label, self.source_namespace
            )),
        );
        let dialect = target.dialect;
        self.outcome = Outcome::Loading;
        cx.notify();
        self.load = Some(cx.spawn(async move |this, cx| {
            let (source, source_unreadable) = source_read.await;
            let (target, target_unreadable) = target_read.await;
            // Diffed off the UI thread: two big schemas take a moment.
            let (differing, script, old, new) = cx
                .background_executor()
                .spawn(async move {
                    let diffs = compare_schemas(&source, &target);
                    let script = dialect.map_or_else(String::new, |dialect| {
                        sync_script(
                            dialect,
                            source_dialect,
                            Some(&target_namespace),
                            &diffs,
                            &source,
                            &target,
                        )
                    });
                    (
                        diffs.len(),
                        script,
                        schema_text(&target),
                        schema_text(&source),
                    )
                })
                .await;
            this.update(cx, |this, cx| {
                this.diff = cx.new(|cx| {
                    DiffView::new(cx)
                        .titles(titles.0.clone(), titles.1.clone())
                        .texts(&old, &new)
                });
                this.outcome = Outcome::Done {
                    mode: Mode::Schema,
                    differing,
                    script: script.into(),
                    unreadable: source_unreadable + target_unreadable,
                };
                cx.notify();
            })
            .ok();
        }));
    }
}

/// The structures by name and how many couldn't be read; past [`MAX_TABLES`], how many it has.
fn read_side(
    side: &CompareSide,
    namespace: &str,
    cx: &App,
) -> Result<Task<(SchemaTables, usize)>, usize> {
    let names: Vec<String> = side
        .catalog
        .read(cx)
        .namespaces
        .iter()
        .find(|ns| ns.name == namespace)
        .map_or_default(|ns| ns.base_tables().map(|table| table.name.clone()).collect());
    if names.len() > MAX_TABLES {
        return Err(names.len());
    }
    let read = side
        .session
        .structures(Some(namespace.to_owned()), names.clone(), cx);
    Ok(cx.background_executor().spawn(async move {
        let structures = read.await;
        let mut tables = BTreeMap::new();
        let mut unreadable = 0;
        for (name, structure) in names.into_iter().zip(structures) {
            match structure {
                Ok(structure) => {
                    tables.insert(name, structure);
                }
                Err(_) => unreadable += 1,
            }
        }
        (tables, unreadable)
    }))
}
