/*!
 * A query's rows as a chart (Grid | Chart under the results), drawn as the
 * grid shows them: in its sort, only those its find keeps.
 */

use std::sync::Arc;

use gpui::{
    AnyElement, App, ClipboardItem, Context, Image, ImageFormat, SharedString, WeakEntity, Window,
    div, prelude::*,
};
use kagi_core::{
    CHART_ROWS, ChartKind, ChartPlan, ResultSet, Value, chart_plan, format_chart_number,
};
use ui::prelude::*;
use ui::{
    BarChart, ChartPicture, LineChart, PictureKind, PieChart, PieSlice, SegmentedControl, Series,
    ToggleItem,
};

use crate::views::workspace::io::save_as::{PICTURE_SCALE, save_as};

/// What a query tab shows of its rows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ChartView {
    /// The rows themselves.
    #[default]
    Grid,
    /// A chart of them.
    Chart,
}

impl ChartView {
    const ALL: [Self; 2] = [Self::Grid, Self::Chart];

    fn label(self) -> &'static str {
        match self {
            Self::Grid => "Grid",
            Self::Chart => "Chart",
        }
    }
}

/// Shared so a render copies no labels or values.
#[derive(Clone)]
struct Drawn {
    categories: Arc<[SharedString]>,
    series: Arc<[(SharedString, Vec<f64>)]>,
}

/// The chart of a tab's last result.
#[derive(Default)]
pub struct ChartPane {
    /// `None` when the result holds nothing to chart.
    plan: Option<ChartPlan>,
    kind: Option<ChartKind>,
    /// Read only while it shows, once per result and kind.
    drawn: Option<Drawn>,
    result: Option<Arc<ResultSet>>,
    /// Indices into the result's rows as the grid shows them; `None` for all.
    order: Option<Vec<usize>>,
    view: ChartView,
}

impl ChartPane {
    /// Charts `result`, keeping the chart and its kind where they suit it.
    pub fn show(&mut self, result: &Arc<ResultSet>) {
        self.plan = chart_plan(&result.columns, &result.rows);
        self.result = Some(result.clone());
        self.order = None;
        if self.plan.is_none() {
            self.view = ChartView::Grid;
        }
        self.kind = self.plan.as_ref().map(|plan| match self.kind {
            Some(kind) if kind != ChartKind::Number || plan.kind == ChartKind::Number => kind,
            _ => plan.kind,
        });
        self.drawn = None;
        self.read();
    }

    /// Whether the chart shows instead of the rows.
    pub fn shows_chart(&self) -> bool {
        self.view == ChartView::Chart
    }

    /// Shows the chart or the rows.
    pub fn set_view(&mut self, view: ChartView) {
        self.view = if self.plan.is_some() {
            view
        } else {
            ChartView::Grid
        };
        self.read();
    }

    /// Draws the chart as `kind`.
    pub fn set_kind(&mut self, kind: ChartKind) {
        if self.kind != Some(kind) {
            self.kind = Some(kind);
            self.drawn = None;
            self.read();
        }
    }

    /// Draws the rows in `order` (indices into the result's), or all for `None`.
    pub fn set_order(&mut self, order: Option<Vec<usize>>) {
        if self.order != order {
            self.order = order;
            self.drawn = None;
            self.read();
        }
    }

    fn read(&mut self) {
        if !self.shows_chart() || self.drawn.is_some() {
            return;
        }
        let (Some(plan), Some(kind), Some(result)) = (&self.plan, self.kind, &self.result) else {
            return;
        };
        let data = match &self.order {
            Some(order) => {
                let rows: Vec<Vec<Value>> = order
                    .iter()
                    .filter_map(|&row| result.rows.get(row).cloned())
                    .take(CHART_ROWS)
                    .collect();
                plan.data(kind, &result.columns, &rows)
            }
            None => plan.data(kind, &result.columns, &result.rows),
        };
        self.drawn = Some(Drawn {
            categories: data.categories.into_iter().map(Into::into).collect(),
            series: data
                .series
                .into_iter()
                .map(|(name, values)| (name.into(), values))
                .collect(),
        });
    }

    /// The labels drawn, while the chart shows, for tests.
    #[cfg(test)]
    pub fn categories(&self) -> Option<Vec<String>> {
        let drawn = self.drawn.as_ref()?;
        Some(drawn.categories.iter().map(ToString::to_string).collect())
    }

    /// The kind drawn, while the chart shows instead of the rows.
    #[cfg(test)]
    pub fn shown_kind(&self) -> Option<ChartKind> {
        self.kind.filter(|_| self.shows_chart())
    }

    /// Grid | Chart, while the result has numbers; the choice goes to `tab`'s `set`.
    pub fn switcher<T: 'static>(
        &self,
        tab: WeakEntity<T>,
        set: fn(&mut T, ChartView, &mut Window, &mut Context<T>),
    ) -> Option<AnyElement> {
        self.plan.as_ref()?;
        Some(
            SegmentedControl::new("chart-view")
                .xsmall()
                .items(ChartView::ALL.map(|v| ToggleItem::new(v.label()).label(v.label())))
                .value(self.view.label())
                .on_change(move |value: &SharedString, window, cx| {
                    if let Some(view) = ChartView::ALL
                        .into_iter()
                        .find(|v| v.label() == value.as_ref())
                    {
                        tab.update(cx, |tab, cx| set(tab, view, window, cx)).ok();
                    }
                })
                .into_any_element(),
        )
    }

    /// The chart with its picker and picture buttons, in place of `rows` while it shows.
    pub fn wrap<T: 'static>(
        &self,
        rows: AnyElement,
        tab: WeakEntity<T>,
        set_kind: fn(&mut T, ChartKind, &mut Window, &mut Context<T>),
        cx: &App,
    ) -> AnyElement {
        let (true, Some(kind), Some(drawn)) = (self.shows_chart(), self.kind, &self.drawn) else {
            return rows;
        };
        let c = cx.theme().colors;
        let picker = SegmentedControl::new("chart-kind")
            .small()
            .items(ChartKind::ALL.map(|k| ToggleItem::new(k.label()).label(k.label())))
            .value(kind.label())
            .on_change(move |value: &SharedString, window, cx| {
                if let Some(kind) = ChartKind::ALL
                    .into_iter()
                    .find(|k| k.label() == value.as_ref())
                {
                    tab.update(cx, |tab, cx| set_kind(tab, kind, window, cx))
                        .ok();
                }
            });
        let buttons = picture_kind(kind).map(|kind| {
            let (copied, saved) = (drawn.clone(), drawn.clone());
            div()
                .flex()
                .gap_1()
                .child(
                    Button::new("chart-copy")
                        .icon(IconName::Copy)
                        .ghost()
                        .xsmall()
                        .tooltip("Copy the chart as an image")
                        .on_click(move |_, window, cx| {
                            copy_chart(copied.picture(kind, cx), window, cx);
                        }),
                )
                .child(
                    Button::new("chart-save")
                        .icon(IconName::Download)
                        .ghost()
                        .xsmall()
                        .tooltip("Save the chart as an image")
                        .on_click(move |_, window, cx| {
                            save_chart(saved.picture(kind, cx), window, cx);
                        }),
                )
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .h(Size::Medium.control_height())
                    .px_2()
                    .border_b_1()
                    .border_color(c.border)
                    .child(picker)
                    .children(buttons),
            )
            .child(div().flex_1().min_h_0().p_2().child(drawn.chart(kind, cx)))
            .into_any_element()
    }
}

impl Drawn {
    fn picture(&self, kind: PictureKind, cx: &App) -> ChartPicture {
        ChartPicture::new(kind, self.categories.to_vec(), self.series.to_vec(), cx)
    }

    fn chart(&self, kind: ChartKind, cx: &App) -> AnyElement {
        let categories = self.categories.iter().cloned();
        let series = self.series.iter().enumerate().map(|(ix, (name, values))| {
            Series::new(ix.to_string(), name.clone(), values.iter().copied())
        });
        match kind {
            ChartKind::Bar => series
                .fold(BarChart::new("chart", categories), BarChart::series)
                .into_any_element(),
            ChartKind::Line => series
                .fold(LineChart::new("chart", categories), LineChart::series)
                .into_any_element(),
            ChartKind::Pie => {
                let values = self.series.first().map_or_default(|(_, v)| v.as_slice());
                self.categories
                    .iter()
                    .zip(values)
                    .enumerate()
                    .fold(
                        PieChart::new("chart").labels(true),
                        |pie, (ix, (label, value))| {
                            pie.slice(PieSlice::new(ix.to_string(), label.clone(), *value))
                        },
                    )
                    .into_any_element()
            }
            ChartKind::Number => {
                let c = cx.theme().colors;
                let (name, value) = self.series.first().map_or_default(|(name, values)| {
                    (name.clone(), values.first().copied().unwrap_or_default())
                });
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .child(
                        div()
                            .text_3xl()
                            .text_color(c.foreground)
                            .child(format_chart_number(value)),
                    )
                    .child(div().text_color(c.muted_foreground).child(name))
                    .into_any_element()
            }
        }
    }
}

fn picture_kind(kind: ChartKind) -> Option<PictureKind> {
    match kind {
        ChartKind::Bar => Some(PictureKind::Bar),
        ChartKind::Line => Some(PictureKind::Line),
        ChartKind::Pie => Some(PictureKind::Pie),
        ChartKind::Number => None,
    }
}

fn save_chart(picture: ChartPicture, window: &mut Window, cx: &mut App) {
    let png = cx
        .background_executor()
        .spawn(async move { picture.png(PICTURE_SCALE) });
    window
        .spawn(cx, async move |cx| {
            let png = png.await;
            cx.update(|window, cx| match png {
                Ok(bytes) => save_as("chart.png", bytes, "the chart", window, cx),
                Err(error) => {
                    window.push_toast(cx, drawing_failed(&error));
                }
            })
            .ok();
        })
        .detach();
}

fn copy_chart(picture: ChartPicture, window: &mut Window, cx: &mut App) {
    let png = cx
        .background_executor()
        .spawn(async move { picture.png(PICTURE_SCALE) });
    window
        .spawn(cx, async move |cx| {
            let toast = match png.await {
                Ok(bytes) => {
                    let image = Image::from_bytes(ImageFormat::Png, bytes);
                    cx.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_image(&image)))
                        .ok();
                    Toast::new("Copied the chart as an image").variant(ToastVariant::Success)
                }
                Err(error) => drawing_failed(&error),
            };
            cx.update(|window, cx| window.push_toast(cx, toast)).ok();
        })
        .detach();
}

fn drawing_failed(error: &anyhow::Error) -> Toast {
    Toast::new("Couldn't draw the chart")
        .description(error.to_string())
        .variant(ToastVariant::Destructive)
}
