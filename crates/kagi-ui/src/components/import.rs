/*!
 * `ImportPanel`: reads CSV or JSON text, previews the rows and maps its
 * columns to the target table's. It never reads files: the app gives it
 * the text with [`ImportPanel::set_source`] (or rows it read itself, from
 * a format the panel doesn't know, with [`ImportPanel::set_data`]) and, on
 * [`ImportEvent::Import`], takes the reshaped rows from
 * [`ImportPanel::mapped_rows`].
 */

use std::fmt::Write as _;

use gpui::{
    App, Context, ElementId, Entity, EventEmitter, IntoElement, Render, SharedString, Subscription,
    Window, div, prelude::*, px,
};

use super::{Button, Checkbox, Column, InputEvent, Select, SelectItem, Table, TextInput};
use crate::{
    icon::IconName,
    styled::{Disableable, Sizable},
    theme::{ActiveTheme, Size},
};

mod json;
mod map;
mod parse;

pub use self::{
    json::{Json, JsonError},
    map::{apply, assign, auto_map},
    parse::{
        ImportData, ImportError, ImportFormat, ImportOptions, detect_delimiter, detect_format, read,
    },
};

const PREVIEW_ROWS: usize = 20;

/// What the user confirmed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportRequest {
    /// For each source column, the target column it fills.
    pub mapping: Vec<Option<usize>>,
}

/// Events an [`ImportPanel`] emits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportEvent {
    /// Import was pressed: read [`ImportPanel::mapped_rows`] and insert them.
    Import(ImportRequest),
}

enum Source {
    Text(SharedString),
    /// Rows the app read already, from the format it names.
    Read(SharedString),
}

/**
 * Reads rows from text and maps them onto a target table. Stateful:
 * create with `cx.new`, give the text with [`Self::set_source`], subscribe
 * to [`ImportEvent`].
 */
pub struct ImportPanel {
    targets: Vec<SharedString>,
    source: Source,
    /// `None`: guess from the text.
    chosen_format: Option<ImportFormat>,
    options: ImportOptions,
    data: Result<ImportData, ImportError>,
    mapping: Vec<Option<usize>>,
    preview: Option<Entity<Table>>,
    delimiter: Entity<TextInput>,
    null_text: Entity<TextInput>,
    size: Size,
    _subscriptions: [Subscription; 2],
}

impl ImportPanel {
    /// A panel for a table with the columns `targets`.
    #[must_use]
    pub fn new(targets: Vec<SharedString>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let delimiter = cx.new(|cx| {
            TextInput::new(window, cx)
                .default_text(",")
                .placeholder("Delimiter")
                .small()
        });
        let null_text = cx.new(|cx| TextInput::new(window, cx).placeholder("NULL text").small());
        let subscriptions = [
            cx.subscribe(&delimiter, |this, _, event: &InputEvent, cx| {
                if let InputEvent::Change(text) = event
                    && let Some(ch) = super::parse_delimiter(text)
                {
                    this.options.delimiter = ch;
                    this.reparse(cx);
                }
            }),
            cx.subscribe(&null_text, |this, _, event: &InputEvent, cx| {
                if let InputEvent::Change(text) = event {
                    this.options.null_text = (!text.is_empty()).then(|| text.to_string());
                    this.reparse(cx);
                }
            }),
        ];
        Self {
            targets,
            source: Source::Text(SharedString::default()),
            chosen_format: None,
            options: ImportOptions::default(),
            data: Ok(ImportData::default()),
            mapping: Vec::new(),
            preview: None,
            delimiter,
            null_text,
            size: Size::Small,
            _subscriptions: subscriptions,
        }
    }

    /**
     * Gives the panel the text to import (a file's contents) and reads it.
     * With the format on automatic, the format and a CSV delimiter are
     * guessed first.
     */
    pub fn set_source(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        let text = text.into();
        if self.chosen_format.is_none() && detect_format(&text) == ImportFormat::Csv {
            let delimiter = detect_delimiter(&text);
            self.options.delimiter = delimiter;
            self.delimiter
                .update(cx, |input, cx| input.set_text(delimiter.to_string(), cx));
        }
        self.source = Source::Text(text);
        self.reparse(cx);
    }

    /**
     * Gives the panel rows the app read itself (a Shapefile, say),
     * `format` naming what they came from: shown as they are, with no
     * format to choose.
     */
    pub fn set_data(
        &mut self,
        data: ImportData,
        format: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.source = Source::Read(format.into());
        self.data = Ok(data);
        self.show_data(cx);
    }

    /**
     * The rows as read.
     *
     * # Errors
     * Why the text could not be read.
     */
    pub fn data(&self) -> Result<&ImportData, &ImportError> {
        self.data.as_ref()
    }

    /// For each source column, the target column it fills.
    #[must_use]
    pub fn mapping(&self) -> &[Option<usize>] {
        &self.mapping
    }

    /**
     * Points a source column at a target column (or at nothing); another
     * source that had that target is cleared.
     */
    pub fn map_column(&mut self, source: usize, target: Option<usize>, cx: &mut Context<Self>) {
        let target = target.filter(|t| *t < self.targets.len());
        if assign(&mut self.mapping, source, target) {
            cx.notify();
        }
    }

    /// The rows reshaped to the target's columns (see [`apply`]).
    #[must_use]
    pub fn mapped_rows(&self) -> Vec<Vec<SharedString>> {
        self.data
            .as_ref()
            .map_or_default(|data| apply(data, &self.mapping, self.targets.len()))
    }

    /// `None` for rows read already, which have no format to choose.
    fn format(&self) -> Option<ImportFormat> {
        match &self.source {
            Source::Text(text) => Some(self.chosen_format.unwrap_or_else(|| detect_format(text))),
            Source::Read(_) => None,
        }
    }

    /// Reads the text again (its options changed); rows read already stay.
    fn reparse(&mut self, cx: &mut Context<Self>) {
        let Source::Text(text) = &self.source else {
            return;
        };
        self.options.format = self.chosen_format.unwrap_or_else(|| detect_format(text));
        self.data = read(text, &self.options);
        self.show_data(cx);
    }

    fn show_data(&mut self, cx: &mut Context<Self>) {
        self.mapping = self
            .data
            .as_ref()
            .map_or_default(|data| auto_map(&data.columns, &self.targets));
        self.preview = self
            .data
            .as_ref()
            .ok()
            .filter(|d| !d.columns.is_empty())
            .map(|data| {
                let columns = data
                    .columns
                    .iter()
                    .map(|c| Column::new(c.clone()))
                    .collect();
                let rows = data.rows.iter().take(PREVIEW_ROWS).cloned().collect();
                cx.new(|cx| {
                    Table::new(columns, cx)
                        .xsmall()
                        .borderless(true)
                        .resizable_columns(true)
                        .rows(rows)
                })
            });
        cx.notify();
    }

    fn can_import(&self) -> bool {
        self.data.as_ref().is_ok_and(|d| !d.rows.is_empty())
            && self.mapping.iter().any(Option::is_some)
    }

    fn import(&mut self, cx: &mut Context<Self>) {
        if self.can_import() {
            cx.emit(ImportEvent::Import(ImportRequest {
                mapping: self.mapping.clone(),
            }));
        }
    }

    fn status(&self) -> (String, bool) {
        match &self.data {
            Err(error) => (
                match error.line {
                    Some(line) => format!("Could not read it: {} (line {line})", error.message),
                    None => format!("Could not read it: {}", error.message),
                },
                true,
            ),
            Ok(data) if data.columns.is_empty() => ("Nothing to import yet.".into(), false),
            Ok(data) => {
                let mut text = format!("{} rows, {} columns.", data.rows.len(), data.columns.len());
                if data.ragged > 0 {
                    let _ = write!(
                        text,
                        " {} rows had a different number of cells; missing ones are NULL.",
                        data.ragged
                    );
                }
                (text, false)
            }
        }
    }
}

impl Sizable for ImportPanel {
    fn with_size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }
}

impl EventEmitter<ImportEvent> for ImportPanel {}

impl Render for ImportPanel {
    #[allow(clippy::too_many_lines)] // One column of controls.
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        let size = self.size;
        let this = cx.entity();
        let format = self.format();

        let format_select = {
            let this = this.clone();
            Select::new("import-format")
                .items(
                    std::iter::once(SelectItem::new("auto", "Detect")).chain(
                        [
                            ImportFormat::Csv,
                            ImportFormat::Json,
                            ImportFormat::JsonLines,
                        ]
                        .into_iter()
                        .map(|f| SelectItem::new(f.key(), f.label())),
                    ),
                )
                .value(Some(SharedString::from(
                    self.chosen_format.map_or("auto", ImportFormat::key),
                )))
                .width(px(150.))
                .with_size(size)
                .on_change(move |value: &SharedString, _: &mut Window, cx: &mut App| {
                    let choice = ImportFormat::from_key(value);
                    this.update(cx, |this, cx| {
                        this.chosen_format = choice;
                        this.reparse(cx);
                    });
                })
        };
        let labelled = |label: &'static str, control: gpui::AnyElement| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_size(size.text_size())
                        .text_color(c.muted_foreground)
                        .child(label),
                )
                .child(control)
        };
        let read_as = match &self.source {
            Source::Read(format) => Some(format.clone()),
            Source::Text(_) => None,
        };
        let csv_options = (format == Some(ImportFormat::Csv)).then(|| {
            let header = {
                let this = this.clone();
                Checkbox::new("import-header")
                    .label("Header row")
                    .checked(self.options.header)
                    .on_change(move |value: &bool, _: &mut Window, cx: &mut App| {
                        let value = *value;
                        this.update(cx, |this, cx| {
                            this.options.header = value;
                            this.reparse(cx);
                        });
                    })
            };
            div()
                .flex()
                .items_end()
                .gap_3()
                .child(labelled(
                    "Delimiter",
                    div()
                        .w(px(80.))
                        .child(self.delimiter.clone())
                        .into_any_element(),
                ))
                .child(labelled(
                    "NULL text",
                    div()
                        .w(px(120.))
                        .child(self.null_text.clone())
                        .into_any_element(),
                ))
                .child(header)
        });

        let (status, failed) = self.status();
        let mapping = self.data.as_ref().ok().map(|data| {
            data.columns
                .iter()
                .enumerate()
                .map(|(source, name)| {
                    let this = this.clone();
                    let chosen = self.mapping.get(source).copied().flatten();
                    div()
                        .debug_selector(move || format!("import-map-{source}"))
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().w(px(160.)).truncate().child(name.clone()))
                        .child(div().text_color(c.muted_foreground).child("→"))
                        .child(
                            Select::new(ElementId::NamedInteger(
                                "import-target".into(),
                                source as u64,
                            ))
                            .items(
                                std::iter::once(SelectItem::new("-", "(skip)")).chain(
                                    self.targets
                                        .iter()
                                        .enumerate()
                                        .map(|(t, n)| SelectItem::new(t.to_string(), n.clone())),
                                ),
                            )
                            .value(Some(SharedString::from(
                                chosen.map_or("-".to_owned(), |t| t.to_string()),
                            )))
                            .width(px(200.))
                            .with_size(size)
                            .on_change(
                                move |value: &SharedString, _: &mut Window, cx: &mut App| {
                                    let target = value.parse::<usize>().ok();
                                    this.update(cx, |this, cx| this.map_column(source, target, cx));
                                },
                            ),
                        )
                })
                .collect::<Vec<_>>()
        });

        div()
            .id("import-panel")
            .debug_selector(|| "import-panel".to_owned())
            .flex()
            .flex_col()
            .gap_3()
            .text_size(size.text_size())
            .text_color(c.foreground)
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap_3()
                    .child(labelled(
                        "Format",
                        match read_as {
                            Some(format) => div()
                                .debug_selector(|| "import-read-as".to_owned())
                                .h(size.control_height())
                                .flex()
                                .items_center()
                                .child(format)
                                .into_any_element(),
                            None => format_select.into_any_element(),
                        },
                    ))
                    .children(csv_options),
            )
            .child(
                div()
                    .text_color(if failed {
                        c.destructive
                    } else {
                        c.muted_foreground
                    })
                    .child(status),
            )
            .children(self.preview.clone().map(|preview| {
                div()
                    .debug_selector(|| "import-preview".to_owned())
                    .h(px(190.))
                    .border_1()
                    .border_color(c.border)
                    .child(preview)
            }))
            .children(mapping.filter(|m| !m.is_empty()).map(|rows| {
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_color(c.muted_foreground).child("Map columns"))
                    .children(rows)
            }))
            .child(
                // Not stretched to the panel's width.
                div().flex().child(
                    div().debug_selector(|| "import-action".to_owned()).child(
                        Button::new("import-start")
                            .icon(IconName::Upload)
                            .label("Import")
                            .with_size(size)
                            .disabled(!self.can_import())
                            .on_click(cx.listener(|this, _, _, cx| this.import(cx))),
                    ),
                ),
            )
    }
}

#[cfg(test)]
mod tests;
