//! The row view: the selected row's columns down a side panel, a box each, or the row as one JSON object.

use gpui::{
    App, Context, Entity, EventEmitter, SharedString, Subscription, Window, div, prelude::*,
};
use std::sync::Arc;

use kagi_core::{ResultSet, Value, column_kinds, row_json};
use ui::{
    CellEdit, DEFAULT_CELL, InputEvent, NULL_CELL, SegmentedControl, Table, TextInput, ToggleItem,
    prelude::*,
};

use super::{
    json_pane::{DataView, EditorWords, JsonPane},
    values::SidePanel,
};

/// Text longer than this (in bytes) gets a box of several lines.
const LONG: usize = 40;

/// What the row view tells its tab.
pub enum RowViewEvent {
    /// Boxes were committed with new text.
    Edited(Vec<CellEdit>),
    /// A document was edited as Extended JSON and Update pressed.
    DocumentEdited {
        /// The document as it was shown.
        original: String,
        /// The edited document.
        edited: String,
    },
}

struct RowField {
    name: SharedString,
    data_type: Option<SharedString>,
    input: Entity<TextInput>,
    /// The grid text it showed, to tell an edit from no change.
    shown: SharedString,
    editable: bool,
}

impl RowField {
    /// An empty box over NULL or a column default is no edit.
    fn edit(&self, cx: &App) -> Option<SharedString> {
        let text = self.input.read(cx).text().clone();
        let unchanged = text == self.shown || (marker(&self.shown).is_some() && text.is_empty());
        (self.editable && !unchanged).then_some(text)
    }
}

/// The placeholder a grid marker shows as: NULL, or a new row's DEFAULT.
fn marker(text: &str) -> Option<&'static str> {
    if text == NULL_CELL {
        Some("NULL")
    } else if text == DEFAULT_CELL {
        Some("DEFAULT")
    } else {
        None
    }
}

/// How the row view shows the row.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RowMode {
    /// A box per column.
    #[default]
    Fields,
    /// The row as one JSON object.
    Json,
}

impl RowMode {
    const ALL: [Self; 2] = [Self::Fields, Self::Json];

    fn label(self) -> &'static str {
        match self {
            Self::Fields => "Fields",
            Self::Json => "JSON",
        }
    }
}

/// The selected row's columns, a box each, or the row as JSON.
#[derive(Default)]
pub struct RowView {
    row: Option<usize>,
    fields: Vec<RowField>,
    subscriptions: Vec<Subscription>,
    mode: RowMode,
    source: Option<(Arc<ResultSet>, Vec<SharedString>)>,
    json: JsonPane,
    /// Whether the row is a document the tab can save (MongoDB's).
    document_editable: bool,
}

impl EventEmitter<RowViewEvent> for RowView {}

impl RowView {
    /**
     * Shows row `row` of `result` with the grid's `texts`. Nothing changes when they are
     * the ones shown, so a box being typed in stays.
     */
    pub fn show(
        &mut self,
        row: Option<usize>,
        result: &Arc<ResultSet>,
        texts: &[SharedString],
        editable: impl Fn(usize) -> bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let columns = &result.columns;
        let same = self.row == row
            && self.fields.len() == texts.len()
            && self.fields.iter().zip(texts).zip(columns).enumerate().all(
                |(column, ((field, text), def))| {
                    field.shown == *text
                        && field.name.as_ref() == def.name
                        && field.editable == editable(column)
                },
            );
        if same {
            return;
        }
        /*
         * What was typed and not committed yet goes in before the boxes go.
         * A document edited here and not updated is said to be left behind.
         */
        if self.mode == RowMode::Json && self.document_editable && self.json.is_dirty(cx) {
            window.push_toast(cx, Toast::new("The document's edits weren't saved"));
        }
        let uncommitted = self.uncommitted(cx);
        if !uncommitted.is_empty() {
            cx.emit(RowViewEvent::Edited(uncommitted));
        }
        self.row = row;
        self.fields.clear();
        self.subscriptions.clear();
        self.source = row.map(|_| (result.clone(), texts.to_vec()));
        // Only a stored document is saved: a row added in the grid isn't one.
        self.document_editable = row.is_some_and(|row| {
            result
                .documents
                .as_ref()
                .is_some_and(|docs| row < docs.len())
        }) && (0..columns.len()).any(&editable);
        self.json.invalidate();
        self.follow_json(Some(window), true, cx);
        let Some(row) = row else {
            cx.notify();
            return;
        };
        for (column, (def, text)) in columns.iter().zip(texts).enumerate() {
            let marker = marker(text);
            let can_edit = editable(column);
            // Long text gets room to read; Cmd+Enter or leaving commits it.
            let long = text.len() > LONG || text.contains('\n');
            let input = cx.new(|cx| {
                let input = TextInput::new(window, cx)
                    .small()
                    .read_only(!can_edit)
                    .placeholder(marker.unwrap_or_default());
                let mut input = if long { input.multi_line(3) } else { input };
                if marker.is_none() {
                    input.set_text(text.clone(), cx);
                    // Read from the start, not the end.
                    input.set_selection(0..0, cx);
                }
                input
            });
            self.subscriptions.push(cx.subscribe_in(
                &input,
                window,
                move |this, _, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Submit(_) | InputEvent::Blur) {
                        this.commit(row, column, cx);
                    }
                },
            ));
            self.fields.push(RowField {
                name: def.name.clone().into(),
                data_type: def.data_type.clone().map(Into::into),
                input,
                shown: text.clone(),
                editable: can_edit,
            });
        }
        cx.notify();
    }

    fn commit(&mut self, row: usize, column: usize, cx: &mut Context<Self>) {
        if let Some(value) = self.fields.get(column).and_then(|field| field.edit(cx)) {
            cx.emit(RowViewEvent::Edited(vec![CellEdit { row, column, value }]));
        }
    }

    /// Each box holding text not committed yet, as a grid edit.
    pub fn uncommitted(&self, cx: &App) -> Vec<CellEdit> {
        let Some(row) = self.row else {
            return Vec::new();
        };
        self.fields
            .iter()
            .enumerate()
            .filter_map(|(column, field)| {
                Some(CellEdit {
                    row,
                    column,
                    value: field.edit(cx)?,
                })
            })
            .collect()
    }

    /// Shows the row as `mode`.
    pub fn set_mode(&mut self, mode: RowMode, window: &mut Window, cx: &mut Context<Self>) {
        self.mode = mode;
        self.follow_json(Some(window), false, cx);
        cx.notify();
    }

    fn update_document(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let (Some(edited), Some(original)) = (self.json.edited(cx), self.document()) else {
            return;
        };
        cx.emit(RowViewEvent::DocumentEdited { original, edited });
    }

    fn cancel_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.json.invalidate();
        self.follow_json(Some(window), true, cx);
        cx.notify();
    }

    fn document(&self) -> Option<String> {
        let (result, _) = self.source.as_ref()?;
        result.documents.as_ref()?.get(self.row?).cloned()
    }

    /// A binary cell gives its whole bytes, which the grid only shows the start of.
    fn follow_json(&mut self, window: Option<&mut Window>, replace: bool, cx: &mut Context<Self>) {
        if self.mode != RowMode::Json {
            return;
        }
        let json = self.document().unwrap_or_else(|| self.row_json());
        self.json.set_view(DataView::Json);
        self.json.set_words(EditorWords::DOCUMENT);
        self.json
            .show(&json, self.document_editable, replace, window, cx);
        self.json.watch(cx);
    }

    fn row_json(&self) -> String {
        match (&self.source, self.row) {
            (Some((result, texts)), Some(row)) => {
                let stored = result.rows.get(row);
                let cells: Vec<Option<String>> = texts
                    .iter()
                    .enumerate()
                    .map(
                        |(ix, text)| match stored.and_then(|values| values.get(ix)) {
                            Some(bytes @ Value::Bytes(_)) => bytes.export_text().map(Into::into),
                            _ => marker(text).is_none().then(|| text.to_string()),
                        },
                    )
                    .collect();
                let cells: Vec<Option<&str>> = cells.iter().map(Option::as_deref).collect();
                let kinds = column_kinds(&result.columns, &result.rows);
                row_json(&result.columns, &kinds, &cells)
            }
            _ => String::new(),
        }
    }

    /// The row as JSON, for tests.
    #[cfg(test)]
    pub fn json_text(&self, cx: &App) -> Option<String> {
        self.json.text(cx)
    }

    /// The row shown and its boxes' texts, for tests.
    #[cfg(test)]
    pub fn shown(&self, cx: &App) -> Option<(usize, Vec<String>)> {
        Some((
            self.row?,
            self.fields
                .iter()
                .map(|field| field.input.read(cx).text().to_string())
                .collect(),
        ))
    }

    /// Box `column`, for tests to type into.
    #[cfg(test)]
    pub fn input(&self, column: usize) -> Option<Entity<TextInput>> {
        self.fields.get(column).map(|field| field.input.clone())
    }
}

impl Render for RowView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        let title: SharedString = match self.row {
            Some(row) => format!("Row {}", row + 1).into(),
            None => "No row".into(),
        };
        div()
            .id("row-view")
            .size_full()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .border_l_1()
            .border_color(c.border)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(Size::Small.control_height())
                    .px_2()
                    .border_b_1()
                    .border_color(c.border)
                    .justify_between()
                    .text_xs()
                    .text_color(c.muted_foreground)
                    .child(title)
                    .child(
                        SegmentedControl::new("row-mode")
                            .xsmall()
                            .items(
                                RowMode::ALL.map(|m| ToggleItem::new(m.label()).label(m.label())),
                            )
                            .value(self.mode.label())
                            .on_change(cx.listener(|this, value: &SharedString, window, cx| {
                                if let Some(mode) = RowMode::ALL
                                    .into_iter()
                                    .find(|m| m.label() == value.as_ref())
                                {
                                    this.set_mode(mode, window, cx);
                                }
                            })),
                    ),
            )
            .when(self.mode == RowMode::Json, |this| {
                this.child(div().flex_1().min_h_0().child(self.json.wrap(
                    div().into_any_element(),
                    cx.entity().downgrade(),
                    (Self::update_document, Self::cancel_document),
                    cx,
                )))
            })
            .when(self.mode == RowMode::Fields, |this| {
                this.children(self.fields.iter().map(|field| {
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .px_2()
                        .py_1()
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .text_xs()
                                .child(field.name.clone())
                                .children(field.data_type.clone().map(|data_type| {
                                    div().text_color(c.muted_foreground).child(data_type)
                                })),
                        )
                        .child(field.input.clone())
                }))
            })
    }
}

/// The row view beside a tab's grid: shown or not.
#[derive(Default)]
pub struct RowPane {
    view: Option<Entity<RowView>>,
}

impl RowPane {
    /// Whether the row view is shown.
    pub fn is_shown(&self) -> bool {
        self.view.is_some()
    }

    /// The view, while it is shown.
    pub fn view(&self) -> Option<&Entity<RowView>> {
        self.view.as_ref()
    }

    /// Shows the row view, or hides it; returns it when it is new, for the tab to listen to.
    pub fn toggle(&mut self, cx: &mut App) -> Option<Entity<RowView>> {
        if self.view.take().is_some() {
            return None;
        }
        let view = cx.new(|_| RowView::default());
        self.view = Some(view.clone());
        Some(view)
    }

    /// Shows the row of the grid's cell in front; `editable(column)` says which boxes take edits.
    pub fn follow(
        &self,
        grid: Option<&Entity<Table>>,
        result: &Arc<ResultSet>,
        editable: impl Fn(usize) -> bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(view) = &self.view else {
            return;
        };
        let (row, texts) = grid
            .and_then(|grid| {
                let grid = grid.read(cx);
                let (row, _) = grid.cursor_cell()?;
                Some((Some(row), grid.row(row)?.to_vec()))
            })
            .unwrap_or_default();
        view.update(cx, |view, cx| {
            view.show(row, result, &texts, editable, window, cx);
        });
    }

    /// The view as a panel, while it is shown.
    pub fn panel(&self) -> Option<SidePanel> {
        self.view.clone().map(|view| SidePanel {
            content: view.into_any_element(),
            width: 28.,
        })
    }
}
