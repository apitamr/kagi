//! Filtering, sorting and paging in the driver, for those that list their rows themselves.

use std::cmp::Ordering;

use kagi_core::{CompareOp, Direction, Error, Filter, Result, TableDef, Value};

/// Two cells' order, so every pair has one: NULL first, numbers as numbers, two kinds by their text.
pub(crate) fn compare(a: &Value, b: &Value) -> Ordering {
    match (a, b) {
        (Value::Null, Value::Null) => Ordering::Equal,
        (Value::Null, _) => Ordering::Less,
        (_, Value::Null) => Ordering::Greater,
        (Value::Int(a), Value::Int(b)) => a.cmp(b),
        #[allow(clippy::cast_precision_loss)] // Order only, never shown.
        (Value::Int(a), Value::Float(b)) => (*a as f64).total_cmp(b),
        #[allow(clippy::cast_precision_loss)]
        (Value::Float(a), Value::Int(b)) => a.total_cmp(&(*b as f64)),
        (Value::Float(a), Value::Float(b)) => a.total_cmp(b),
        (Value::Text(a), Value::Text(b)) => a.cmp(b),
        (Value::Bool(a), Value::Bool(b)) => a.cmp(b),
        (Value::Bytes(a), Value::Bytes(b)) => a.len().cmp(&b.len()).then_with(|| a.cmp(b)),
        (a, b) => a.export_text().cmp(&b.export_text()),
    }
}

/// `items` sorted by `keys`; items that tie on every key keep `tie`'s order.
pub(crate) fn sorted<T>(
    items: Vec<T>,
    keys: &[Direction],
    cells: impl Fn(&T) -> Vec<Value>,
    compare: fn(&Value, &Value) -> Ordering,
    tie: impl Fn(&T, &T) -> Ordering,
) -> Vec<T> {
    let mut keyed: Vec<(Vec<Value>, T)> =
        items.into_iter().map(|item| (cells(&item), item)).collect();
    keyed.sort_by(|(a_cells, a), (b_cells, b)| {
        a_cells
            .iter()
            .zip(b_cells)
            .zip(keys)
            .map(|((a, b), direction)| match direction {
                Direction::Ascending => compare(a, b),
                Direction::Descending => compare(a, b).reverse(),
            })
            .find(|order| order.is_ne())
            .unwrap_or(Ordering::Equal)
            .then_with(|| tie(a, b))
    });
    keyed.into_iter().map(|(_, item)| item).collect()
}

/// The page of `items` after `offset`, and whether another follows.
pub(crate) fn page<T>(items: Vec<T>, offset: usize, limit: usize) -> (Vec<T>, bool) {
    let more = items.len() > offset.saturating_add(limit);
    (items.into_iter().skip(offset).take(limit).collect(), more)
}

/**
 * Where column `name` is in `def`.
 *
 * # Errors
 * [`Error::Query`] when `def` has no such column.
 */
pub(crate) fn column_index(def: &TableDef, name: &str) -> Result<usize> {
    def.columns
        .iter()
        .position(|c| c.name == name)
        .ok_or_else(|| Error::Query(format!("{} has no column {name}", def.name)))
}

/// Whether cell `value` passes `filter`.
pub(crate) fn passes(value: &Value, filter: &Filter) -> bool {
    match (value, filter) {
        (Value::Null, Filter::IsNull) => true,
        (Value::Null, _) | (_, Filter::IsNull) => false,
        (Value::Bool(b), Filter::IsTrue) => *b,
        (Value::Bool(b), Filter::IsFalse) => !*b,
        (Value::Int(n), _) => number_passes(Some(*n), filter),
        (Value::Bytes(bytes), _) => text_passes(&String::from_utf8_lossy(bytes), filter),
        (value, _) => value
            .cell_text()
            .is_some_and(|text| text_passes(&text, filter)),
    }
}

/// Whether `text` passes `filter`, ignoring case except to compare.
pub(crate) fn text_passes(text: &str, filter: &Filter) -> bool {
    let lower = || text.to_lowercase();
    match filter {
        // An area is PostGIS's to check, never offered here.
        Filter::IsNull | Filter::IsTrue | Filter::IsFalse | Filter::InArea(_) => false,
        Filter::NotNull => true,
        Filter::Contains(t) => lower().contains(&t.to_lowercase()),
        Filter::NotContains(t) => !lower().contains(&t.to_lowercase()),
        Filter::StartsWith(t) => lower().starts_with(&t.to_lowercase()),
        Filter::EndsWith(t) => lower().ends_with(&t.to_lowercase()),
        Filter::Compare(op, t) => compares(text.cmp(t.as_str()), *op),
        Filter::Between(low, high) => text >= low.as_str() && text <= high.as_str(),
    }
}

/// Whether integer `n` (`None`: NULL) passes `filter`; a bound that isn't a number passes nothing.
pub(crate) fn number_passes(n: Option<i64>, filter: &Filter) -> bool {
    let parse = |text: &str| text.trim().parse::<i64>().ok();
    match (filter, n) {
        (Filter::IsNull, n) => n.is_none(),
        (_, None) => false,
        (Filter::Compare(op, value), Some(n)) => {
            parse(value).is_some_and(|value| compares(n.cmp(&value), *op))
        }
        (Filter::Between(low, high), Some(n)) => {
            parse(low).is_some_and(|low| n >= low) && parse(high).is_some_and(|high| n <= high)
        }
        (_, Some(n)) => text_passes(&n.to_string(), filter),
    }
}

/// Whether `order` (of a value against another) satisfies `op`.
pub(crate) fn compares(order: Ordering, op: CompareOp) -> bool {
    match op {
        CompareOp::Eq => order.is_eq(),
        CompareOp::Ne => order.is_ne(),
        CompareOp::Lt => order.is_lt(),
        CompareOp::Le => order.is_le(),
        CompareOp::Gt => order.is_gt(),
        CompareOp::Ge => order.is_ge(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorting_is_by_each_key_then_the_tie_and_pages_say_whether_more_follow() {
        let rows = vec![(1, "b"), (2, "a"), (1, "a")];
        let by_number = |a: &Value, b: &Value| match (a, b) {
            (Value::Int(a), Value::Int(b)) => a.cmp(b),
            _ => Ordering::Equal,
        };
        let sorted = sorted(
            rows,
            &[Direction::Descending],
            |(n, _)| vec![Value::Int(*n)],
            by_number,
            |a, b| a.1.cmp(b.1),
        );
        assert_eq!(sorted, [(2, "a"), (1, "a"), (1, "b")]);
        assert_eq!(page(sorted.clone(), 1, 1), (vec![(1, "a")], true));
        assert_eq!(page(sorted, 2, 5), (vec![(1, "b")], false));
        assert_eq!(page(vec![1], usize::MAX, 1), (Vec::new(), false));
    }

    #[test]
    fn every_pair_of_cells_has_an_order() {
        use Value::{Bool, Bytes, Float, Int, Null, Text};
        assert_eq!(compare(&Null, &Int(0)), Ordering::Less);
        assert_eq!(compare(&Int(2), &Float(1.5)), Ordering::Greater);
        assert_eq!(compare(&Bytes(vec![9]), &Bytes(vec![1, 1])), Ordering::Less);
        assert_eq!(compare(&Bytes(vec![1]), &Bytes(vec![2])), Ordering::Less);
        assert_eq!(
            compare(&Bool(true), &Text("false".into())),
            Ordering::Greater
        );
        assert_eq!(
            compare(&Text("a".into()), &Text("b".into())),
            Ordering::Less
        );
    }

    #[test]
    fn numbers_compare_as_numbers_and_match_as_digits() {
        let lt = |bound: &str| Filter::Compare(CompareOp::Lt, bound.into());
        assert!(number_passes(Some(9), &lt("10")));
        assert!(!number_passes(Some(9), &lt("x")), "not a number");
        assert!(number_passes(
            Some(10),
            &Filter::Between(" 1".into(), "10".into())
        ));
        assert!(number_passes(Some(2048), &Filter::StartsWith("20".into())));
        assert!(number_passes(None, &Filter::IsNull));
        assert!(!number_passes(None, &lt("10")));
        assert!(!number_passes(Some(1), &Filter::IsNull));
        assert!(number_passes(Some(1), &Filter::NotNull));
    }

    #[test]
    fn text_ignores_case_except_to_compare() {
        assert!(text_passes("README", &Filter::Contains("read".into())));
        assert!(!text_passes("README", &Filter::NotContains("me".into())));
        assert!(!text_passes(
            "b",
            &Filter::Compare(CompareOp::Lt, "B".into())
        ));
        assert!(text_passes("été", &Filter::StartsWith("ÉT".into())));
    }
}
