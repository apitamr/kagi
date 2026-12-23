//! Value scales and stacking: pure math, no GPUI.

use super::Stacking;

/// A value axis: its domain and the tick values on it, from `min` to `max`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Scale {
    pub min: f64,
    pub max: f64,
    pub ticks: Vec<f64>,
}

impl Scale {
    /**
     * A "nice" scale over `lo..=hi` with about `count` intervals. The
     * domain always holds zero (bars and areas grow from it) and its ends
     * land on ticks spaced 1, 2, 2.5 or 5 times a power of ten.
     */
    pub fn nice(lo: f64, hi: f64, count: usize) -> Self {
        let lo = if lo.is_finite() { lo.min(0.) } else { 0. };
        let hi = if hi.is_finite() { hi.max(0.) } else { 0. };
        let hi = if hi - lo <= f64::EPSILON { lo + 1. } else { hi };
        let step = nice_step((hi - lo) / count.max(1) as f64);
        let min = (lo / step).floor() * step;
        let max = (hi / step).ceil() * step;
        let n = ((max - min) / step).round() as usize;
        let ticks = (0..=n)
            .map(|i| clean(min + step * i as f64, step))
            .collect();
        Self { min, max, ticks }
    }

    /// The `0..=1` scale of an expanded (100%) stack, in quarters.
    pub fn unit() -> Self {
        Self {
            min: 0.,
            max: 1.,
            ticks: vec![0., 0.25, 0.5, 0.75, 1.],
        }
    }
}

/// The smallest of 1, 2, 2.5, 5 or 10 times a power of ten at least `raw`.
pub(crate) fn nice_step(raw: f64) -> f64 {
    let magnitude = 10f64.powf(raw.log10().floor());
    let norm = raw / magnitude;
    let factor = [1., 2., 2.5, 5., 10.]
        .into_iter()
        .find(|f| norm <= *f + 1e-9)
        .unwrap_or(10.);
    factor * magnitude
}

/// Rounds away float noise (`0.30000000000000004`) at the step's precision.
pub(crate) fn clean(value: f64, step: f64) -> f64 {
    let digits = (-step.log10().floor()).max(0.) as i32 + 2;
    let scale = 10f64.powi(digits);
    (value * scale).round() / scale
}

/**
 * Where each series' value sits in each category: `(low, high)`, with
 * `low` the baseline it grows from. Unstacked series all grow from zero;
 * stacked ones sit on the series before them; expanded ones are shares
 * of their category's total, so the top series ends at `1.0`.
 */
pub(crate) fn stack(
    series: &[&[f64]],
    categories: usize,
    stacking: Stacking,
) -> Vec<Vec<(f64, f64)>> {
    let value = |s: &[f64], i: usize| s.get(i).copied().filter(|v| v.is_finite()).unwrap_or(0.);
    match stacking {
        Stacking::None => series
            .iter()
            .map(|s| (0..categories).map(|i| (0., value(s, i))).collect())
            .collect(),
        Stacking::Stacked | Stacking::Expanded => {
            let totals: Vec<f64> = (0..categories)
                .map(|i| series.iter().map(|s| value(s, i)).sum())
                .collect();
            let mut base = vec![0.; categories];
            series
                .iter()
                .map(|s| {
                    (0..categories)
                        .map(|i| {
                            let mut v = value(s, i);
                            if stacking == Stacking::Expanded {
                                v = if totals[i].abs() > f64::EPSILON {
                                    v / totals[i]
                                } else {
                                    0.
                                };
                            }
                            let low = base[i];
                            base[i] += v;
                            (low, base[i])
                        })
                        .collect()
                })
                .collect()
        }
    }
}

/// The lowest and highest ends of `stacked`, for fitting a scale.
pub(crate) fn extent(stacked: &[Vec<(f64, f64)>]) -> (f64, f64) {
    stacked
        .iter()
        .flatten()
        .fold((0., 0.), |(lo, hi), &(a, b)| {
            (lo.min(a).min(b), hi.max(a).max(b))
        })
}

/**
 * Formats a value for axes and tooltips: whole numbers with thousands
 * separators, others with up to two decimals.
 */
pub(crate) fn format_number(value: f64) -> String {
    let rounded = (value * 100.).round() / 100.;
    let negative = rounded < 0.;
    let abs = rounded.abs();
    let whole = abs.trunc() as u64;
    let mut digits = whole.to_string();
    let mut grouped = String::new();
    while digits.len() > 3 {
        let tail = digits.split_off(digits.len() - 3);
        grouped = format!(",{tail}{grouped}");
    }
    grouped = format!("{digits}{grouped}");
    let frac = ((abs - abs.trunc()) * 100.).round() as u64;
    if frac > 0 {
        let frac = format!("{frac:02}");
        grouped = format!("{grouped}.{}", frac.trim_end_matches('0'));
    }
    if negative {
        format!("-{grouped}")
    } else {
        grouped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nice_scales_hold_zero_and_land_on_ticks() {
        let scale = Scale::nice(0., 305., 4);
        assert_eq!(scale.ticks, vec![0., 100., 200., 300., 400.]);
        let scale = Scale::nice(12., 88., 4);
        assert_eq!(scale.ticks, vec![0., 25., 50., 75., 100.]);
        let scale = Scale::nice(-40., 60., 5);
        assert_eq!(scale.ticks, vec![-40., -20., 0., 20., 40., 60.]);
        let scale = Scale::nice(0., 0.7, 4);
        assert_eq!(scale.ticks, vec![0., 0.2, 0.4, 0.6, 0.8]);
    }

    #[test]
    fn empty_and_flat_data_still_have_a_scale() {
        let scale = Scale::nice(0., 0., 4);
        assert_eq!((scale.min, scale.max), (0., 1.));
        let scale = Scale::nice(f64::NAN, f64::INFINITY, 4);
        assert_eq!((scale.min, scale.max), (0., 1.));
    }

    #[test]
    fn stacking_modes() {
        let a = [1., 2.];
        let b = [3., f64::NAN];
        let series: [&[f64]; 2] = [&a, &b];
        assert_eq!(
            stack(&series, 2, Stacking::None),
            vec![vec![(0., 1.), (0., 2.)], vec![(0., 3.), (0., 0.)]]
        );
        assert_eq!(
            stack(&series, 2, Stacking::Stacked),
            vec![vec![(0., 1.), (0., 2.)], vec![(1., 4.), (2., 2.)]]
        );
        assert_eq!(
            stack(&series, 2, Stacking::Expanded),
            vec![vec![(0., 0.25), (0., 1.)], vec![(0.25, 1.), (1., 1.)]]
        );
        assert_eq!(extent(&stack(&series, 2, Stacking::Stacked)), (0., 4.));
    }

    #[test]
    fn numbers_are_grouped_and_trimmed() {
        assert_eq!(format_number(1_234_567.), "1,234,567");
        assert_eq!(format_number(12.5), "12.5");
        assert_eq!(format_number(-0.256), "-0.26");
        assert_eq!(format_number(999.), "999");
        assert_eq!(format_number(1000.05), "1,000.05");
    }
}
