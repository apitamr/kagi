/*!
 * `ExportPanel`: the choices for exporting rows and the progress of the run. It never writes
 * anything: it emits [`ExportEvent::Start`] and the app drives [`export_rows`] with its own
 * writer, reporting back through [`ExportPanel::set_progress`] and friends.
 */

use gpui::{
    App, Context, ElementId, Entity, EventEmitter, IntoElement, Render, SharedString, Subscription,
    Window, div, prelude::*, px,
};

use super::{Button, Checkbox, InputEvent, Progress, Select, SelectItem, TextInput};
use crate::{
    icon::IconName,
    styled::{Disableable, Sizable},
    theme::{ActiveTheme, FONT_FAMILY, Size, ThemeColors},
};

mod encode;

pub(crate) use self::encode::is_number;
pub use self::encode::{
    CellKind, ExportFormat, ExportOptions, ExportStatus, IdentQuote, JsonLayout, RowEncoder,
    SVG_MAX_ROWS, SvgLook, XLSX_MAX_COLUMNS, XLSX_MAX_ROWS, export_rows,
};

/// The look of an SVG export: this theme's colours and the bundled monospace font.
#[must_use]
pub fn svg_look(cx: &App) -> SvgLook {
    SvgLook::of(&cx.theme().colors)
}

const SVG_FONT_SIZE: u16 = 12;

impl SvgLook {
    /// `colors`' look, in the bundled monospace font.
    #[must_use]
    pub fn of(colors: &ThemeColors) -> Self {
        Self {
            background: super::svg::css(colors.background),
            header: super::svg::css(colors.muted),
            text: super::svg::css(colors.foreground),
            muted: super::svg::css(colors.muted_foreground),
            border: super::svg::css(colors.border),
            font: FONT_FAMILY.into(),
            font_size: SVG_FONT_SIZE,
        }
    }
}

impl Default for SvgLook {
    /// The light theme's look, for an export made without a window.
    fn default() -> Self {
        Self::of(&ThemeColors::light())
    }
}

fn rows_text(rows: usize) -> String {
    if rows == 1 {
        "1 row".into()
    } else {
        format!("{rows} rows")
    }
}

/// Which rows can be exported ("All rows", "Selected rows"), as the app offers them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportScope {
    /// Identifies the choice in [`ExportRequest::scope`].
    pub id: SharedString,
    /// The text shown.
    pub label: SharedString,
    /// How many rows it covers, if known.
    pub rows: Option<usize>,
}

impl ExportScope {
    /// A scope.
    #[must_use]
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            rows: None,
        }
    }

    /// How many rows it covers.
    #[must_use]
    pub fn rows(mut self, rows: usize) -> Self {
        self.rows = Some(rows);
        self
    }
}

/// What the user asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportRequest {
    /// The chosen [`ExportScope::id`].
    pub scope: SharedString,
    /// The chosen columns, as indexes into the panel's columns.
    pub columns: Vec<usize>,
    /// The format and its options.
    pub options: ExportOptions,
}

/// Events an [`ExportPanel`] emits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportEvent {
    /// Start was pressed: write the rows.
    Start(ExportRequest),
    /// Cancel was pressed during a run: make `progress` return false.
    Cancel,
}

/// Where the run is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportState {
    /// Nothing running.
    Idle,
    /// Writing: rows done and, if known, the total.
    Running {
        /// Rows written.
        done: usize,
        /// Rows to write, if known.
        total: Option<usize>,
    },
    /// Finished with this many rows.
    Done(usize),
    /// Stopped by the user after this many rows.
    Cancelled(usize),
    /// Stopped by an error.
    Failed(SharedString),
}

/**
 * The delimiter typed in the box: `\t` or `tab` is a tab, otherwise the
 * first character. `None` for an empty box.
 */
#[must_use]
pub fn parse_delimiter(text: &str) -> Option<char> {
    match text {
        "" => None,
        "\\t" | "tab" | "Tab" => Some('\t'),
        _ => text.chars().next(),
    }
}

/**
 * The export options. Stateful: create with `cx.new`, subscribe to
 * [`ExportEvent`].
 */
pub struct ExportPanel {
    columns: Vec<(SharedString, bool)>,
    scopes: Vec<ExportScope>,
    scope: usize,
    options: ExportOptions,
    state: ExportState,
    delimiter: Entity<TextInput>,
    null_text: Entity<TextInput>,
    table: Entity<TextInput>,
    size: Size,
    geo_json: bool,
    _subscriptions: [Subscription; 3],
}

impl ExportPanel {
    /// A panel for `columns` and `scopes`: every column and the first scope chosen at first.
    #[must_use]
    pub fn new(
        columns: Vec<SharedString>,
        scopes: Vec<ExportScope>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let options = ExportOptions {
            svg: svg_look(cx).into(),
            ..ExportOptions::default()
        };
        let make =
            |text: &str, placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>| {
                let text = text.to_owned();
                cx.new(|cx| {
                    TextInput::new(window, cx)
                        .default_text(text)
                        .placeholder(placeholder)
                        .small()
                })
            };
        let delimiter = make(",", "Delimiter", window, cx);
        let null_text = make("", "NULL as", window, cx);
        let table = make(&options.table, "Table name", window, cx);
        let subscriptions = [
            cx.subscribe(&delimiter, |this, _, event: &InputEvent, cx| {
                if let InputEvent::Change(text) = event
                    && let Some(ch) = parse_delimiter(text)
                {
                    this.options.delimiter = ch;
                    cx.notify();
                }
            }),
            cx.subscribe(&null_text, |this, _, event: &InputEvent, cx| {
                if let InputEvent::Change(text) = event {
                    this.options.null_text = text.to_string();
                    cx.notify();
                }
            }),
            cx.subscribe(&table, |this, _, event: &InputEvent, cx| {
                if let InputEvent::Change(text) = event {
                    this.options.table = text.to_string();
                    cx.notify();
                }
            }),
        ];
        Self {
            columns: columns.into_iter().map(|c| (c, true)).collect(),
            scopes,
            scope: 0,
            options,
            state: ExportState::Idle,
            delimiter,
            null_text,
            table,
            size: Size::Small,
            geo_json: false,
            _subscriptions: subscriptions,
        }
    }

    /**
     * Offers `GeoJSON` too, for rows with a column of shapes (given as
     * [`CellKind::Geometry`](super::CellKind::Geometry) to the encoder).
     */
    #[must_use]
    pub fn geo_json(mut self, offered: bool) -> Self {
        self.geo_json = offered;
        self
    }

    /// The format and options as chosen now.
    #[must_use]
    pub fn options(&self) -> &ExportOptions {
        &self.options
    }

    /// The chosen columns.
    #[must_use]
    pub fn chosen_columns(&self) -> Vec<usize> {
        (0..self.columns.len())
            .filter(|ix| self.columns[*ix].1)
            .collect()
    }

    /// The chosen scope's id.
    #[must_use]
    pub fn chosen_scope(&self) -> Option<&SharedString> {
        self.scopes.get(self.scope).map(|s| &s.id)
    }

    /// Where the run is.
    #[must_use]
    pub fn state(&self) -> &ExportState {
        &self.state
    }

    /// Chooses columns by index (the others are cleared).
    pub fn choose_columns(&mut self, chosen: &[usize], cx: &mut Context<Self>) {
        for (ix, column) in self.columns.iter_mut().enumerate() {
            column.1 = chosen.contains(&ix);
        }
        cx.notify();
    }

    /// Reports progress of a run.
    pub fn set_progress(&mut self, done: usize, total: Option<usize>, cx: &mut Context<Self>) {
        self.state = ExportState::Running { done, total };
        cx.notify();
    }

    /// Reports a finished run.
    pub fn finish(&mut self, rows: usize, cx: &mut Context<Self>) {
        self.state = ExportState::Done(rows);
        cx.notify();
    }

    /// Reports a run stopped by the user.
    pub fn cancelled(&mut self, rows: usize, cx: &mut Context<Self>) {
        self.state = ExportState::Cancelled(rows);
        cx.notify();
    }

    /// Reports a run stopped by an error.
    pub fn fail(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.state = ExportState::Failed(message.into());
        cx.notify();
    }

    fn running(&self) -> bool {
        matches!(self.state, ExportState::Running { .. })
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        let Some(scope) = self.chosen_scope().cloned() else {
            return;
        };
        let columns = self.chosen_columns();
        if columns.is_empty() || self.running() {
            return;
        }
        let total = self.scopes[self.scope].rows;
        self.state = ExportState::Running { done: 0, total };
        cx.emit(ExportEvent::Start(ExportRequest {
            scope,
            columns,
            options: self.options.clone(),
        }));
        cx.notify();
    }

    fn edit(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut ExportOptions)) {
        change(&mut self.options);
        cx.notify();
    }

    fn labelled(
        &self,
        label: &'static str,
        control: impl IntoElement,
        cx: &App,
    ) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_size(self.size.text_size())
                    .text_color(cx.theme().colors.muted_foreground)
                    .child(label),
            )
            .child(control)
    }

    fn select(
        &self,
        id: &'static str,
        items: &[(&'static str, &'static str)],
        value: &'static str,
        width: f32,
        cx: &mut Context<Self>,
        apply: impl Fn(&mut ExportOptions, &str) + 'static,
    ) -> Select {
        let this = cx.entity();
        Select::new(ElementId::from(id))
            .items(items.iter().map(|(v, l)| SelectItem::new(*v, *l)))
            .value(Some(SharedString::from(value)))
            .width(px(width))
            .with_size(self.size)
            .on_change(move |value: &SharedString, _: &mut Window, cx: &mut App| {
                let value = value.clone();
                this.update(cx, |this, cx| this.edit(cx, |o| apply(o, &value)));
            })
    }
}

impl Sizable for ExportPanel {
    fn with_size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }
}

impl EventEmitter<ExportEvent> for ExportPanel {}

impl Render for ExportPanel {
    #[allow(clippy::too_many_lines)] // One column of controls.
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        let size = self.size;
        let this = cx.entity();

        let format_select = {
            let this = this.clone();
            Select::new("export-format")
                .items(
                    ExportFormat::ALL
                        .into_iter()
                        .filter(|f| *f != ExportFormat::GeoJson || self.geo_json)
                        .map(|f| SelectItem::new(f.key(), f.label())),
                )
                .value(Some(SharedString::from(self.options.format.key())))
                .width(px(160.))
                .with_size(size)
                .on_change(move |value: &SharedString, _: &mut Window, cx: &mut App| {
                    if let Some(format) = ExportFormat::from_key(value) {
                        this.update(cx, |this, cx| this.edit(cx, |o| o.format = format));
                    }
                })
        };
        let scope_select = {
            let this = this.clone();
            Select::new("export-scope")
                .items(self.scopes.iter().map(|s| {
                    let label = match s.rows {
                        Some(n) => format!("{} ({n})", s.label),
                        None => s.label.to_string(),
                    };
                    SelectItem::new(s.id.clone(), label)
                }))
                .value(self.chosen_scope().cloned())
                .width(px(220.))
                .with_size(size)
                .on_change(move |value: &SharedString, _: &mut Window, cx: &mut App| {
                    let value = value.clone();
                    this.update(cx, |this, cx| {
                        if let Some(at) = this.scopes.iter().position(|s| s.id == value) {
                            this.scope = at;
                            cx.notify();
                        }
                    });
                })
        };

        let checkbox = |id: &'static str,
                        label: &'static str,
                        checked: bool,
                        cx: &mut Context<Self>,
                        apply: fn(&mut ExportOptions, bool)| {
            let this = cx.entity();
            Checkbox::new(id).label(label).checked(checked).on_change(
                move |value: &bool, _: &mut Window, cx: &mut App| {
                    let value = *value;
                    this.update(cx, |this, cx| this.edit(cx, |o| apply(o, value)));
                },
            )
        };

        let options = match self.options.format {
            ExportFormat::Csv => div()
                .flex()
                .flex_wrap()
                .items_end()
                .gap_3()
                .child(self.labelled(
                    "Delimiter",
                    div().w(px(80.)).child(self.delimiter.clone()),
                    cx,
                ))
                .child(self.labelled(
                    "NULL as",
                    div().w(px(120.)).child(self.null_text.clone()),
                    cx,
                ))
                .child(checkbox(
                    "export-header",
                    "Header row",
                    self.options.header,
                    cx,
                    |o, v| o.header = v,
                ))
                .child(checkbox(
                    "export-quote-all",
                    "Quote all",
                    self.options.quote_all,
                    cx,
                    |o, v| o.quote_all = v,
                ))
                .child(checkbox(
                    "export-crlf",
                    "CRLF",
                    self.options.crlf,
                    cx,
                    |o, v| o.crlf = v,
                ))
                .into_any_element(),
            ExportFormat::Json => div()
                .flex()
                .child(self.labelled(
                    "Layout",
                    self.select(
                        "export-json",
                        &[
                            ("array", "Array of objects"),
                            ("lines", "One object per line"),
                        ],
                        if self.options.json == JsonLayout::Array {
                            "array"
                        } else {
                            "lines"
                        },
                        200.,
                        cx,
                        |o, v| {
                            o.json = if v == "lines" {
                                JsonLayout::Lines
                            } else {
                                JsonLayout::Array
                            }
                        },
                    ),
                    cx,
                ))
                .into_any_element(),
            ExportFormat::SqlInserts => div()
                .flex()
                .flex_wrap()
                .items_end()
                .gap_3()
                .child(self.labelled("Table", div().w(px(200.)).child(self.table.clone()), cx))
                .child(self.labelled(
                    "Identifiers",
                    self.select(
                        "export-quote",
                        &[("double", "\"double\""), ("backtick", "`backtick`")],
                        if self.options.ident_quote == IdentQuote::Double {
                            "double"
                        } else {
                            "backtick"
                        },
                        130.,
                        cx,
                        |o, v| {
                            o.ident_quote = if v == "backtick" {
                                IdentQuote::Backtick
                            } else {
                                IdentQuote::Double
                            }
                        },
                    ),
                    cx,
                ))
                .child(self.labelled(
                    "Rows per INSERT",
                    self.select(
                        "export-batch",
                        &[("1", "1"), ("10", "10"), ("100", "100"), ("1000", "1000")],
                        match self.options.rows_per_insert {
                            1 => "1",
                            10 => "10",
                            100 => "100",
                            _ => "1000",
                        },
                        100.,
                        cx,
                        |o, v| o.rows_per_insert = v.parse().unwrap_or(1),
                    ),
                    cx,
                ))
                .into_any_element(),
            ExportFormat::GeoJson => div()
                .text_size(size.text_size())
                .text_color(c.muted_foreground)
                .child("A feature per row: its shape, the other columns as its properties.")
                .into_any_element(),
            ExportFormat::Markdown => div()
                .text_size(size.text_size())
                .text_color(c.muted_foreground)
                .child("A table to paste into notes or a pull request; NULL is left empty.")
                .into_any_element(),
            ExportFormat::Svg => div()
                .text_size(size.text_size())
                .text_color(c.muted_foreground)
                .child(format!(
                    "A picture of the rows in this theme's colours, up to {SVG_MAX_ROWS} of them."
                ))
                .into_any_element(),
            ExportFormat::Excel => div()
                .text_size(size.text_size())
                .text_color(c.muted_foreground)
                .child(format!(
                    "A workbook of one sheet, the column names frozen at the top: numbers \
                     and booleans as Excel's own, the rest as text (a number of more than \
                     15 digits too, as Excel would round it). A sheet holds up to {} rows \
                     and {} columns: the export stops there.",
                    XLSX_MAX_ROWS - 1,
                    XLSX_MAX_COLUMNS
                ))
                .into_any_element(),
        };

        let columns = self.columns.iter().enumerate().map(|(ix, (name, on))| {
            let this = this.clone();
            div()
                .debug_selector(move || format!("export-column-{ix}"))
                .w(px(160.))
                .child(
                    Checkbox::new(ElementId::NamedInteger("export-col".into(), ix as u64))
                        .label(name.clone())
                        .checked(*on)
                        .on_change(move |value: &bool, _: &mut Window, cx: &mut App| {
                            let value = *value;
                            this.update(cx, |this, cx| {
                                this.columns[ix].1 = value;
                                cx.notify();
                            });
                        }),
                )
        });
        let all_none = |label: &'static str, id: &'static str, on: bool, cx: &mut Context<Self>| {
            div().debug_selector(move || id.to_owned()).child(
                Button::new(id)
                    .label(label)
                    .ghost()
                    .with_size(size)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        for column in &mut this.columns {
                            column.1 = on;
                        }
                        cx.notify();
                    })),
            )
        };

        let running = self.running();
        let can_start = !running && !self.chosen_columns().is_empty() && !self.scopes.is_empty();
        let action = if running {
            Button::new("export-cancel")
                .label("Cancel")
                .outline()
                .with_size(size)
                .on_click(cx.listener(|_, _, _, cx| cx.emit(ExportEvent::Cancel)))
        } else {
            Button::new("export-start")
                .icon(IconName::Download)
                .label("Export")
                .with_size(size)
                .disabled(!can_start)
                .on_click(cx.listener(|this, _, _, cx| this.start(cx)))
        };
        let (status, bar) = match &self.state {
            ExportState::Idle => (None, None),
            ExportState::Running { done, total } => (
                Some(match total {
                    Some(total) => format!("{done} of {total} rows"),
                    None => format!("{done} rows"),
                }),
                Some(total.map_or(0.0, |t| if t == 0 { 1.0 } else { *done as f32 / t as f32 })),
            ),
            ExportState::Done(rows) => (Some(format!("Exported {}.", rows_text(*rows))), None),
            ExportState::Cancelled(rows) => {
                (Some(format!("Cancelled after {}.", rows_text(*rows))), None)
            }
            ExportState::Failed(message) => (Some(format!("Failed: {message}")), None),
        };
        let failed = matches!(self.state, ExportState::Failed(_));

        div()
            .id("export-panel")
            .debug_selector(|| "export-panel".to_owned())
            .flex()
            .flex_col()
            .gap_3()
            .text_size(size.text_size())
            .text_color(c.foreground)
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(self.labelled("Format", format_select, cx))
                    .child(self.labelled("Rows", scope_select, cx)),
            )
            .child(options)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().text_color(c.muted_foreground).child("Columns"))
                            .child(all_none("All", "export-all", true, cx))
                            .child(all_none("None", "export-none", false, cx)),
                    )
                    .child(div().flex().flex_wrap().children(columns)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .debug_selector(|| "export-action".to_owned())
                            .child(action),
                    )
                    .children(bar.map(|value| {
                        div()
                            .w(px(200.))
                            .child(Progress::new("export-progress").value(value))
                    }))
                    .children(status.map(|text| {
                        div()
                            .text_color(if failed {
                                c.destructive
                            } else {
                                c.muted_foreground
                            })
                            .child(text)
                    })),
            )
    }
}

#[cfg(test)]
mod tests;
