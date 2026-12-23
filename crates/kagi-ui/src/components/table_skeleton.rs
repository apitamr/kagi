//! Table skeleton: a grid's rows as pulsing bars while they load.

use gpui::{
    AnyElement, App, ElementId, IntoElement, Length, Pixels, Window, div, prelude::*, rems,
};

use super::{skeleton::pulse, table::row_height};
use crate::{
    styled::StyledExt,
    theme::{ActiveTheme, Radius, Size},
};

const DEFAULT_COLUMNS: usize = 5;
const ROWS: usize = 40;
const MAX_COLUMNS: usize = 16;
const BAR_FILLS: [f32; 5] = [0.45, 0.7, 0.55, 0.85, 0.6];

/**
 * Rows of placeholder bars laid out like a `Table`, pulsing together.
 * Give it the table's column widths (and its row numbers' width) to line
 * up with the grid it stands for.
 *
 * ```ignore
 * TableSkeleton::new("rows").columns(vec![px(80.).into(), px(160.).into()])
 * ```
 */
#[derive(IntoElement)]
pub struct TableSkeleton {
    id: ElementId,
    columns: Vec<Length>,
    gutter: Option<Pixels>,
    header: bool,
    size: Size,
}

impl TableSkeleton {
    /// A skeleton of a few even columns, with a header row.
    #[must_use]
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            columns: vec![rems(10.).into(); DEFAULT_COLUMNS],
            gutter: None,
            header: true,
            size: Size::default(),
        }
    }

    /// The columns' widths, in order.
    #[must_use]
    pub fn columns(mut self, widths: Vec<Length>) -> Self {
        if !widths.is_empty() {
            self.columns = widths;
        }
        self
    }

    /// A column of row numbers this wide first, left blank.
    #[must_use]
    pub fn gutter(mut self, width: Option<Pixels>) -> Self {
        self.gutter = width;
        self
    }

    /// Whether the first row stands for the header (default on).
    #[must_use]
    pub fn header(mut self, header: bool) -> Self {
        self.header = header;
        self
    }

    /// The table's size, which sets the rows' height (default `Medium`).
    #[must_use]
    pub fn with_size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }

    fn row(&self, ix: usize, header: bool, cx: &App) -> AnyElement {
        let c = cx.theme().colors;
        let bar = |fill: f32| {
            div()
                .h(rems(0.5))
                .w(gpui::relative(fill))
                .bg(c.muted)
                .radius(Radius::Sm, cx)
        };
        let cells = self
            .columns
            .iter()
            .take(MAX_COLUMNS)
            .enumerate()
            .map(|(col, width)| {
                let fill = if header {
                    0.35
                } else {
                    BAR_FILLS[(ix * 3 + col * 2) % BAR_FILLS.len()]
                };
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .w(*width)
                    .h_full()
                    .px(self.size.padding_x())
                    .child(bar(fill))
            });
        div()
            .flex()
            .flex_none()
            .h(row_height(self.size))
            .border_b_1()
            .border_color(if header {
                c.border
            } else {
                c.border.opacity(0.5)
            })
            .children(self.gutter.map(|width| div().flex_none().w(width)))
            .children(cells)
            .into_any_element()
    }
}

impl RenderOnce for TableSkeleton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let rows: Vec<AnyElement> = (0..ROWS)
            .map(|ix| self.row(ix, self.header && ix == 0, cx))
            .collect();
        let block = div()
            .debug_selector(|| "table-skeleton".into())
            .size_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .children(rows);
        pulse(self.id, block, cx)
    }
}
