//! What a grid's selected cells add up to, for the status bar.

use crate::grouped;

/// A selection's cells, summed up.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SelectionSummary {
    /// Cells selected, NULL ones included.
    pub cells: usize,
    /// Of them, those holding a number.
    pub numbers: usize,
    /// The numbers' sum.
    pub sum: f64,
    /// The least number.
    pub min: f64,
    /// The greatest number.
    pub max: f64,
}

impl SelectionSummary {
    /// Sums up `cells`, each its text, `None` for NULL.
    #[must_use]
    pub fn of<'a>(cells: impl IntoIterator<Item = Option<&'a str>>) -> Self {
        let mut summary = Self {
            min: f64::INFINITY,
            max: f64::NEG_INFINITY,
            ..Self::default()
        };
        for cell in cells {
            summary.cells += 1;
            let Some(n) = cell
                .and_then(|text| text.trim().parse::<f64>().ok())
                .filter(|n| n.is_finite())
            else {
                continue;
            };
            summary.numbers += 1;
            summary.sum += n;
            summary.min = summary.min.min(n);
            summary.max = summary.max.max(n);
        }
        summary
    }

    /// The line for the status bar; `None` for one cell or none.
    #[must_use]
    pub fn label(&self) -> Option<String> {
        if self.cells < 2 {
            return None;
        }
        let cells = format!("{} cells", grouped(self.cells as u64));
        if self.numbers == 0 {
            return Some(cells);
        }
        let range = format!("min {} \u{b7} max {}", number(self.min), number(self.max));
        // Past f64's range the sum says nothing; the bounds still do.
        if !self.sum.is_finite() {
            return Some(format!("{cells} \u{b7} {range}"));
        }
        let avg = self.sum / self.numbers as f64;
        Some(format!(
            "{cells} \u{b7} sum {} \u{b7} avg {} \u{b7} {range}",
            number(self.sum),
            number(avg),
        ))
    }
}

fn number(n: f64) -> String {
    crate::data::query::readable(n, 4)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_summed_and_the_rest_counted() {
        let summary = SelectionSummary::of([Some("1"), Some(" 3 "), None, Some("x"), Some("2.5")]);
        assert_eq!((summary.cells, summary.numbers), (5, 3));
        assert_eq!(
            summary.label().as_deref(),
            Some("5 cells \u{b7} sum 6.5 \u{b7} avg 2.1667 \u{b7} min 1 \u{b7} max 3")
        );
        assert_eq!(
            SelectionSummary::of([Some("a"), None]).label().as_deref(),
            Some("2 cells"),
            "no numbers"
        );
        assert_eq!(SelectionSummary::of([Some("5")]).label(), None, "one cell");
        assert_eq!(SelectionSummary::of([]).label(), None);
        assert_eq!(
            SelectionSummary::of([Some("inf"), Some("NaN")]).numbers,
            0,
            "words, not numbers"
        );
    }

    #[test]
    fn a_sum_past_the_range_is_left_out() {
        let label = SelectionSummary::of([Some("1e308"), Some("1e308")]).label();
        assert_eq!(
            label.as_deref(),
            Some("2 cells \u{b7} min 1e308 \u{b7} max 1e308")
        );
    }

    #[test]
    fn big_and_negative_numbers_read_well() {
        let summary = SelectionSummary::of([Some("1500000"), Some("-2500000.25")]);
        assert_eq!(
            summary.label().as_deref(),
            Some(
                "2 cells \u{b7} sum -1,000,000.25 \u{b7} avg -500,000.125 \u{b7} min -2,500,000.25 \u{b7} max 1,500,000"
            )
        );
    }
}
