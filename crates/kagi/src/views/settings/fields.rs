//! Settings' fields: each changes one preference through `app_settings::change`.

use gpui::{App, Entity, SharedString, div, prelude::*, px};
use kagi_core::{
    Confirmations, GridDensity, LINE_SPACINGS, ScriptErrors, Settings, TAB_SIZES, UiSize, grouped,
};
use ui::prelude::*;

use super::switch_row;
use crate::{platform::fonts::Installed, state::app_settings};

const FONT_WIDTH: f32 = 260.;
const SCALE_WIDTH: f32 = 84.;
const NUMBER_WIDTH: f32 = 120.;
/// The Select value standing for "no font of its own".
const DEFAULT_FONT: &str = "";
const FONT_SIZES: [u16; 12] = [9, 10, 11, 12, 13, 14, 15, 16, 18, 20, 22, 24];
const SPACINGS: [u16; 7] = [100, 120, 140, 150, 160, 180, 200];
const ROW_LIMITS: [usize; 6] = [100, 500, 1000, 5000, 10_000, 50_000];
const PAGE_SIZES: [usize; 5] = [100, 200, 500, 1000, 5000];

fn items(
    options: impl IntoIterator<Item = (SharedString, SharedString)>,
) -> impl Iterator<Item = SelectItem> {
    options
        .into_iter()
        .map(|(value, label)| SelectItem::new(value, label))
}

/// A value not offered (hand-edited, a font since removed) is listed too, so it still shows.
fn choice(
    id: &'static str,
    options: impl IntoIterator<Item = SelectItem>,
    value: impl Into<SharedString>,
    width: f32,
    set: impl Fn(&str, &mut Settings) + 'static,
) -> Select {
    let value = value.into();
    let mut options: Vec<_> = options.into_iter().collect();
    if !options.iter().any(|offered| *offered.value() == value) {
        options.push(SelectItem::new(value.clone(), value.clone()));
    }
    Select::new(id)
        .items(options)
        .value(Some(value))
        .width(px(width))
        .small()
        .on_change(move |value: &SharedString, window, cx| {
            app_settings::change(|settings| set(value, settings), window, cx);
        })
}

/// Copies one field's part of the defaults (the second) over the settings.
pub(super) type Reset = fn(&mut Settings, &Settings);

/// `field` with a reset icon while its part of the settings differs from the default.
pub(super) fn resettable(field: Field, id: &'static str, reset: Reset, cx: &App) -> Field {
    let current = app_settings::current(cx);
    let mut reset_to = current.clone();
    reset(&mut reset_to, &Settings::default());
    if reset_to == *current {
        return field;
    }
    field.reset(id, move |window, cx| {
        app_settings::change(|settings| reset(settings, &Settings::default()), window, cx);
    })
}

/// A switch for an on/off preference, set by `set`.
pub(super) fn toggle(id: &'static str, on: bool, set: fn(&mut Settings, bool)) -> impl IntoElement {
    switch_row(
        Switch::new(id)
            .checked(on)
            .on_change(move |on, window, cx| {
                let on = *on;
                app_settings::change(|settings| set(settings, on), window, cx);
            }),
    )
}

/// The whole UI's size: a preset, or Custom with its own text size.
pub(super) fn ui_size_field(cx: &App) -> Field {
    let current = app_settings::ui_size(cx);
    Field::new(
        SegmentedControl::new("ui-size")
            .items(UiSize::ALL.map(|size| ToggleItem::new(size.key()).label(size.label())))
            .value(current.key())
            .small()
            .on_change(|key: &SharedString, window, cx| {
                let Some(size) = UiSize::from_key(key) else {
                    return;
                };
                app_settings::change(
                    |settings| {
                        // Custom starts where the UI is, so nothing jumps.
                        if size == UiSize::Custom && settings.ui_text_size.is_none() {
                            settings.ui_text_size = Some(settings.ui_size.text_size());
                        }
                        settings.ui_size = size;
                    },
                    window,
                    cx,
                );
            }),
    )
    .label("Size")
    .description("Controls and text, in every window.")
}

/// The custom size's text size in pixels; only while Custom is picked.
pub(super) fn ui_text_size_field(input: &Entity<NumberInput>, cx: &App) -> Option<Field> {
    (app_settings::ui_size(cx) == UiSize::Custom).then(|| {
        Field::new(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .child(div().w(px(SCALE_WIDTH)).child(input.clone()))
                .child(
                    div()
                        .text_size(cx.theme().metrics.font_size_sm)
                        .text_color(cx.theme().colors.muted_foreground)
                        .child("px"),
                ),
        )
        .label("Text size")
        .description("9 to 18 pixels; controls and spacing follow.")
    })
}

/// The UI's font: the bundled one, the system's, or any installed font.
pub(super) fn ui_font_field(fonts: &Installed, cx: &App) -> Field {
    let current = app_settings::ui_font(cx)
        .filter(|font| font != ui::theme::FONT_FAMILY)
        .unwrap_or_default();
    let group = |names: &[SharedString], group: &'static str| {
        names
            .iter()
            .filter(|f| f.as_ref() != ui::theme::FONT_FAMILY)
            .map(move |f| SelectItem::new(f.clone(), f.clone()).group(group))
            .collect::<Vec<_>>()
    };
    let options = [
        SelectItem::new(
            DEFAULT_FONT,
            format!("{} (bundled)", ui::theme::FONT_FAMILY),
        ),
        SelectItem::new(crate::theme::SYSTEM_FONT, "System font"),
    ]
    .into_iter()
    .chain(group(&fonts.monospace, "Monospace"))
    .chain(group(&fonts.proportional, "Other"));
    Field::new(
        choice(
            "ui-font",
            options,
            current,
            FONT_WIDTH,
            |value, settings| {
                settings.ui_font = (!value.is_empty()).then(|| value.to_owned());
            },
        )
        .searchable(true)
        .search_placeholder("Search fonts"),
    )
    .label("Font")
    .description("Labels, buttons and menus. Data and SQL stay monospace.")
}

/// The editor's font: a monospace one, as it places the caret by columns.
pub(super) fn editor_font_field(monospace: &[SharedString], cx: &App) -> Field {
    let current = app_settings::editor(cx).font.unwrap_or_default();
    let options = items(
        std::iter::once((
            SharedString::from(DEFAULT_FONT),
            SharedString::from(format!("{} (bundled)", ui::theme::MONO_FONT_FAMILY)),
        ))
        .chain(monospace.iter().map(|f| (f.clone(), f.clone()))),
    );
    Field::new(
        choice(
            "editor-font",
            options,
            current,
            FONT_WIDTH,
            |value, settings| {
                settings.editor.font = (!value.is_empty()).then(|| value.to_owned());
            },
        )
        .searchable(true)
        .search_placeholder("Search fonts"),
    )
    .label("Font")
    .description("The SQL editor's font; monospace only.")
}

/// The editor's text size and line spacing, side by side.
pub(super) fn editor_text_field(cx: &App) -> Field {
    let editor = app_settings::editor(cx);
    let sizes = FONT_SIZES.map(|size| (size.to_string().into(), format!("{size} pt").into()));
    let spacings = SPACINGS.map(|percent| {
        (
            percent.to_string().into(),
            format!("{:.1}\u{d7}", f32::from(percent) / 100.0).into(),
        )
    });
    let size = choice(
        "editor-font-size",
        items(sizes),
        editor.font_size().to_string(),
        NUMBER_WIDTH,
        |value, settings| {
            if let Ok(size) = value.parse() {
                settings.editor.font_size = size;
            }
        },
    );
    let spacing = choice(
        "editor-line-spacing",
        items(spacings),
        editor
            .line_spacing
            .clamp(*LINE_SPACINGS.start(), *LINE_SPACINGS.end())
            .to_string(),
        NUMBER_WIDTH,
        |value, settings| {
            if let Ok(percent) = value.parse() {
                settings.editor.line_spacing = percent;
            }
        },
    );
    Field::new(
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(size)
            .child(spacing),
    )
    .label("Text")
    .description("The editor's font size and the space between its lines.")
}

/// How many columns a tab takes.
pub(super) fn tab_size_field(cx: &App) -> Field {
    let current = app_settings::editor(cx).tab_size();
    Field::new(
        SegmentedControl::new("tab-size")
            .items(TAB_SIZES.map(|size| ToggleItem::new(size.to_string()).label(size.to_string())))
            .value(current.to_string())
            .small()
            .on_change(|value: &SharedString, window, cx| {
                if let Ok(size) = value.parse() {
                    app_settings::change(|settings| settings.editor.tab_size = size, window, cx);
                }
            }),
    )
    .label("Tab size")
    .description("Columns a tab takes, and how far Tab indents.")
}

/// Omarchy's theme in place of the ones picked here, where Omarchy is.
pub(super) fn follow_omarchy_field(cx: &App) -> Option<Field> {
    let installed = dirs::home_dir().is_some_and(|home| kagi_core::omarchy_dir(&home).is_dir());
    installed.then(|| {
        Field::new(toggle(
            "follow-omarchy",
            app_settings::current(cx).follow_omarchy,
            |s, on| s.follow_omarchy = on,
        ))
        .label("Follow Omarchy")
        .description(
            "Show Omarchy's current theme, light or dark as it is, and switch when it does. Picking a theme here stops following it.",
        )
    })
}

/// Long lines wrap.
pub(super) fn soft_wrap_field(cx: &App) -> Field {
    Field::new(toggle(
        "soft-wrap",
        app_settings::editor(cx).soft_wrap,
        |s, on| {
            s.editor.soft_wrap = on;
        },
    ))
    .label("Soft wrap")
    .description("Long lines wrap at the editor's edge instead of scrolling sideways.")
}

/// Line numbers in the gutter.
pub(super) fn line_numbers_field(cx: &App) -> Field {
    Field::new(toggle(
        "line-numbers",
        app_settings::editor(cx).line_numbers,
        |s, on| {
            s.editor.line_numbers = on;
        },
    ))
    .label("Line numbers")
    .description("Numbers in the editor's gutter.")
}

/// SQL checked as it is typed.
pub(super) fn check_sql_field(cx: &App) -> Field {
    Field::new(toggle(
        "check-sql",
        app_settings::editor(cx).check_sql,
        |s, on| {
            s.editor.check_sql = on;
        },
    ))
    .label("Check SQL")
    .description(
        "Underlines syntax errors as you type, and tables and columns the schema doesn't have.",
    )
}

/// The grids' row height.
pub(super) fn density_field(cx: &App) -> Field {
    let current = app_settings::grid_density(cx);
    Field::new(
        SegmentedControl::new("grid-density")
            .items(GridDensity::ALL.map(|d| ToggleItem::new(d.key()).label(d.label())))
            .value(current.key())
            .small()
            .on_change(|key: &SharedString, window, cx| {
                if let Some(density) = GridDensity::from_key(key) {
                    app_settings::change(|settings| settings.grid_density = density, window, cx);
                }
            }),
    )
    .label("Rows")
    .description("How tall the rows of results and tables are.")
}

/// What a script does when a statement fails.
pub(super) fn script_errors_field(cx: &App) -> Field {
    let current = app_settings::query(cx).script_errors;
    Field::new(
        SegmentedControl::new("script-errors")
            .items(ScriptErrors::ALL.map(|c| ToggleItem::new(c.key()).label(c.label())))
            .value(current.key())
            .small()
            .on_change(|key: &SharedString, window, cx| {
                if let Some(choice) = ScriptErrors::from_key(key) {
                    app_settings::change(|s| s.query.script_errors = choice, window, cx);
                }
            }),
    )
    .label("When a script fails")
    .description("Whether Run script stops at a failed statement or runs the rest.")
}

/// Whether a table's rows have their SQL over them.
pub(super) fn table_sql_field(cx: &App) -> Field {
    let on = app_settings::query(cx).table_sql;
    Field::new(toggle("table-sql", on, |s, on| s.query.table_sql = on))
        .label("SQL over a table's rows")
        .description("Shows the statement a table's page is read with, to edit and run in place.")
}

/// How many rows a query shows, and a table page holds.
pub(super) fn limits_fields(cx: &App) -> [Field; 2] {
    let query = app_settings::query(cx);
    let options = |values: &[usize]| {
        values
            .iter()
            .map(|n| {
                (
                    SharedString::from(n.to_string()),
                    SharedString::from(grouped(*n as u64)),
                )
            })
            .collect::<Vec<_>>()
    };
    [
        Field::new(choice(
            "row-limit",
            items(options(&ROW_LIMITS)),
            query.row_limit().to_string(),
            NUMBER_WIDTH,
            |value, settings| {
                if let Ok(limit) = value.parse() {
                    settings.query.row_limit = limit;
                }
            },
        ))
        .label("Query rows")
        .description("Rows a query tab shows at most; the status bar says when a result is cut."),
        Field::new(choice(
            "page-size",
            items(options(&PAGE_SIZES)),
            query.page_size().to_string(),
            NUMBER_WIDTH,
            |value, settings| {
                if let Ok(size) = value.parse() {
                    settings.query.page_size = size;
                }
            },
        ))
        .label("Page size")
        .description("Rows in a table tab's page."),
    ]
}

fn unsaved_form_warning(asks: kagi_core::Confirmations, cx: &App) -> Field {
    resettable(
        Field::new(toggle("confirm-form", asks.discard_form, |s, on| {
            s.confirm.discard_form = on;
        }))
        .label("Close an unsaved connection form")
        .description("Ask before what you typed in a connection form is lost."),
        "reset-confirm-form",
        |s, d| s.confirm.discard_form = d.confirm.discard_form,
        cx,
    )
}

/// `form` with the warnings' switches: about the app, then about data.
pub(super) fn warnings(form: Form, cx: &App) -> Form {
    let asks = app_settings::confirm(cx);
    let delete = Field::new(toggle("confirm-delete", asks.delete_connection, |s, on| {
        s.confirm.delete_connection = on;
    }))
    .label("Delete a connection")
    .description("Ask before removing a saved connection and its password.");
    let discard = Field::new(toggle("confirm-discard", asks.discard_edits, |s, on| {
        s.confirm.discard_edits = on;
    }))
    .label("Discard changes")
    .description("Ask before unapplied edits or an open transaction are lost.");
    let unsaved = Field::new(toggle("confirm-unsaved", asks.close_unsaved, |s, on| {
        s.confirm.close_unsaved = on;
    }))
    .label("Close unsaved files")
    .description("Ask before closing a query tab whose .sql file has unsaved changes.");
    let close = Field::new(toggle(
        "confirm-close-window",
        asks.close_window,
        |s, on| {
            s.confirm.close_window = on;
        },
    ))
    .label("Close the window")
    .description("Ask before closing the window of open connections.");
    let disconnect = Field::new(toggle(
        "confirm-close-connection",
        asks.close_connection,
        |s, on| {
            s.confirm.close_connection = on;
        },
    ))
    .label("Close a connection")
    .description(match crate::state::keymap::hint("close-launcher", cx) {
        Some(keys) => format!("Ask before {keys}, with no tab left, disconnects it."),
        None => "Ask before closing the last tab's connection disconnects it.".to_owned(),
    });
    let quit = Field::new(toggle("confirm-quit", asks.quit, |s, on| {
        s.confirm.quit = on;
    }))
    .label("Quit")
    .description(match crate::state::keymap::hint("quit", cx) {
        Some(keys) => format!("Ask before quitting with {keys} or the Quit command."),
        None => "Ask before quitting with the Quit command.".to_owned(),
    });
    let app = FormGroup::new()
        .title("Kagi")
        .field(resettable(
            delete,
            "reset-confirm-delete",
            |s, d| {
                s.confirm.delete_connection = d.confirm.delete_connection;
            },
            cx,
        ))
        .field(resettable(
            discard,
            "reset-confirm-discard",
            |s, d| {
                s.confirm.discard_edits = d.confirm.discard_edits;
            },
            cx,
        ))
        .field(unsaved_form_warning(asks, cx))
        .field(resettable(
            unsaved,
            "reset-confirm-unsaved",
            |s, d| {
                s.confirm.close_unsaved = d.confirm.close_unsaved;
            },
            cx,
        ))
        .field(resettable(
            disconnect,
            "reset-confirm-close-connection",
            |s, d| s.confirm.close_connection = d.confirm.close_connection,
            cx,
        ))
        .field(resettable(
            close,
            "reset-confirm-close-window",
            |s, d| s.confirm.close_window = d.confirm.close_window,
            cx,
        ))
        .field(resettable(
            quit,
            "reset-confirm-quit",
            |s, d| s.confirm.quit = d.confirm.quit,
            cx,
        ));
    form.group(app).group(data_warnings(asks, cx))
}

fn data_warnings(asks: Confirmations, cx: &App) -> FormGroup {
    let drop = Field::new(toggle("confirm-drop", asks.drop_objects, |s, on| {
        s.confirm.drop_objects = on;
    }))
    .label("Drop or empty")
    .description("Ask before dropping or emptying a table, column, view or schema.");
    let unbounded = Field::new(toggle(
        "confirm-unbounded",
        asks.unbounded_writes,
        |s, on| {
            s.confirm.unbounded_writes = on;
        },
    ))
    .label("Change every row")
    .description("Ask before an UPDATE or DELETE with no WHERE runs.");
    let big = Field::new(toggle(
        "confirm-big-download",
        asks.big_downloads,
        |s, on| {
            s.confirm.big_downloads = on;
        },
    ))
    .label("Big downloads")
    .description(big_download_text());
    let save = Field::new(toggle("confirm-save-edits", asks.save_edits, |s, on| {
        s.confirm.save_edits = on;
    }))
    .label("Save edits")
    .description(
        "Ask before a grid's edits are saved, on a connection whose safe mode doesn't ask \
         already.",
    );
    FormGroup::new()
        .title("Data")
        .field(resettable(
            drop,
            "reset-confirm-drop",
            |s, d| s.confirm.drop_objects = d.confirm.drop_objects,
            cx,
        ))
        .field(resettable(
            unbounded,
            "reset-confirm-unbounded",
            |s, d| s.confirm.unbounded_writes = d.confirm.unbounded_writes,
            cx,
        ))
        .field(resettable(
            save,
            "reset-confirm-save-edits",
            |s, d| s.confirm.save_edits = d.confirm.save_edits,
            cx,
        ))
        .field(resettable(
            big,
            "reset-confirm-big-download",
            |s, d| s.confirm.big_downloads = d.confirm.big_downloads,
            cx,
        ))
}

fn big_download_text() -> String {
    let big = kagi_core::BIG_DOWNLOAD;
    format!(
        "Ask before a folder's download goes past {} files or {}.",
        big.files,
        kagi_core::size_text(big.bytes)
    )
}

/// The General section: how the app starts.
pub(super) fn general(form: Form, cx: &App) -> Form {
    let last_session = Field::new(toggle(
        "open-last-session",
        app_settings::current(cx).startup.open_last_session,
        |s, on| s.startup.open_last_session = on,
    ))
    .label("Open last session")
    .description(
        "Connect what was open when Kagi quit, with its tabs. \
         Off, start on the home page with fresh tabs.",
    );
    form.group(FormGroup::new().title("Startup").field(resettable(
        last_session,
        "reset-startup",
        |s, d| s.startup = d.startup,
        cx,
    )))
    .group(downloaded_tools())
}

fn downloaded_tools() -> FormGroup {
    let field = match crate::platform::mongo_tools::version() {
        Some(version) => Field::new(
            Button::new("remove-mongo-tools")
                .label("Remove")
                .outline()
                .xsmall()
                .on_click(|_, window, cx| {
                    // Off the UI thread: the folder is tens of megabytes.
                    let removing = cx
                        .background_executor()
                        .spawn(async { crate::platform::mongo_tools::remove() });
                    window
                        .spawn(cx, async move |cx| {
                            let removed = removing.await;
                            cx.update(|window, cx| {
                                if let Err(error) = removed {
                                    window.push_toast(
                                        cx,
                                        Toast::new("MongoDB's tools could not be removed")
                                            .description(error.to_string())
                                            .variant(ToastVariant::Destructive),
                                    );
                                }
                                window.refresh();
                            })
                            .ok();
                        })
                        .detach();
                }),
        )
        .description(format!(
            "Version {version}, downloaded by Kagi for MongoDB's dumps, restores and backups. \
             Removed, a dump offers them again."
        )),
        None => Field::new(div())
            .description("Not downloaded. A MongoDB dump offers them where none are installed."),
    };
    FormGroup::new()
        .title("Downloaded tools")
        .field(field.label("MongoDB's database tools"))
}
