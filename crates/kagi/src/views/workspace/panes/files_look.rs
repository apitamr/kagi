/*!
 * A bucket's objects drawn as a file browser. The grid keeps each value's own text
 * (what copying, the value panel and edits read); only its columns draw it differently.
 */

use gpui::{AnyElement, App, SharedString, div, prelude::*};
use kagi_core::{ResultSet, Value, size_text};
use ui::{CellContext, Column as GridColumn, Icon, IconName, NULL_CELL, prelude::*};

/// Kept out of sight: rows are opened by these rather than read, and the icon shows the kind.
const LINKS: [&str; 3] = ["path", "folder", "kind"];

const NAME_WIDTH: f32 = 320.;

const NONE: &str = "\u{2014}";

/// `grid`, the column `name` of a bucket's objects, drawn as a file browser draws it.
pub fn column(name: &str, grid: GridColumn) -> GridColumn {
    match name {
        "name" => grid
            .width(gpui::px(NAME_WIDTH))
            .render(|cell, _, cx| name_cell(cell, cx)),
        "size" => grid
            .align_end()
            .render(|cell, _, cx| text(cell, shown_size(&cell.value), cx)),
        "modified" => {
            // Read once: every cell drawn would read it again.
            let zone = jiff::tz::TimeZone::system();
            grid.render(move |cell, _, cx| text(cell, shown_time(&cell.value, &zone), cx))
        }
        "type" => grid.render(|cell, _, cx| text(cell, None, cx)),
        _ => grid,
    }
}

/// The columns of `result` kept out of sight: the links, and the content while no row has any.
pub fn hidden(result: &ResultSet) -> Vec<usize> {
    let content = content_column(result).filter(|(_, shown)| !shown);
    result
        .columns
        .iter()
        .enumerate()
        .filter(|(_, column)| LINKS.contains(&column.name.as_str()))
        .map(|(ix, _)| ix)
        .chain(content.map(|(ix, _)| ix))
        .collect()
}

/// The content column of `result`, and whether it shows: while a row has some.
pub fn content_column(result: &ResultSet) -> Option<(usize, bool)> {
    let ix = result.columns.iter().position(|c| c.name == "content")?;
    let some = result
        .rows
        .iter()
        .any(|row| row.get(ix).is_some_and(|value| *value != Value::Null));
    Some((ix, some))
}

fn name_cell(cell: &CellContext, cx: &App) -> AnyElement {
    let name = cell.value.strip_suffix('/');
    let folder = name.is_some();
    let shown: SharedString =
        name.map_or_else(|| cell.value.clone(), |name| name.to_owned().into());
    div()
        .flex()
        .items_center()
        .gap_1p5()
        .min_w_0()
        .child(
            Icon::new(if folder {
                IconName::Folder
            } else {
                IconName::File
            })
            .xsmall()
            .color(cx.theme().colors.muted_foreground),
        )
        .child(div().min_w_0().truncate().child(shown))
        .into_any_element()
}

fn text(cell: &CellContext, shown: Option<String>, cx: &App) -> AnyElement {
    let line = div().min_w_0().truncate();
    if cell.value == NULL_CELL {
        return line
            .text_color(cx.theme().colors.muted_foreground)
            .child(NONE)
            .into_any_element();
    }
    let shown: SharedString = shown.map_or_else(|| cell.value.clone(), Into::into);
    line.child(shown).into_any_element()
}

fn shown_size(value: &str) -> Option<String> {
    value.parse().ok().map(size_text)
}

/// A time S3 sends as people read it in the system's time zone; `None` when it can't be read.
pub fn time_text(value: &str) -> Option<String> {
    shown_time(value, &jiff::tz::TimeZone::system())
}

fn shown_time(value: &str, zone: &jiff::tz::TimeZone) -> Option<String> {
    let time: jiff::Timestamp = value.parse().ok()?;
    Some(
        time.to_zoned(zone.clone())
            .strftime("%Y-%m-%d %H:%M")
            .to_string(),
    )
}

#[cfg(test)]
mod tests {
    use kagi_core::Column;

    use super::*;

    #[test]
    fn sizes_and_times_read_as_people_read_them() {
        assert_eq!(shown_size("7").as_deref(), Some("7 B"));
        assert_eq!(shown_size("493670").as_deref(), Some("482.1 KB"));
        assert_eq!(shown_size("seven"), None);
        let jakarta = jiff::tz::TimeZone::get("Asia/Jakarta").unwrap();
        assert_eq!(
            shown_time("2026-10-23T16:47:05.000Z", &jakarta).as_deref(),
            Some("2026-10-23 23:47")
        );
        assert_eq!(
            shown_time("2026-10-23T16:47:05Z", &jiff::tz::TimeZone::UTC).as_deref(),
            Some("2026-10-23 16:47")
        );
        assert_eq!(shown_time("yesterday", &jakarta), None);
    }

    #[test]
    fn links_are_hidden_and_content_while_no_row_has_any() {
        let result = |content: Value| ResultSet {
            columns: ["name", "content", "path", "folder"]
                .map(|name| Column {
                    name: name.into(),
                    data_type: None,
                })
                .into(),
            rows: vec![vec![
                Value::Text("a.txt".into()),
                content,
                Value::Text("a.txt".into()),
                Value::Text(String::new()),
            ]],
            ..ResultSet::default()
        };
        let mut folder = hidden(&result(Value::Null));
        folder.sort_unstable();
        assert_eq!(folder, [1, 2, 3]);
        assert_eq!(hidden(&result(Value::Bytes(b"hi".to_vec()))), [2, 3]);
    }
}
