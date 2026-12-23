//! Exporting the whole diagram as SVG (the view's geometry at 100%, no highlights) and PNG.

use std::fmt::Write as _;

use gpui::{App, AssetSource, Point, point};

use super::{
    ColumnKey, Erd, ErdTable, Link,
    layout::{self, FONT, HEADER, ICON, PAD_X, Rect, Route},
};
use crate::{
    assets::Assets,
    components::svg::{escape, paint},
    theme::{ActiveTheme, FONT_FAMILY, Radius},
};

const MARGIN: f32 = 32.;

pub(super) fn svg(erd: &Erd, cx: &App) -> String {
    let rects: Vec<Rect> = (0..erd.tables.len()).map(|ix| erd.world_rect(ix)).collect();
    let routes: Vec<Route> = erd
        .links
        .iter()
        .map(|link| super::route_link(link, &rects, erd.line_style))
        .collect();
    let points = routes.iter().flat_map(|r| r.line.iter()).map(|p| Rect {
        x: p.x,
        y: p.y,
        w: 0.,
        h: 0.,
    });
    let content = layout::extent(rects.iter().copied().chain(points)).unwrap_or(Rect {
        x: 0.,
        y: 0.,
        w: 0.,
        h: 0.,
    });
    let mut doc = Doc {
        out: String::new(),
        shift: point(MARGIN - content.x, MARGIN - content.y),
    };
    let (width, height) = (content.w + MARGIN * 2., content.h + MARGIN * 2.);
    let background = cx.theme().colors.background;
    let _ = write!(
        doc.out,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}" font-family="{FONT_FAMILY}, monospace" font-size="{FONT}"><rect width="{width}" height="{height}" {}/>"#,
        paint("fill", background)
    );
    for (link, route) in erd.links.iter().zip(&routes) {
        doc.relation(erd, link, route, cx);
    }
    for (ix, (table, r)) in erd.tables.iter().zip(&rects).enumerate() {
        doc.table(ix, table, *r, cx);
    }
    doc.out.push_str("</svg>");
    doc.out
}

struct Doc {
    out: String,
    shift: Point<f32>,
}

impl Doc {
    fn at(&self, p: Point<f32>) -> Point<f32> {
        point(p.x + self.shift.x, p.y + self.shift.y)
    }

    fn relation(&mut self, erd: &Erd, link: &Link, route: &Route, cx: &App) {
        let theme = cx.theme();
        let colors = theme.colors;
        let stroke = paint("stroke", colors.muted_foreground.opacity(0.7));
        let points: Vec<String> = route
            .line
            .iter()
            .map(|p| {
                let p = self.at(*p);
                format!("{:.1},{:.1}", p.x, p.y)
            })
            .collect();
        let _ = write!(
            self.out,
            r#"<polyline points="{}" fill="none" stroke-width="1.25" stroke-linejoin="round" {stroke}{}/>"#,
            points.join(" "),
            if link.dashed {
                r#" stroke-dasharray="6 4""#
            } else {
                ""
            },
        );
        for (end, p, dir) in [
            (link.from_end, route.start, route.start_dir),
            (link.to_end, route.end, route.end_dir),
        ] {
            let marker = layout::marker(end, p, dir, 1.);
            for [from, to] in marker.lines {
                let (from, to) = (self.at(from), self.at(to));
                let _ = write!(
                    self.out,
                    r#"<line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke-width="1.25" {stroke}/>"#,
                    from.x, from.y, to.x, to.y
                );
            }
            if let Some((center, radius)) = marker.circle {
                let center = self.at(center);
                let _ = write!(
                    self.out,
                    r#"<circle cx="{:.1}" cy="{:.1}" r="{radius}" stroke-width="1.25" {} {stroke}/>"#,
                    center.x,
                    center.y,
                    paint("fill", colors.background),
                );
            }
        }
        if let Some(text) = &erd.relations[link.relation].label
            && let Some(mid) = layout::midpoint(&route.line)
        {
            let font = FONT * 0.9;
            let (w, h) = (
                layout::text_width(text.chars().count(), font) + 12.,
                font * 1.6,
            );
            let mid = self.at(mid);
            let _ = write!(
                self.out,
                r#"<rect x="{:.1}" y="{:.1}" width="{w:.1}" height="{h:.1}" rx="{}" {} {}/><text x="{:.1}" y="{:.1}" font-size="{font}" text-anchor="middle" dominant-baseline="central" {}>{}</text>"#,
                mid.x - w / 2.,
                mid.y - h / 2.,
                f32::from(theme.radius(Radius::Sm)),
                paint("fill", colors.background),
                paint("stroke", colors.border),
                mid.x,
                mid.y,
                paint("fill", colors.muted_foreground),
                escape(text)
            );
        }
    }

    fn table(&mut self, ix: usize, table: &ErdTable, r: Rect, cx: &App) {
        let theme = cx.theme();
        let colors = theme.colors;
        let radius = f32::from(theme.radius(Radius::Lg));
        let Point { x, y } = self.at(point(r.x, r.y));
        let accent = table.color.map(|i| colors.chart(i));
        let _ = write!(
            self.out,
            r#"<clipPath id="t{ix}"><rect x="{x}" y="{y}" width="{}" height="{}" rx="{radius}"/></clipPath><g clip-path="url(#t{ix})"><rect x="{x}" y="{y}" width="{}" height="{}" {}/><rect x="{x}" y="{y}" width="{}" height="{HEADER}" {}/>"#,
            r.w,
            r.h,
            r.w,
            r.h,
            paint("fill", colors.card),
            r.w,
            paint("fill", accent.map_or(colors.muted, |a| a.opacity(0.14)))
        );
        let mut title_x = x + PAD_X;
        if let Some(accent) = accent {
            let _ = write!(
                self.out,
                r#"<circle cx="{}" cy="{}" r="4" {}/>"#,
                title_x + 4.,
                y + HEADER / 2.,
                paint("fill", accent)
            );
            title_x += 14.;
        }
        let _ = write!(
            self.out,
            r#"<text x="{title_x}" y="{}" font-weight="600" dominant-baseline="central" {}>{}</text>"#,
            y + HEADER / 2.,
            paint("fill", colors.card_foreground),
            escape(&table.name)
        );
        for (col, column) in table.columns.iter().enumerate() {
            let row_y = y + layout::column_y(col);
            let icon = match column.key {
                ColumnKey::Primary => Some(("icons/key.svg", colors.foreground)),
                ColumnKey::Foreign => Some(("icons/link.svg", colors.muted_foreground)),
                ColumnKey::None => None,
            };
            if let Some((path, color)) = icon
                && let Some(body) = icon_body(path)
            {
                let _ = write!(
                    self.out,
                    r#"<g transform="translate({} {}) scale(0.5)" fill="none" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" {}>{body}</g>"#,
                    x + PAD_X,
                    row_y - 6.,
                    paint("stroke", color)
                );
            }
            let weight = if column.key == ColumnKey::Primary {
                r#" font-weight="600""#
            } else {
                ""
            };
            let _ = write!(
                self.out,
                r#"<text x="{}" y="{row_y}" dominant-baseline="central"{weight} {}>{}</text><text x="{}" y="{row_y}" text-anchor="end" dominant-baseline="central" {}>{}</text>"#,
                x + PAD_X + ICON,
                paint("fill", colors.card_foreground),
                escape(&column.name),
                x + r.w - PAD_X,
                paint("fill", colors.muted_foreground),
                escape(&column.type_text())
            );
        }
        let _ = write!(
            self.out,
            r#"</g><rect x="{x}" y="{y}" width="{}" height="{}" rx="{radius}" fill="none" {}/>"#,
            r.w,
            r.h,
            paint("stroke", colors.border)
        );
    }
}

fn icon_body(path: &str) -> Option<String> {
    let data = Assets.load(path).ok()??;
    let text = std::str::from_utf8(&data).ok()?;
    let open = text.find("<svg")?;
    let start = open + text[open..].find('>')? + 1;
    let end = text.rfind("</svg>")?;
    Some(text[start..end].trim().to_string())
}
