//! The value viewer: a panel beside a result grid showing the cell in front whole (ui's `ValueView`).

use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, Entity, KeyBinding, SharedString, actions, prelude::*,
};
use kagi_core::{ResultSet, Shape, ShapePart, Value, is_spatial, parse_shape};
use ui::{
    NULL_CELL, ResizablePanel, ResizablePanelGroup, ShapeView, ShapeViewPart, Table, TableEvent,
    ValueView,
};

use super::results::loaded_value;

actions!(values, [ClosePanels]);

/**
 * Registers Esc closing a tab's panels: a fixed key, like closing a dialog, so no rebindable
 * shortcut. With none open the key goes on to the grid, which clears its selection.
 */
pub fn init(cx: &mut App) {
    cx.bind_keys(
        ["TableTab", "TableTab > Table", "QueryTab > Table"]
            .map(|context| KeyBinding::new("escape", ClosePanels, Some(context))),
    );
}

/// Whether `event` may have moved the grid's cell in front.
pub fn moves_cursor(event: &TableEvent) -> bool {
    matches!(
        event,
        TableEvent::Select(_) | TableEvent::RangeChange | TableEvent::SelectionChange
    )
}

/// The value viewer beside a tab's grid: shown or not, and the cell it shows.
#[derive(Default)]
pub struct ValuePane {
    viewer: Option<Entity<ValueView>>,
    /// The cell shown and its grid text when it was shown.
    shown: Option<(usize, usize, SharedString)>,
    /// Shared, so each redraw copies nothing.
    shape: Option<Arc<[ShapeViewPart]>>,
}

impl ValuePane {
    /// Whether the viewer is shown.
    pub fn is_shown(&self) -> bool {
        self.viewer.is_some()
    }

    /// The viewer, while it is shown.
    #[cfg(test)]
    pub fn viewer(&self) -> Option<&Entity<ValueView>> {
        self.viewer.as_ref()
    }

    /// Shows the viewer, or hides it.
    pub fn toggle(&mut self, cx: &mut App) {
        self.shown = None;
        self.viewer = if self.viewer.is_some() {
            None
        } else {
            Some(cx.new(ValueView::new))
        };
    }

    /// Shows `value` whole until the next [`Self::follow`]; nothing while the viewer is hidden.
    pub fn show_value(&mut self, value: &Value, cx: &mut App) {
        self.show(value_shown(value), cx);
    }

    /// Shows a file's bytes: drawn when they are a picture, even one that reads as text (an SVG).
    pub fn show_file(&mut self, value: &Value, cx: &mut App) {
        match value {
            Value::Bytes(bytes) if ValueView::draws_image(bytes) => {
                self.show(Shown::Bytes(bytes.clone()), cx);
            }
            other => self.show_value(other, cx),
        }
    }

    /// Shows `text`, e.g. why there is no value to show.
    pub fn show_text(&mut self, text: impl Into<SharedString>, cx: &mut App) {
        self.show(Shown::Text(text.into()), cx);
    }

    fn show(&mut self, shown: Shown, cx: &mut App) {
        let Some(viewer) = &self.viewer else {
            return;
        };
        self.shown = None;
        self.shape = None;
        viewer.update(cx, |viewer, cx| match shown {
            Shown::Null => viewer.set_value(NULL_CELL, cx),
            Shown::Text(text) => viewer.set_text(text, cx),
            Shown::Bytes(bytes) => viewer.set_bytes(bytes, cx),
        });
    }

    /// Shows the grid's cell in front: its value as loaded in `result`, or the text it was edited to.
    pub fn follow(&mut self, rows: Option<(&Entity<Table>, &ResultSet)>, cx: &mut App) {
        let (true, Some((grid, result))) = (self.viewer.is_some(), rows) else {
            return;
        };
        let grid = grid.read(cx);
        let cell = grid
            .cursor_cell()
            .and_then(|(row, column)| Some((row, column, grid.row(row)?.get(column)?.clone())));
        if cell.is_some() && cell == self.shown {
            return;
        }
        let shown = cell.as_ref().map_or(
            Shown::Text(SharedString::default()),
            |(row, column, text)| cell_value(*row, *column, text, result),
        );
        self.show(shown, cx);
        self.shape = cell
            .as_ref()
            .and_then(|(_, column, text)| spatial_parts(result, *column, text));
        self.shown = cell;
    }

    /// The viewer as a panel, while it is shown.
    pub fn panel(&self) -> Option<SidePanel> {
        let viewer = self.viewer.clone()?;
        let content = match &self.shape {
            Some(parts) => ResizablePanelGroup::vertical("value-shape-split")
                .child(
                    ResizablePanel::new()
                        .default_size(SHAPE_SHARE)
                        .min_size(15.)
                        .child(ShapeView::new(parts.clone()).size_full()),
                )
                .child(ResizablePanel::new().min_size(20.).child(viewer))
                .into_any_element(),
            None => viewer.into_any_element(),
        };
        Some(SidePanel {
            content,
            width: VALUE_WIDTH,
        })
    }
}

/// A panel beside a grid, and the share of the width it starts at.
pub struct SidePanel {
    pub content: AnyElement,
    /// Percent of the tab's width.
    pub width: f32,
}

/// Percent of the value viewer's height a shape's drawing starts at.
const SHAPE_SHARE: f32 = 45.;

/// The value viewer's starting width.
pub const VALUE_WIDTH: f32 = 40.;

/// `grid` with `panels` beside it, each resizable; the grid alone without any.
pub fn with_panels(id: &'static str, grid: AnyElement, panels: Vec<SidePanel>) -> AnyElement {
    if panels.is_empty() {
        return grid;
    }
    panels
        .into_iter()
        .fold(
            ResizablePanelGroup::horizontal(id)
                .child(ResizablePanel::new().min_size(30.).child(grid)),
            |group, panel| {
                group.child(
                    ResizablePanel::new()
                        .default_size(panel.width)
                        .min_size(12.)
                        .max_size(60.)
                        .child(panel.content),
                )
            },
        )
        .into_any_element()
}

/// Only a spatial column's text is read as a shape.
fn spatial_parts(result: &ResultSet, column: usize, text: &str) -> Option<Arc<[ShapeViewPart]>> {
    let spatial = result
        .columns
        .get(column)
        .and_then(|column| column.data_type.as_deref())
        .is_some_and(is_spatial);
    shape_parts(spatial.then_some(text)?)
}

fn shape_parts(text: &str) -> Option<Arc<[ShapeViewPart]>> {
    let shape = parse_shape(text)?;
    (!shape.parts.is_empty()).then(|| view_parts(shape))
}

/// `shape`'s parts as ui draws them.
pub(in crate::views::workspace) fn view_parts(shape: Shape) -> Arc<[ShapeViewPart]> {
    shape.parts.into_iter().map(view_part).collect()
}

/// One part of a shape as ui draws it.
pub(in crate::views::workspace) fn view_part(part: ShapePart) -> ShapeViewPart {
    match part {
        ShapePart::Point((x, y)) => ShapeViewPart::Point(x, y),
        ShapePart::Line(coords) => ShapeViewPart::Line(coords),
        ShapePart::Polygon(rings) => ShapeViewPart::Polygon(rings),
    }
}

#[derive(Debug, PartialEq)]
enum Shown {
    Null,
    Text(SharedString),
    /// Binary bytes, whole (the grid cuts them).
    Bytes(Vec<u8>),
}

fn cell_value(row: usize, column: usize, shown: &SharedString, result: &ResultSet) -> Shown {
    match loaded_value(row, column, shown, result) {
        Some(value) => value_shown(value),
        None if *shown == NULL_CELL => Shown::Null,
        None => Shown::Text(shown.clone()),
    }
}

/// A value as the viewer takes it: bytes that are text as text.
fn value_shown(value: &Value) -> Shown {
    match value {
        Value::Null => Shown::Null,
        Value::Bytes(bytes) => match value.bytes_as_text() {
            Some(text) => Shown::Text(text.to_owned().into()),
            None => Shown::Bytes(bytes.clone()),
        },
        other => Shown::Text(other.export_text().unwrap_or_default().into_owned().into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::workspace::panes::results::value_cell;

    #[test]
    fn a_cell_shows_its_value_whole_or_as_edited() {
        let bytes = Value::Bytes(vec![0xab; 100]);
        let path = Value::Bytes(b"a/b.txt".to_vec());
        let json = Value::Text(r#"{"a":1}"#.into());
        let result = ResultSet {
            rows: vec![vec![bytes.clone(), path.clone(), json.clone(), Value::Null]],
            ..ResultSet::default()
        };
        let at = |column: usize, value: &Value| cell_value(0, column, &value_cell(value), &result);
        assert_eq!(at(0, &bytes), Shown::Bytes(vec![0xab; 100]));
        assert_eq!(
            at(1, &path),
            Shown::Text("a/b.txt".into()),
            "bytes that are text"
        );
        assert_eq!(at(2, &json), Shown::Text(r#"{"a":1}"#.into()));
        assert_eq!(at(3, &Value::Null), Shown::Null);
        assert_eq!(
            cell_value(0, 2, &"b".into(), &result),
            Shown::Text("b".into())
        );
        assert_eq!(cell_value(0, 2, &NULL_CELL.into(), &result), Shown::Null);
        assert_eq!(
            cell_value(5, 0, &"new".into(), &result),
            Shown::Text("new".into())
        );
    }

    #[test]
    fn only_a_spatial_column_s_shape_is_drawn() {
        let column = |name: &str, data_type: Option<&str>| kagi_core::Column {
            name: name.into(),
            data_type: data_type.map(str::to_owned),
        };
        let result = ResultSet {
            columns: vec![
                column("place", Some("geometry")),
                column("note", Some("text")),
                column("unknown", None),
            ],
            ..ResultSet::default()
        };
        let point = "SRID=4326;POINT(106.8272 -6.1754)";
        assert_eq!(
            spatial_parts(&result, 0, point).as_deref(),
            Some([ShapeViewPart::Point(106.8272, -6.1754)].as_slice())
        );
        assert_eq!(spatial_parts(&result, 1, point), None);
        assert_eq!(spatial_parts(&result, 2, point), None);
        for text in ["POINT EMPTY", "not a shape", NULL_CELL] {
            assert_eq!(spatial_parts(&result, 0, text), None, "{text}");
        }
        assert_eq!(spatial_parts(&result, 9, point), None);
    }
}
