//! SQL Server's estimated plan: a `ShowPlanXML` document, a child `RelOp` nested inside its parent's operator element.

use roxmltree::{Document, Node};

use super::{PlanStep, detail, one_statement};
use crate::{ResultSet, Value};

/// The setting that makes the next batch answer with its plan.
pub const SHOWPLAN_ON: &str = "SET SHOWPLAN_XML ON";

/// The statement that turns it off again, after the plan is read.
pub const SHOWPLAN_OFF: &str = "SET SHOWPLAN_XML OFF";

/// Sent as one batch the server refuses it whole, so the statement never runs by mistake.
pub(super) fn explain(statement: &str) -> String {
    format!("{SHOWPLAN_ON};\n{statement}")
}

/// The statement in `text` when it is `explain`'s; anything else is sent as typed.
#[must_use]
pub fn showplan_statement(text: &str) -> Option<&str> {
    let rest = after(text.trim_start(), SHOWPLAN_ON)?.trim_start();
    let statement = one_statement(rest.strip_prefix(';').unwrap_or(rest)).ok()?;
    (!statement.is_empty() && after(statement, "SET SHOWPLAN").is_none()).then_some(statement)
}

fn after<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &text[prefix.len()..])
}

/// The plan document in the answer: the first text cell that is one.
pub(super) fn read(result: &ResultSet) -> Vec<PlanStep> {
    result
        .rows
        .iter()
        .flatten()
        .find_map(|value| match value {
            Value::Text(text) => {
                let doc = Document::parse(text).ok()?;
                is(doc.root_element(), "ShowPlanXML").then(|| steps(&doc))
            }
            _ => None,
        })
        .unwrap_or_default()
}

fn steps(doc: &Document) -> Vec<PlanStep> {
    doc.descendants()
        .filter(|node| is(*node, "QueryPlan"))
        .filter_map(|plan| plan.children().find(|n| is(*n, "RelOp")))
        .map(step)
        .collect()
}

fn step(op: Node) -> PlanStep {
    let physical = op.attribute("PhysicalOp").unwrap_or("Step");
    let mut label = physical.to_owned();
    let (own, feeds) = split(op);
    if let Some(object) = own.iter().find(|n| is(**n, "Object")) {
        let name = |key| object.attribute(key).map(unbracket);
        if let Some(table) = name("Table") {
            label.push_str(" on ");
            label.push_str(&table);
            if let Some(alias) = name("Alias").filter(|alias| *alias != table) {
                label.push(' ');
                label.push_str(&alias);
            }
        }
        if let Some(index) = name("Index") {
            label.push_str(" using ");
            label.push_str(&index);
        }
    }
    let mut parts = Vec::new();
    if let Some(logical) = op.attribute("LogicalOp").filter(|l| *l != physical) {
        parts.push(logical.to_owned());
    }
    parts.extend(own.iter().filter_map(|node| part(*node)));
    PlanStep {
        label,
        detail: detail(parts),
        cost: number(op, "EstimatedTotalSubtreeCost"),
        rows: number(op, "EstimateRows")
            .filter(|rows| *rows >= 0.0)
            .map(|rows| rows.round() as u64),
        time: None,
        children: feeds.into_iter().map(step).collect(),
    }
}

fn part(node: Node) -> Option<String> {
    let name = node.tag_name().name();
    match name {
        "SeekPredicateNew" | "SeekPredicate" => {
            let ranges: Vec<String> = node
                .descendants()
                .filter(|n| {
                    ["Prefix", "StartRange", "EndRange"]
                        .iter()
                        .any(|r| is(*n, r))
                })
                .filter_map(range)
                .collect();
            (!ranges.is_empty()).then(|| format!("Seek: {}", ranges.join(" AND ")))
        }
        "Predicate" => labelled("Filter", scalar(node)),
        "ProbeResidual" | "Residual" => labelled("Residual", scalar(node)),
        "OrderBy" => listed("Order by", &columns(node)),
        "GroupBy" => listed("Group by", &columns(node)),
        _ => None,
    }
}

fn labelled(label: &str, text: Option<String>) -> Option<String> {
    text.map(|text| format!("{label}: {text}"))
}

fn listed(label: &str, items: &[String]) -> Option<String> {
    (!items.is_empty()).then(|| format!("{label}: {}", items.join(", ")))
}

fn range(node: Node) -> Option<String> {
    let op = match node.attribute("ScanType")? {
        "EQ" => "=",
        "GT" => ">",
        "GE" => ">=",
        "LT" => "<",
        "LE" => "<=",
        other => other,
    };
    let columns = node
        .children()
        .find(|n| is(*n, "RangeColumns"))
        .map(columns)?;
    let values: Vec<String> = node
        .children()
        .find(|n| is(*n, "RangeExpressions"))?
        .children()
        .filter(|n| is(*n, "ScalarOperator"))
        .filter_map(|n| n.attribute("ScalarString"))
        .map(tidy)
        .collect();
    let compared: Vec<String> = columns
        .iter()
        .zip(&values)
        .map(|(column, value)| format!("{column} {op} {value}"))
        .collect();
    (!compared.is_empty()).then(|| compared.join(" AND "))
}

fn columns(node: Node) -> Vec<String> {
    node.descendants()
        .filter(|n| is(*n, "ColumnReference"))
        .filter_map(|n| n.attribute("Column"))
        .map(unbracket)
        .collect()
}

fn scalar(node: Node) -> Option<String> {
    node.children()
        .find(|n| is(*n, "ScalarOperator"))?
        .attribute("ScalarString")
        .map(tidy)
}

/// `[db].[dbo].[orders].[total] as [o].[total]>(5)` as `o.total>(5)`; quoted text is left alone.
fn tidy(expression: &str) -> String {
    let mut out = String::new();
    let mut rest = expression;
    while let Some(at) = rest.find(['[', '\'']) {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        if rest.starts_with('\'') {
            // To the closing quote ('' inside stays as two quotes in a row).
            let end = rest[1..].find('\'').map_or(rest.len(), |end| end + 2);
            out.push_str(&rest[..end]);
            rest = &rest[end..];
            continue;
        }
        let mut names = Vec::new();
        while let Some(end) = rest.strip_prefix('[').and_then(closing) {
            names.push(&rest[1..=end]);
            rest = &rest[end + 2..];
            if !rest.starts_with(".[") {
                break;
            }
            rest = &rest[1..];
        }
        if names.is_empty() {
            // A `[` that opens no name.
            out.push('[');
            rest = &rest[1..];
            continue;
        }
        // The alias after `as` names it better.
        if rest.starts_with(" as [") {
            rest = &rest[" as ".len()..];
            continue;
        }
        let shown: Vec<String> = names[names.len().saturating_sub(2)..]
            .iter()
            .map(|name| bracketed_if_needed(name))
            .collect();
        out.push_str(&shown.join("."));
    }
    out.push_str(rest);
    out
}

/// `op`'s own elements, and the nearest `RelOp`s that feed it.
fn split<'a, 'i>(op: Node<'a, 'i>) -> (Vec<Node<'a, 'i>>, Vec<Node<'a, 'i>>) {
    fn walk<'a, 'i>(
        node: Node<'a, 'i>,
        own: &mut Vec<Node<'a, 'i>>,
        feeds: &mut Vec<Node<'a, 'i>>,
    ) {
        for child in node.children().filter(Node::is_element) {
            if is(child, "RelOp") {
                feeds.push(child);
            } else {
                own.push(child);
                walk(child, own, feeds);
            }
        }
    }
    let (mut own, mut feeds) = (Vec::new(), Vec::new());
    walk(op, &mut own, &mut feeds);
    (own, feeds)
}

fn number(node: Node, key: &str) -> Option<f64> {
    node.attribute(key)?
        .trim()
        .parse()
        .ok()
        .filter(|n: &f64| n.is_finite())
}

fn bracketed_if_needed(name: &str) -> String {
    if !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_') {
        name.to_owned()
    } else {
        format!("[{name}]")
    }
}

/// The first `]` not doubled, as `]]` is a `]` in a name.
fn closing(name: &str) -> Option<usize> {
    let mut at = 0;
    loop {
        at += name[at..].find(']')?;
        if name[at + 1..].starts_with(']') {
            at += 2;
        } else {
            return Some(at);
        }
    }
}

fn unbracket(name: &str) -> String {
    name.strip_prefix('[')
        .and_then(|name| name.strip_suffix(']'))
        .unwrap_or(name)
        .replace("]]", "]")
}

fn is(node: Node, name: &str) -> bool {
    node.is_element() && node.tag_name().name() == name
}
