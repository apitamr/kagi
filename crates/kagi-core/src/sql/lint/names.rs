//! Names a statement uses that the loaded schema lacks: tables and views, then columns.

use std::ops::{ControlFlow, Range};

use sqlparser::{
    ast::{
        Expr, Ident, ObjectName, ObjectNamePart, Query, Select, SelectItem, Spanned, Statement,
        TableFactor, Visit, Visitor,
    },
    tokenizer::Span,
};

use super::{Finding, Severity, offset};
use crate::{Catalog, Dialect, TableDef};

/// Columns every row has without the table naming them.
const PSEUDO_COLUMNS: &[&str] = &[
    "rowid", "_rowid_", "oid", "ctid", "xmin", "xmax", "cmin", "cmax", "tableoid",
];

/// Warnings for the names `statements` use that `schema` lacks; none while it holds nothing.
pub(super) fn check(
    statements: &[Statement],
    schema: &Catalog,
    dialect: Dialect,
    text: &str,
) -> Vec<Finding> {
    if schema.namespaces.iter().all(|n| n.tables.is_empty()) {
        return Vec::new();
    }
    let mut findings = Vec::new();
    for statement in statements {
        if !matches!(
            statement,
            Statement::Query(_)
                | Statement::Insert(_)
                | Statement::Update(_)
                | Statement::Delete(_)
        ) {
            continue;
        }
        let mut names = Names::default();
        let _ = statement.visit(&mut names);
        findings.extend(names.findings(schema, dialect, text));
    }
    findings
}

#[derive(Default)]
struct Names {
    relations: Vec<ObjectName>,
    aliases: Vec<(ObjectName, Ident)>,
    ctes: Vec<String>,
    /// Output columns' aliases, which `ORDER BY` and the like may use.
    outputs: Vec<String>,
    /// A subquery, table function or CTE: columns the schema doesn't hold.
    opaque: bool,
    columns: Vec<Expr>,
}

impl Visitor for Names {
    type Break = ();

    fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<()> {
        if let Some(with) = &query.with {
            self.opaque = true;
            self.ctes.extend(
                with.cte_tables
                    .iter()
                    .map(|cte| cte.alias.name.value.to_lowercase()),
            );
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_select(&mut self, select: &Select) -> ControlFlow<()> {
        self.outputs
            .extend(select.projection.iter().filter_map(|item| match item {
                SelectItem::ExprWithAlias { alias, .. } => Some(alias.value.to_lowercase()),
                _ => None,
            }));
        ControlFlow::Continue(())
    }

    fn pre_visit_relation(&mut self, relation: &ObjectName) -> ControlFlow<()> {
        self.relations.push(relation.clone());
        ControlFlow::Continue(())
    }

    fn pre_visit_table_factor(&mut self, factor: &TableFactor) -> ControlFlow<()> {
        match factor {
            TableFactor::Table {
                name,
                alias,
                args: None,
                ..
            } => {
                if let Some(alias) = alias {
                    self.aliases.push((name.clone(), alias.name.clone()));
                }
            }
            _ => self.opaque = true,
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_expr(&mut self, expr: &Expr) -> ControlFlow<()> {
        if matches!(expr, Expr::Identifier(_) | Expr::CompoundIdentifier(_)) {
            self.columns.push(expr.clone());
        }
        ControlFlow::Continue(())
    }
}

impl Names {
    fn findings(&self, schema: &Catalog, dialect: Dialect, text: &str) -> Vec<Finding> {
        let mut findings = Vec::new();
        let mut tables: Vec<(&TableDef, Vec<String>)> = Vec::new();
        let mut known = true;
        for relation in &self.relations {
            let parts = parts(relation);
            let Some(name) = parts.last() else {
                known = false;
                continue;
            };
            if self.ctes.contains(name) {
                continue;
            }
            let Some(table) = lookup(schema, &parts) else {
                known = false;
                if let Some(range) = range(text, relation.span()) {
                    findings.push(Finding {
                        range,
                        severity: Severity::Warning,
                        message: format!(
                            "No table or view \u{201c}{relation}\u{201d} in the schema last read"
                        ),
                    });
                }
                continue;
            };
            let mut called = vec![name.clone()];
            called.extend(
                self.aliases
                    .iter()
                    .filter(|(named, _)| named == relation)
                    .map(|(_, alias)| alias.value.to_lowercase()),
            );
            match tables.iter_mut().find(|(t, _)| std::ptr::eq(*t, table)) {
                Some((_, names)) => names.extend(called),
                None => tables.push((table, called)),
            }
        }
        let columns_known = tables.iter().all(|(t, _)| !t.columns.is_empty());
        if known && !self.opaque && columns_known && !tables.is_empty() {
            findings.extend(
                self.columns
                    .iter()
                    .filter_map(|expr| self.unknown_column(expr, &tables, dialect, text)),
            );
        }
        findings
    }

    fn unknown_column(
        &self,
        expr: &Expr,
        tables: &[(&TableDef, Vec<String>)],
        dialect: Dialect,
        text: &str,
    ) -> Option<Finding> {
        let has = |table: &TableDef, column: &str| {
            table
                .columns
                .iter()
                .any(|c| c.name.eq_ignore_ascii_case(column))
        };
        let (column, among): (&Ident, Vec<&TableDef>) = match expr {
            Expr::Identifier(ident) => {
                // MySQL reads "text" as a string, not a name.
                if dialect == Dialect::Mysql && ident.quote_style == Some('"') {
                    return None;
                }
                let name = ident.value.to_lowercase();
                let named = tables.iter().any(|(_, names)| names.contains(&name));
                if named || self.outputs.contains(&name) || PSEUDO_COLUMNS.contains(&name.as_str())
                {
                    return None;
                }
                (ident, tables.iter().map(|(t, _)| *t).collect())
            }
            // `t.column` or `schema.t.column`, where `t` is a table here.
            Expr::CompoundIdentifier(parts) if (2..=3).contains(&parts.len()) => {
                let (qualifier, column) = (&parts[parts.len() - 2], &parts[parts.len() - 1]);
                let qualifier = qualifier.value.to_lowercase();
                let (table, _) = tables
                    .iter()
                    .find(|(_, names)| names.contains(&qualifier))?;
                (column, vec![*table])
            }
            _ => return None,
        };
        if among.iter().any(|table| has(table, &column.value)) {
            return None;
        }
        let names: Vec<&str> = among.iter().take(3).map(|t| t.name.as_str()).collect();
        Some(Finding {
            range: range(text, column.span)?,
            severity: Severity::Warning,
            message: format!(
                "No column \u{201c}{}\u{201d} in {} (as last read)",
                column.value,
                names.join(", ")
            ),
        })
    }
}

/// Lowercased: the schema's names are matched ignoring case.
fn parts(name: &ObjectName) -> Vec<String> {
    name.0
        .iter()
        .filter_map(|part| match part {
            ObjectNamePart::Identifier(ident) => Some(ident.value.to_lowercase()),
            ObjectNamePart::Function(_) => None,
        })
        .collect()
}

/// `table` in any namespace, or `namespace.table` (`database.schema.table` by its last two).
fn lookup<'a>(schema: &'a Catalog, parts: &[String]) -> Option<&'a TableDef> {
    let (table, namespace) = match parts {
        [table] => (table, None),
        [.., namespace, table] => (table, Some(namespace)),
        [] => return None,
    };
    schema
        .namespaces
        .iter()
        .filter(|n| namespace.is_none_or(|ns| n.name.eq_ignore_ascii_case(ns)))
        .flat_map(|n| &n.tables)
        .find(|t| t.name.eq_ignore_ascii_case(table))
}

fn range(text: &str, span: Span) -> Option<Range<usize>> {
    let at = |l: sqlparser::tokenizer::Location| {
        offset(
            text,
            usize::try_from(l.line).ok()?,
            usize::try_from(l.column).ok()?,
        )
    };
    let (start, end) = (at(span.start)?, at(span.end)?);
    (start < end).then_some(start..end)
}
