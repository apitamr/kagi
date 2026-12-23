/*!
 * A chart as a picture, for saving or copying it: line, bar and pie
 * charts written as SVG with the canvas's scale, number format and the
 * theme's chart colours, at a fixed size. Built on the UI thread (it
 * reads the theme), written anywhere ([`ChartPicture::svg`] is pure).
 */

use std::fmt::Write as _;

use gpui::{App, SharedString};

use super::scale::{Scale, format_number};
use crate::{
    components::{
        SvgLook,
        svg::{css, escape, svg_to_png},
        svg_look,
    },
    theme::ActiveTheme,
};

/// What a [`ChartPicture`] draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PictureKind {
    /// Lines through each series' values.
    Line,
    /// A bar per category and series.
    Bar,
    /// The first series as slices of a whole.
    Pie,
}

const WIDTH: f32 = 800.;
const HEIGHT: f32 = 450.;
const PAD: f32 = 16.;
/// Room for the value axis's labels.
const AXIS: f32 = 64.;
/// Room under the plot for the category labels.
const LABELS: f32 = 28.;
/// Room over the plot for the legend.
const LEGEND: f32 = 24.;
/// The most category labels written; the rest are skipped evenly.
const MAX_LABELS: usize = 12;
const LABEL_CHARS: usize = 14;

/// A chart, its data and the look it takes from the theme.
#[derive(Debug, Clone)]
pub struct ChartPicture {
    kind: PictureKind,
    categories: Vec<SharedString>,
    series: Vec<(SharedString, Vec<f64>)>,
    colors: Vec<String>,
    look: SvgLook,
}

impl ChartPicture {
    /**
     * `series` (each a name and a value per category) over `categories`
     * as `kind`, in this theme's look and chart colours.
     */
    #[must_use]
    pub fn new(
        kind: PictureKind,
        categories: Vec<SharedString>,
        series: Vec<(SharedString, Vec<f64>)>,
        cx: &App,
    ) -> Self {
        let count = if kind == PictureKind::Pie {
            categories.len()
        } else {
            series.len()
        };
        let colors = (0..count)
            .map(|ix| css(cx.theme().colors.chart(ix)))
            .collect();
        Self {
            kind,
            categories,
            series,
            colors,
            look: svg_look(cx),
        }
    }

    /// The picture as SVG.
    #[must_use]
    pub fn svg(&self) -> String {
        let look = &self.look;
        let mut svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{WIDTH}\" height=\"{HEIGHT}\" \
             viewBox=\"0 0 {WIDTH} {HEIGHT}\" font-family=\"{}\" font-size=\"{}\">\
             <rect width=\"100%\" height=\"100%\" fill=\"{}\"/>",
            escape(&look.font),
            look.font_size,
            look.background
        );
        match self.kind {
            PictureKind::Pie => self.pie(&mut svg),
            PictureKind::Line | PictureKind::Bar => self.cartesian(&mut svg),
        }
        svg.push_str("</svg>");
        svg
    }

    /**
     * The picture as a PNG, `scale` times its size.
     *
     * # Errors
     * When the SVG can't be drawn.
     */
    pub fn png(&self, scale: f32) -> anyhow::Result<Vec<u8>> {
        svg_to_png(&self.svg(), scale)
    }

    fn color(&self, ix: usize) -> &str {
        self.colors
            .get(ix)
            .map_or(self.look.text.as_str(), String::as_str)
    }

    fn cartesian(&self, svg: &mut String) {
        let look = &self.look;
        let values = self.series.iter().flat_map(|(_, v)| v.iter().copied());
        let (lo, hi) = values.fold((0f64, 0f64), |(lo, hi), v| (lo.min(v), hi.max(v)));
        let scale = Scale::nice(lo, hi, 5);
        let top = PAD + if self.series.len() > 1 { LEGEND } else { 0. };
        let (left, right, bottom) = (PAD + AXIS, WIDTH - PAD, HEIGHT - PAD - LABELS);
        let span = (scale.max - scale.min).max(f64::EPSILON);
        #[allow(clippy::cast_possible_truncation)] // A picture's coordinates.
        let y = |v: f64| bottom - ((v - scale.min) / span) as f32 * (bottom - top);
        for tick in &scale.ticks {
            let ty = y(*tick);
            let _ = write!(
                svg,
                "<line x1=\"{left}\" y1=\"{ty}\" x2=\"{right}\" y2=\"{ty}\" stroke=\"{}\"/>\
                 <text x=\"{}\" y=\"{ty}\" dy=\"0.35em\" text-anchor=\"end\" fill=\"{}\">{}</text>",
                look.border,
                left - 8.,
                look.muted,
                escape(&format_number(*tick))
            );
        }
        let n = self.categories.len().max(1);
        #[allow(clippy::cast_precision_loss)] // Fewer categories than that.
        let band = (right - left) / n as f32;
        #[allow(clippy::cast_precision_loss)]
        let center = |ix: usize| left + band * (ix as f32 + 0.5);
        let every = self.categories.len().div_ceil(MAX_LABELS).max(1);
        for (ix, label) in self.categories.iter().enumerate().step_by(every) {
            let _ = write!(
                svg,
                "<text x=\"{}\" y=\"{}\" text-anchor=\"middle\" fill=\"{}\">{}</text>",
                center(ix),
                bottom + 18.,
                look.muted,
                escape(&cut(label))
            );
        }
        let zero = y(0f64.clamp(scale.min, scale.max));
        let count = self.series.len().max(1);
        #[allow(clippy::cast_precision_loss)]
        let bar = band * 0.8 / count as f32;
        for (s, (_, values)) in self.series.iter().enumerate() {
            let color = self.color(s);
            match self.kind {
                PictureKind::Bar => {
                    for (ix, v) in values.iter().enumerate() {
                        let vy = y(*v);
                        #[allow(clippy::cast_precision_loss)]
                        let x = left + band * ix as f32 + band * 0.1 + bar * s as f32;
                        let _ = write!(
                            svg,
                            "<rect x=\"{x}\" y=\"{}\" width=\"{bar}\" height=\"{}\" fill=\"{color}\"/>",
                            vy.min(zero),
                            (vy - zero).abs()
                        );
                    }
                }
                PictureKind::Line | PictureKind::Pie => {
                    let points: Vec<String> = values
                        .iter()
                        .enumerate()
                        .map(|(ix, v)| format!("{},{}", center(ix), y(*v)))
                        .collect();
                    let _ = write!(
                        svg,
                        "<polyline points=\"{}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"2\"/>",
                        points.join(" ")
                    );
                }
            }
        }
        if self.series.len() > 1 {
            let names = self.series.iter().map(|(name, _)| name.as_ref());
            self.legend(svg, names, left, PAD + 8.);
        }
    }

    fn pie(&self, svg: &mut String) {
        let Some((_, values)) = self.series.first() else {
            return;
        };
        let total: f64 = values.iter().filter(|v| **v > 0.).sum();
        let (cx_, cy_, r) = (
            PAD + (HEIGHT - 2. * PAD) / 2.,
            HEIGHT / 2.,
            (HEIGHT - 2. * PAD) / 2.,
        );
        let mut angle = -std::f64::consts::FRAC_PI_2;
        for (ix, v) in values.iter().enumerate().filter(|(_, v)| **v > 0.) {
            let share = v / total;
            let color = self.color(ix);
            if share >= 1. - 1e-9 {
                let _ = write!(
                    svg,
                    "<circle cx=\"{cx_}\" cy=\"{cy_}\" r=\"{r}\" fill=\"{color}\"/>"
                );
                break;
            }
            let end = angle + share * std::f64::consts::TAU;
            let at = |a: f64| {
                #[allow(clippy::cast_possible_truncation)]
                (cx_ + r * a.cos() as f32, cy_ + r * a.sin() as f32)
            };
            let ((x1, y1), (x2, y2)) = (at(angle), at(end));
            let large = u8::from(share > 0.5);
            let _ = write!(
                svg,
                "<path d=\"M{cx_},{cy_} L{x1},{y1} A{r},{r} 0 {large} 1 {x2},{y2} Z\" \
                 fill=\"{color}\" stroke=\"{}\"/>",
                self.look.background
            );
            angle = end;
        }
        let names: Vec<String> = self
            .categories
            .iter()
            .zip(values)
            .map(|(name, v)| {
                let percent = if total > 0. { v / total * 100. } else { 0. };
                format!("{} \u{b7} {}%", cut(name), format_number(percent))
            })
            .collect();
        self.legend_column(svg, &names, cx_ + r + 2. * PAD);
    }

    fn legend<'a>(&self, svg: &mut String, names: impl Iterator<Item = &'a str>, x: f32, y: f32) {
        let mut x = x;
        for (ix, name) in names.enumerate() {
            let name = cut(name);
            let _ = write!(
                svg,
                "<rect x=\"{x}\" y=\"{}\" width=\"10\" height=\"10\" fill=\"{}\"/>\
                 <text x=\"{}\" y=\"{y}\" dy=\"0.35em\" fill=\"{}\">{}</text>",
                y - 5.,
                self.color(ix),
                x + 14.,
                self.look.text,
                escape(&name)
            );
            #[allow(clippy::cast_precision_loss)] // Characters of a short label.
            let width = name.chars().count() as f32 * f32::from(self.look.font_size) * 0.6;
            x += width + 34.;
        }
    }

    fn legend_column(&self, svg: &mut String, names: &[String], x: f32) {
        for (ix, name) in names.iter().enumerate() {
            #[allow(clippy::cast_precision_loss)]
            let y = PAD + 12. + ix as f32 * 22.;
            let _ = write!(
                svg,
                "<rect x=\"{x}\" y=\"{}\" width=\"10\" height=\"10\" fill=\"{}\"/>\
                 <text x=\"{}\" y=\"{y}\" dy=\"0.35em\" fill=\"{}\">{}</text>",
                y - 5.,
                self.color(ix),
                x + 14.,
                self.look.text,
                escape(name)
            );
        }
    }
}

/// `label` cut to [`LABEL_CHARS`] characters, with an ellipsis.
fn cut(label: &str) -> String {
    if label.chars().count() <= LABEL_CHARS {
        return label.to_owned();
    }
    let kept: String = label.chars().take(LABEL_CHARS - 1).collect();
    format!("{kept}\u{2026}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(kind: PictureKind, values: &[f64]) -> ChartPicture {
        ChartPicture {
            kind,
            categories: (0..values.len()).map(|i| format!("c{i}").into()).collect(),
            series: vec![("sales".into(), values.to_vec())],
            colors: vec!["#111".into(); values.len()],
            look: SvgLook::default(),
        }
    }

    #[test]
    fn bars_lines_and_slices_are_drawn_and_render() {
        let bars = picture(PictureKind::Bar, &[1., 3., 2.]).svg();
        assert_eq!(
            bars.matches("<rect").count(),
            1 + 3,
            "the background, then a bar each"
        );
        let line = picture(PictureKind::Line, &[1., -3., 2.]).svg();
        assert_eq!(line.matches("<polyline").count(), 1);
        let pie = picture(PictureKind::Pie, &[1., 1., 2.]).svg();
        assert_eq!(pie.matches("<path").count(), 3);
        assert!(pie.contains("50%"), "the legend gives each slice's share");
        for svg in [bars, line, pie] {
            assert!(svg_to_png(&svg, 1.).is_ok_and(|png| !png.is_empty()));
        }
    }

    #[test]
    fn labels_are_escaped_and_cut_and_empty_charts_draw() {
        let mut p = picture(PictureKind::Bar, &[1.]);
        p.categories = vec!["<a very long category name>".into()];
        let svg = p.svg();
        assert!(svg.contains("&lt;a very long \u{2026}"), "{svg}");
        assert!(picture(PictureKind::Bar, &[]).png(1.).is_ok());
        assert!(picture(PictureKind::Pie, &[0.]).png(1.).is_ok());
        let one = picture(PictureKind::Pie, &[5.]).svg();
        assert!(one.contains("<circle"), "one slice is the whole circle");
    }
}
