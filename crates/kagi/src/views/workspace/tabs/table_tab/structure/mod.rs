//! A table's structure: its columns, indexes and foreign keys, one grid at a time under a switch.

mod edit;
mod forms;

use crate::views::tool_bar::tool_bar;
use crate::views::workspace::error_line;
use gpui::{
    App, Context, Entity, EventEmitter, Focusable, IntoElement, Render, SharedString, Subscription,
    Task, Window, div, prelude::*, px,
};
use kagi_core::{
    Dialect, DraftColumn, ForeignKeyDef, IndexDef, Planner, StructureColumn, StructureDraft,
    TableDef, TableStructure,
};
use ui::{Column as GridColumn, prelude::*};

use crate::state::session::LiveSession;
use crate::views::workspace::editing::TableSource;

/// Which grid is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    /// The columns.
    Columns,
    /// The indexes.
    Indexes,
    /// The foreign keys.
    ForeignKeys,
}

impl Section {
    const ALL: [Self; 3] = [Self::Columns, Self::Indexes, Self::ForeignKeys];

    const fn value(self) -> &'static str {
        match self {
            Self::Columns => "columns",
            Self::Indexes => "indexes",
            Self::ForeignKeys => "foreign-keys",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Columns => "Columns",
            Self::Indexes => "Indexes",
            Self::ForeignKeys => "Foreign keys",
        }
    }
}

/// What the pane tells its tab.
pub enum StructurePaneEvent {
    /// The table's structure was changed: the schema and rows are stale.
    Altered,
}

/// The Structure half of a table tab.
pub struct StructurePane {
    session: LiveSession,
    source: TableSource,
    /// The SQL the session speaks; none: read only.
    dialect: Option<Dialect>,
    /// The structure with the user's edits, once read over a SQL session.
    draft: Option<StructureDraft>,
    applying: Option<Task<()>>,
    pending: usize,
    _columns_events: Subscription,
    section: Section,
    columns: Entity<Table>,
    indexes: Entity<Table>,
    foreign_keys: Entity<Table>,
    read: Option<TableStructure>,
    /// The running read; replacing it drops (and so ignores) the old one.
    task: Option<Task<()>>,
    error: Option<SharedString>,
}

impl StructurePane {
    /// The server the session reaches; none: read only.
    fn server(&self) -> Option<Planner> {
        self.dialect.map(|dialect| self.session.server(dialect))
    }

    /// A pane for `source`'s table, showing the schema's columns until [`Self::load`] reads the rest.
    pub fn new(
        session: LiveSession,
        source: TableSource,
        dialect: Option<Dialect>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let edits = |column: GridColumn| {
            if dialect.is_some() {
                column.editable()
            } else {
                column
            }
        };
        let columns = cx.new(|cx| {
            grid(
                vec![
                    edits(GridColumn::new("Column").width(px(200.)).resizable()),
                    edits(GridColumn::new("Type").width(px(180.)).resizable()),
                    edits(GridColumn::new("Nullable").width(px(90.)).resizable()),
                    edits(GridColumn::new("Default").width(px(240.)).resizable()),
                    GridColumn::new("Key").width(px(90.)).resizable(),
                ],
                "This table has no columns the schema could read",
                cx,
            )
            .rows(catalog_rows(&source.table))
        });
        let indexes = cx.new(|cx| {
            grid(
                vec![
                    GridColumn::new("Name").width(px(240.)).resizable(),
                    GridColumn::new("Columns").width(px(280.)).resizable(),
                    GridColumn::new("Kind").width(px(110.)).resizable(),
                ],
                "No indexes",
                cx,
            )
        });
        let foreign_keys = cx.new(|cx| {
            grid(
                vec![
                    GridColumn::new("Name").width(px(200.)).resizable(),
                    GridColumn::new("Columns").width(px(200.)).resizable(),
                    GridColumn::new("References").width(px(280.)).resizable(),
                    GridColumn::new("On update").width(px(110.)).resizable(),
                    GridColumn::new("On delete").width(px(110.)).resizable(),
                ],
                "No foreign keys",
                cx,
            )
        });
        let columns_events = cx.subscribe_in(&columns, window, Self::on_columns_event);
        Self {
            session,
            source,
            dialect,
            draft: None,
            applying: None,
            pending: 0,
            _columns_events: columns_events,
            section: Section::Columns,
            columns,
            indexes,
            foreign_keys,
            read: None,
            task: None,
            error: None,
        }
    }

    /// Whether edits wait to be applied.
    pub fn is_changed(&self) -> bool {
        self.pending > 0
    }

    /// The table's foreign keys, once the structure is read.
    pub fn foreign_key_defs(&self) -> Option<&[ForeignKeyDef]> {
        self.read.as_ref().map(|s| s.foreign_keys.as_slice())
    }

    /// Reads the structure unless it was read already.
    pub fn ensure_loaded(&mut self, cx: &mut Context<Self>) {
        if self.read.is_none() && self.task.is_none() {
            self.load(cx);
        }
    }

    /// Reads the structure from the database and shows it.
    pub fn load(&mut self, cx: &mut Context<Self>) {
        let task = self.session.structure(
            Some(self.source.namespace.clone()),
            self.source.table.name.clone(),
            cx,
        );
        self.error = None;
        self.set_loading(true, cx);
        self.task = Some(cx.spawn(async move |this, cx| {
            let read = task.await;
            this.update(cx, |this, cx| {
                this.task = None;
                this.set_loading(false, cx);
                match read {
                    Ok(structure) => this.show(structure, cx),
                    Err(error) => this.error = Some(error.to_string().into()),
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Focuses the grid shown.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        let handle = self.grid(self.section).read(cx).focus_handle(cx);
        handle.focus(window, cx);
    }

    #[cfg(test)]
    pub fn columns(&self) -> Entity<Table> {
        self.columns.clone()
    }

    #[cfg(test)]
    pub fn indexes(&self) -> Entity<Table> {
        self.indexes.clone()
    }

    #[cfg(test)]
    pub fn foreign_keys(&self) -> Entity<Table> {
        self.foreign_keys.clone()
    }

    /// What the bottom bar says: the columns, indexes and keys counted.
    pub fn summary(&self) -> String {
        let count =
            |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
        let columns = self
            .read
            .as_ref()
            .map_or(self.source.table.columns.len(), |read| read.columns.len());
        match &self.read {
            None => count(columns, "column", "columns"),
            Some(read) => format!(
                "{} \u{b7} {} \u{b7} {}",
                count(columns, "column", "columns"),
                count(read.indexes.len(), "index", "indexes"),
                count(read.foreign_keys.len(), "foreign key", "foreign keys"),
            ),
        }
    }

    fn grid(&self, section: Section) -> &Entity<Table> {
        match section {
            Section::Columns => &self.columns,
            Section::Indexes => &self.indexes,
            Section::ForeignKeys => &self.foreign_keys,
        }
    }

    fn set_loading(&self, loading: bool, cx: &mut Context<Self>) {
        for section in Section::ALL {
            self.grid(section)
                .update(cx, |grid, cx| grid.set_loading(loading, cx));
        }
    }

    fn show(&mut self, structure: TableStructure, cx: &mut Context<Self>) {
        self.draft = self.dialect.map(|_| StructureDraft::new(&structure));
        self.read = Some(structure);
        self.show_draft(cx);
    }

    /// Shows what was read with the draft's edits: changed cells marked, dropped rows struck.
    fn show_draft(&mut self, cx: &mut Context<Self>) {
        let Some(read) = &self.read else {
            return;
        };
        let as_read;
        let draft = if let Some(draft) = &self.draft {
            draft
        } else {
            as_read = StructureDraft::new(read);
            &as_read
        };
        // Counted here, after each edit, not on every frame.
        self.pending = draft.changes().len();

        let mut marked = Vec::new();
        let mut dropped = Vec::new();
        let key = draft.primary_key();
        let columns = draft
            .columns()
            .iter()
            .enumerate()
            .map(|(ix, column)| {
                let row = draft_row(column, &key);
                let before = column.original.as_ref().map(column_row);
                marked.extend(
                    (0..row.len())
                        .filter(|c| before.as_ref().is_none_or(|b| b[*c] != row[*c]))
                        .map(|c| (ix, c)),
                );
                if column.dropped {
                    dropped.push(ix);
                }
                row
            })
            .collect();
        fill(&self.columns, columns, marked, dropped, cx);

        let rows: Vec<_> = read
            .indexes
            .iter()
            .chain(draft.added_indexes())
            .map(index_row)
            .collect();
        let dropped = dropped_by(&read.indexes, draft.dropped_indexes(), |i| Some(&i.name));
        let marked = added_cells(&rows, read.indexes.len());
        fill(&self.indexes, rows, marked, dropped, cx);

        let namespace = &self.source.namespace;
        let rows: Vec<_> = read
            .foreign_keys
            .iter()
            .chain(draft.added_foreign_keys())
            .map(|key| foreign_key_row(key, namespace))
            .collect();
        let dropped = dropped_by(&read.foreign_keys, draft.dropped_foreign_keys(), |k| {
            k.name.as_ref()
        });
        let marked = added_cells(&rows, read.foreign_keys.len());
        fill(&self.foreign_keys, rows, marked, dropped, cx);
        cx.notify();
    }

    fn select(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        self.section = section;
        self.focus(window, cx);
        cx.notify();
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let counts = |section: Section| {
            self.read.as_ref().map(|read| match section {
                Section::Columns => read.columns.len(),
                Section::Indexes => read.indexes.len(),
                Section::ForeignKeys => read.foreign_keys.len(),
            })
        };
        let switch = Section::ALL.into_iter().fold(
            SegmentedControl::new("structure-section").xsmall(),
            |switch, section| {
                let label = match counts(section) {
                    Some(n) => format!("{} ({n})", section.label()),
                    None => section.label().to_owned(),
                };
                switch.item(ToggleItem::new(section.value()).label(label))
            },
        );
        tool_bar("structure-toolbar", cx)
            .gap_2()
            .child(switch.value(self.section.value()).on_change(cx.listener(
                |this, value: &SharedString, window, cx| {
                    if let Some(section) = Section::ALL
                        .into_iter()
                        .find(|s| s.value() == value.as_ref())
                    {
                        this.select(section, window, cx);
                    }
                },
            )))
            .children(self.error.clone().map(|error| error_line(error, cx)))
            .children(self.render_edit_tools(cx))
            .child(div().flex_1())
            .child(
                Button::new("reload-structure")
                    .icon(IconName::RefreshCw)
                    .ghost()
                    .xsmall()
                    .loading(self.task.is_some())
                    // Reading again would drop the edits.
                    .disabled(self.is_changed())
                    .tooltip(if self.is_changed() {
                        "Apply or discard the changes before reading the structure again"
                    } else {
                        "Read the structure again"
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.load(cx))),
            )
    }
}

impl EventEmitter<StructurePaneEvent> for StructurePane {}

impl Render for StructurePane {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.render_toolbar(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(self.grid(self.section).clone()),
            )
            .children(self.render_pending(cx))
    }
}

fn grid(columns: Vec<GridColumn>, empty: &'static str, cx: &mut Context<Table>) -> Table {
    Table::new(columns, cx)
        .xsmall()
        .borderless(true)
        .focus_ring(false)
        .resizable_columns(true)
        .cell_ranges(true)
        .striped(true)
        .empty_text(empty)
}

/// The columns as the schema knows them, before the structure is read.
fn catalog_rows(table: &TableDef) -> Vec<Vec<SharedString>> {
    table
        .columns
        .iter()
        .map(|column| {
            column_row(&StructureColumn {
                name: column.name.clone(),
                data_type: column.data_type.clone(),
                nullable: column.nullable,
                primary_key: column.primary_key,
                default: None,
            })
        })
        .collect()
}

fn fill(
    grid: &Entity<Table>,
    rows: Vec<Vec<SharedString>>,
    marked: Vec<(usize, usize)>,
    dropped: Vec<usize>,
    cx: &mut App,
) {
    grid.update(cx, |grid, cx| {
        grid.set_rows(rows, cx);
        grid.set_marked_cells(marked, cx);
        grid.set_deleted_rows(dropped, cx);
    });
}

/// Every cell of `rows` from row `first` on: the ones added.
fn added_cells(rows: &[Vec<SharedString>], first: usize) -> Vec<(usize, usize)> {
    rows.iter()
        .enumerate()
        .skip(first)
        .flat_map(|(ix, row)| (0..row.len()).map(move |column| (ix, column)))
        .collect()
}

fn dropped_by<T>(
    read: &[T],
    names: &[String],
    name_of: impl Fn(&T) -> Option<&String>,
) -> Vec<usize> {
    read.iter()
        .enumerate()
        .filter(|(_, item)| name_of(item).is_some_and(|name| names.contains(name)))
        .map(|(ix, _)| ix)
        .collect()
}

fn draft_row(column: &DraftColumn, key: &[String]) -> Vec<SharedString> {
    column_row(&StructureColumn {
        name: column.name.clone(),
        data_type: column.data_type.clone(),
        nullable: column.nullable,
        primary_key: !column.dropped && key.contains(&column.name),
        default: column.default.clone(),
    })
}

fn column_row(column: &StructureColumn) -> Vec<SharedString> {
    vec![
        column.name.clone().into(),
        column.data_type.clone().into(),
        if column.nullable { "YES" } else { "NO" }.into(),
        // No default shows empty; a default of NULL shows its text.
        column.default.clone().unwrap_or_default().into(),
        if column.primary_key { "PRIMARY" } else { "" }.into(),
    ]
}

fn index_row(index: &IndexDef) -> Vec<SharedString> {
    let kind = if index.primary {
        "PRIMARY"
    } else if index.unique {
        "UNIQUE"
    } else {
        "INDEX"
    };
    vec![
        index.name.clone().into(),
        index.columns.join(", ").into(),
        kind.into(),
    ]
}

/// The referenced table is named with its namespace when that isn't `own`.
fn foreign_key_row(key: &ForeignKeyDef, own: &str) -> Vec<SharedString> {
    let table = match &key.ref_namespace {
        Some(namespace) if namespace != own => format!("{namespace}.{}", key.ref_table),
        _ => key.ref_table.clone(),
    };
    let references = if key.ref_columns.is_empty() {
        format!("{table} (primary key)")
    } else {
        format!("{table} ({})", key.ref_columns.join(", "))
    };
    vec![
        // SQLite's keys have no name.
        key.name.clone().unwrap_or_default().into(),
        key.columns.join(", ").into(),
        references.into(),
        key.on_update.clone().into(),
        key.on_delete.clone().into(),
    ]
}
