//! Charting a query's rows: the category column, the numeric series and the kind of chart, from [`column_kinds`].

use crate::{Column, ExportKind, Value, column_kinds};

/// The most categories a line or bar chart draws: the result's first rows.
pub const CHART_ROWS: usize = 500;

/// The most slices a pie chart draws; the smaller ones beyond join "Other".
pub const PIE_SLICES: usize = 12;

/// What a chart draws its values as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChartKind {
    /// Lines through the values, for an ordered axis such as dates.
    Line,
    /// A bar per category.
    Bar,
    /// One series as slices of a whole.
    Pie,
    /// A single value, written large.
    Number,
}

impl ChartKind {
    /// Every kind, in the order a picker lists them.
    pub const ALL: [Self; 4] = [Self::Bar, Self::Line, Self::Pie, Self::Number];

    /// Its name in the picker.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Line => "Line",
            Self::Bar => "Bar",
            Self::Pie => "Pie",
            Self::Number => "Number",
        }
    }
}

/// How a result is charted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChartPlan {
    /// The column whose values label the categories; `None` numbers them.
    pub category: Option<usize>,
    /// The numeric columns drawn, a series each.
    pub series: Vec<usize>,
    /// The kind offered first.
    pub kind: ChartKind,
}

/**
 * A plan for charting `rows` of `columns`; `None` without rows or a numeric column. The first text
 * column with values labels the categories, else a numeric first one before others; key columns
 * (`id`, `…_id`) aren't drawn while another number is.
 */
#[must_use]
pub fn chart_plan(columns: &[Column], rows: &[Vec<Value>]) -> Option<ChartPlan> {
    if rows.is_empty() {
        return None;
    }
    let kinds = column_kinds(columns, rows);
    let numeric: Vec<usize> = (0..columns.len())
        .filter(|&ix| kinds.get(ix) == Some(&ExportKind::Number))
        .collect();
    // A column of only NULLs reads as text, but labels nothing.
    let filled = |ix: usize| {
        rows.iter()
            .any(|row| !matches!(row.get(ix), Some(Value::Null) | None))
    };
    let mut category =
        (0..columns.len()).find(|&ix| kinds.get(ix) == Some(&ExportKind::Text) && filled(ix));
    let mut series = numeric.clone();
    if category.is_none() && numeric.len() > 1 && numeric.first() == Some(&0) {
        category = Some(0);
        series.remove(0);
    }
    let measures: Vec<usize> = series
        .iter()
        .copied()
        .filter(|&ix| !is_key(&columns[ix].name))
        .collect();
    if !measures.is_empty() {
        series = measures;
    }
    if series.is_empty() {
        return None;
    }
    let kind = if rows.len() == 1 && series.len() == 1 {
        ChartKind::Number
    } else if category.is_some_and(|ix| dates(rows, ix)) {
        ChartKind::Line
    } else {
        ChartKind::Bar
    };
    Some(ChartPlan {
        category,
        series,
        kind,
    })
}

/// What a chart draws: a label per category and each series' values.
#[derive(Debug, Clone, PartialEq)]
pub struct ChartData {
    /// The categories, in row order.
    pub categories: Vec<String>,
    /// Each series' name and its value per category (NULL and non-numbers as 0).
    pub series: Vec<(String, Vec<f64>)>,
}

impl ChartPlan {
    /// What `kind` draws from the first [`CHART_ROWS`] `rows`; a pie is the first series' positive values, [`PIE_SLICES`] at most.
    #[must_use]
    pub fn data(&self, kind: ChartKind, columns: &[Column], rows: &[Vec<Value>]) -> ChartData {
        let label = |row_ix: usize, row: &[Value]| match self.category {
            Some(ix) => row
                .get(ix)
                .and_then(Value::export_text)
                .map_or_else(|| "NULL".to_owned(), std::borrow::Cow::into_owned),
            None => (row_ix + 1).to_string(),
        };
        let shown = &rows[..rows.len().min(CHART_ROWS)];
        let categories: Vec<String> = shown
            .iter()
            .enumerate()
            .map(|(ix, row)| label(ix, row))
            .collect();
        let values = |column: usize, rows: &[Vec<Value>]| -> Vec<f64> {
            rows.iter()
                .map(|row| row.get(column).map_or(0.0, number))
                .collect()
        };
        let name = |ix: usize| columns.get(ix).map_or_else(String::new, |c| c.name.clone());
        if kind != ChartKind::Pie {
            return ChartData {
                categories,
                series: self
                    .series
                    .iter()
                    .map(|&ix| (name(ix), values(ix, shown)))
                    .collect(),
            };
        }
        let Some(&first) = self.series.first() else {
            return ChartData {
                categories: Vec::new(),
                series: Vec::new(),
            };
        };
        let mut slices: Vec<(String, f64)> = shown
            .iter()
            .enumerate()
            .map(|(ix, row)| (label(ix, row), row.get(first).map_or(0.0, number)))
            .filter(|(_, value)| *value > 0.0)
            .collect();
        slices.sort_by(|a, b| b.1.total_cmp(&a.1));
        if slices.len() > PIE_SLICES {
            let rest: f64 = slices.drain(PIE_SLICES - 1..).map(|(_, v)| v).sum();
            slices.push(("Other".into(), rest));
        }
        let (categories, values) = slices.into_iter().unzip();
        ChartData {
            categories,
            series: vec![(name(first), values)],
        }
    }
}

/// `value` for a person: thousands grouped, at most two decimals (`1,234.5`, `-0.25`).
#[must_use]
pub fn format_chart_number(value: f64) -> String {
    crate::data::query::readable(value, 2)
}

fn number(value: &Value) -> f64 {
    match value {
        // Charted, not stored: past 2^53 a few units' rounding can't show.
        #[allow(clippy::cast_precision_loss)]
        Value::Int(n) => *n as f64,
        Value::Float(f) if f.is_finite() => *f,
        Value::Text(text) => text
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|f| f.is_finite())
            .unwrap_or(0.0),
        _ => 0.0,
    }
}

/// Whether `name` is a key's (`id`, `user_id`), counted rather than measured.
fn is_key(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name == "id" || name.ends_with("_id")
}

/// Whether column `ix`'s values all start with a date, so the categories are ordered in time.
fn dates(rows: &[Vec<Value>], ix: usize) -> bool {
    let mut texts = rows.iter().filter_map(|row| match row.get(ix) {
        Some(Value::Text(text)) => Some(text.as_str()),
        _ => None,
    });
    let is_date = |text: &str| {
        let b = text.as_bytes();
        b.len() >= 10
            && b[..4].iter().all(u8::is_ascii_digit)
            && b[4] == b'-'
            && b[5..7].iter().all(u8::is_ascii_digit)
            && b[7] == b'-'
            && b[8..10].iter().all(u8::is_ascii_digit)
    };
    texts.next().is_some_and(is_date) && texts.all(is_date)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn columns(names: &[(&str, Option<&str>)]) -> Vec<Column> {
        names
            .iter()
            .map(|(name, data_type)| Column {
                name: (*name).into(),
                data_type: data_type.map(Into::into),
            })
            .collect()
    }

    fn text(s: &str) -> Value {
        Value::Text(s.into())
    }

    #[test]
    fn a_text_column_labels_numbers_and_keys_are_left_out() {
        let cols = columns(&[
            ("id", None),
            ("city", None),
            ("sales", None),
            ("user_id", None),
        ]);
        let rows = vec![
            vec![
                Value::Int(1),
                text("Lima"),
                Value::Float(2.5),
                Value::Int(7),
            ],
            vec![Value::Int(2), text("Oslo"), Value::Int(4), Value::Int(8)],
        ];
        let plan = chart_plan(&cols, &rows).unwrap();
        assert_eq!(plan.category, Some(1));
        assert_eq!(plan.series, [2]);
        assert_eq!(plan.kind, ChartKind::Bar);
        let data = plan.data(ChartKind::Bar, &cols, &rows);
        assert_eq!(data.categories, ["Lima", "Oslo"]);
        assert_eq!(data.series, [("sales".to_owned(), vec![2.5, 4.0])]);
    }

    #[test]
    fn dates_make_a_line_and_one_number_is_a_number() {
        let cols = columns(&[("day", None), ("total", Some("numeric"))]);
        let rows = vec![
            vec![text("2026-10-01"), text("9.50")],
            vec![text("2026-10-02 10:00"), Value::Null],
        ];
        let plan = chart_plan(&cols, &rows).unwrap();
        assert_eq!(plan.kind, ChartKind::Line);
        let data = plan.data(ChartKind::Line, &cols, &rows);
        assert_eq!(
            data.series[0].1,
            [9.5, 0.0],
            "an exact decimal read, NULL as 0"
        );

        let count = columns(&[("count", None)]);
        let plan = chart_plan(&count, &[vec![Value::Int(42)]]).unwrap();
        assert_eq!((plan.kind, plan.category), (ChartKind::Number, None));
    }

    #[test]
    fn a_numeric_first_column_labels_when_others_follow() {
        let cols = columns(&[("year", None), ("revenue", None), ("cost", None)]);
        let rows = vec![vec![Value::Int(2025), Value::Int(10), Value::Int(4)]; 2];
        let plan = chart_plan(&cols, &rows).unwrap();
        assert_eq!((plan.category, plan.series.clone()), (Some(0), vec![1, 2]));
    }

    #[test]
    fn nothing_to_chart_without_numbers_or_rows() {
        let cols = columns(&[("name", None)]);
        assert_eq!(chart_plan(&cols, &[vec![text("ana")]]), None);
        assert_eq!(chart_plan(&[], &[]), None);
        let typed = columns(&[("total", Some("numeric"))]);
        assert_eq!(chart_plan(&typed, &[]), None, "no rows, no chart");
    }

    #[test]
    fn an_empty_text_column_labels_nothing() {
        let cols = columns(&[("middle", None), ("name", None), ("score", None)]);
        let rows = vec![
            vec![Value::Null, text("ana"), Value::Int(3)],
            vec![Value::Null, text("bo"), Value::Int(5)],
        ];
        assert_eq!(chart_plan(&cols, &rows).unwrap().category, Some(1));
    }

    #[test]
    fn a_pie_keeps_the_largest_slices_and_the_rest_is_other() {
        let cols = columns(&[("name", None), ("n", None)]);
        let rows: Vec<Vec<Value>> = (0..20)
            .map(|i| vec![text(&format!("t{i}")), Value::Int(i)])
            .collect();
        let plan = chart_plan(&cols, &rows).unwrap();
        let data = plan.data(ChartKind::Pie, &cols, &rows);
        assert_eq!(data.categories.len(), PIE_SLICES);
        assert_eq!(data.categories[0], "t19");
        assert_eq!(data.categories.last().map(String::as_str), Some("Other"));
        let total: f64 = data.series[0].1.iter().sum();
        assert!(
            (total - 190.0).abs() < 1e-9,
            "every value is in a slice: {total}"
        );
    }

    #[test]
    fn numbers_are_grouped_and_rounded_to_two_places() {
        assert_eq!(format_chart_number(1_234_567.891), "1,234,567.89");
        assert_eq!(format_chart_number(-0.25), "-0.25");
        assert_eq!(format_chart_number(-0.001), "0");
        assert_eq!(format_chart_number(42.0), "42");
        assert_eq!(format_chart_number(999.999), "1,000");
        assert_eq!(format_chart_number(1e300), "1e300");
    }

    #[test]
    fn a_long_result_is_cut_for_lines_and_bars() {
        let cols = columns(&[("n", None), ("v", None)]);
        let rows: Vec<Vec<Value>> = (0..CHART_ROWS + 50)
            .map(|i| vec![Value::Int(i64::try_from(i).unwrap()), Value::Int(1)])
            .collect();
        let plan = chart_plan(&cols, &rows).unwrap();
        let data = plan.data(ChartKind::Bar, &cols, &rows);
        assert_eq!(data.categories.len(), CHART_ROWS);
    }
}
