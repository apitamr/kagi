/*!
 * Editing a table's rows in a result grid: which results can be edited,
 * the changes waiting to be saved, and the SQL that saves them.
 *
 * Rows are identified by their primary key as loaded, and values travel
 * as bound parameters, never spliced into the SQL.
 */

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::data::copy_as::sql_literal;
use crate::{
    ColumnDef, Dialect, ExportKind, FilterClass, ResultSet, TableDef, TableKind, Value,
    filter_class,
};

mod undo;

/// Why a binary cell can't be edited in the grid.
pub const BINARY_NOT_EDITABLE: &str = "Binary values can't be edited in the grid yet";

/// Why a cell of a table whose rows are only deleted can't be edited.
pub const ONLY_DELETED: &str = "Rows here can only be deleted";

/// Which changes a table's rows take.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RowEdits {
    /// Cells edited, rows added and deleted.
    #[default]
    All,
    /// Rows deleted only (object storage's objects).
    DeleteOnly,
}

/// A cell's new content: text, or `None` for NULL.
pub type CellInput = Option<String>;

/// The table a result's edits go to, with its columns in result order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditTarget {
    /// The table's namespace, `None` for the connection's default.
    pub namespace: Option<String>,
    /// The table's name.
    pub table: String,
    /// The table's columns, in the result's order.
    pub columns: Vec<ColumnDef>,
}

impl EditTarget {
    /**
     * The target for `result` when it can be edited: a real table with a
     * primary key and exactly its columns in order, or a collection's
     * documents with their `_id`.
     */
    #[must_use]
    pub fn for_result(
        namespace: Option<&str>,
        table: &TableDef,
        result: &ResultSet,
    ) -> Option<Self> {
        if table.kind == TableKind::Collection {
            let keyed = result.columns.iter().any(|c| c.name == "_id");
            return keyed.then(|| Self {
                namespace: namespace.map(str::to_owned),
                table: table.name.clone(),
                columns: result
                    .columns
                    .iter()
                    .map(|c| ColumnDef {
                        name: c.name.clone(),
                        data_type: String::new(),
                        nullable: c.name != "_id",
                        primary_key: c.name == "_id",
                    })
                    .collect(),
            });
        }
        let editable = table.kind == TableKind::Table
            && table.columns.iter().any(|c| c.primary_key)
            && result.columns.len() == table.columns.len()
            && result
                .columns
                .iter()
                .zip(&table.columns)
                .all(|(shown, column)| shown.name == column.name);
        editable.then(|| Self {
            namespace: namespace.map(str::to_owned),
            table: table.name.clone(),
            columns: table.columns.clone(),
        })
    }

    /**
     * The target for `result` when it shows some of a real table's
     * columns, each once, the primary key among them. A column reported in
     * another case than the catalog's is matched when only one fits.
     */
    #[must_use]
    pub fn for_columns(
        namespace: Option<&str>,
        table: &TableDef,
        result: &ResultSet,
    ) -> Option<Self> {
        if table.kind != TableKind::Table || result.columns.is_empty() {
            return None;
        }
        let find = |name: &str| {
            table
                .columns
                .iter()
                .position(|c| c.name == name)
                .or_else(|| {
                    let mut fits = table
                        .columns
                        .iter()
                        .enumerate()
                        .filter(|(_, c)| c.name.eq_ignore_ascii_case(name));
                    let (ix, _) = fits.next()?;
                    fits.next().is_none().then_some(ix)
                })
        };
        let mut shown = Vec::with_capacity(result.columns.len());
        for column in &result.columns {
            let ix = find(&column.name)?;
            if shown.contains(&ix) {
                return None;
            }
            shown.push(ix);
        }
        let keyed = table
            .columns
            .iter()
            .enumerate()
            .filter(|(_, c)| c.primary_key)
            .map(|(ix, _)| ix)
            .collect::<Vec<_>>();
        if keyed.is_empty() || !keyed.iter().all(|ix| shown.contains(ix)) {
            return None;
        }
        Some(Self {
            namespace: namespace.map(str::to_owned),
            table: table.name.clone(),
            columns: shown
                .iter()
                .filter_map(|&ix| table.columns.get(ix).cloned())
                .collect(),
        })
    }

    /// The primary key columns' indexes.
    pub fn key_columns(&self) -> impl Iterator<Item = usize> + '_ {
        self.columns
            .iter()
            .enumerate()
            .filter(|(_, c)| c.primary_key)
            .map(|(ix, _)| ix)
    }

    /// `"namespace"."table"`, or just `"table"`, quoted for `dialect`.
    #[must_use]
    pub fn qualified_name(&self, dialect: Dialect) -> String {
        dialect.qualified(self.namespace.as_deref(), &self.table)
    }
}

/// One column's value in a change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnValue {
    /// The column.
    pub column: String,
    /// Its type as the catalog names it (for casts).
    pub data_type: String,
    /// The value as text, `None` for NULL.
    pub value: CellInput,
    /// The column holds this value as bytes: bind the text's UTF-8 bytes, so the stored type stays.
    pub binary: bool,
}

/// One row's change, ready to become a statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowChange {
    /// A new row; columns left out take their defaults.
    Insert {
        /// The values given.
        values: Vec<ColumnValue>,
    },
    /// New values for an existing row.
    Update {
        /// The row's primary key as loaded.
        key: Vec<ColumnValue>,
        /// The changed columns.
        set: Vec<ColumnValue>,
    },
    /// An existing row to remove.
    Delete {
        /// The row's primary key as loaded.
        key: Vec<ColumnValue>,
    },
}

/// How an insert gives its row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InsertForm {
    /// `VALUES (…)`.
    Values,
    /// `SELECT …`: Doris refuses `VALUES` in a transaction beside updates and deletes.
    Select,
}

impl RowChange {
    /// Whether the statement must touch exactly one row (updates and deletes).
    #[must_use]
    pub fn targets_one_row(&self) -> bool {
        !matches!(self, Self::Insert { .. })
    }

    /**
     * The statement in `dialect` and its parameters, in order;
     * `placeholder(n, column)` writes the `n`-th parameter (from 1).
     */
    #[must_use]
    pub fn sql(
        &self,
        target: &EditTarget,
        dialect: Dialect,
        placeholder: impl Fn(usize, &ColumnValue) -> String,
    ) -> (String, Vec<ColumnValue>) {
        self.sql_with(target, dialect, InsertForm::Values, placeholder)
    }

    /// [`Self::sql`], an insert written as `form` says.
    #[must_use]
    pub fn sql_with(
        &self,
        target: &EditTarget,
        dialect: Dialect,
        form: InsertForm,
        placeholder: impl Fn(usize, &ColumnValue) -> String,
    ) -> (String, Vec<ColumnValue>) {
        let table = target.qualified_name(dialect);
        let quote = |column: &str| dialect.quote(column);
        let mut params = Vec::new();
        let mut bind = |cv: &ColumnValue| {
            params.push(cv.clone());
            placeholder(params.len(), cv)
        };
        let sql = match self {
            // MySQL has no `DEFAULT VALUES`; an empty list means the same.
            Self::Insert { values } if values.is_empty() && dialect == Dialect::Mysql => {
                format!("INSERT INTO {table} () VALUES ()")
            }
            Self::Insert { values } if values.is_empty() => {
                format!("INSERT INTO {table} DEFAULT VALUES")
            }
            Self::Insert { values } => {
                let names: Vec<_> = values.iter().map(|v| quote(&v.column)).collect();
                let slots: Vec<_> = values.iter().map(&mut bind).collect();
                let (names, slots) = (names.join(", "), slots.join(", "));
                match form {
                    InsertForm::Values => format!("INSERT INTO {table} ({names}) VALUES ({slots})"),
                    InsertForm::Select => format!("INSERT INTO {table} ({names}) SELECT {slots}"),
                }
            }
            Self::Update { key, set } => {
                let set: Vec<_> = set
                    .iter()
                    .map(|v| format!("{} = {}", quote(&v.column), bind(v)))
                    .collect();
                let filter = key_filter(key, quote, &mut bind);
                format!("UPDATE {table} SET {} WHERE {filter}", set.join(", "))
            }
            Self::Delete { key } => {
                let filter = key_filter(key, quote, &mut bind);
                format!("DELETE FROM {table} WHERE {filter}")
            }
        };
        (sql, params)
    }

    /// The statement in `dialect` with its values written in, to show what saving runs.
    #[must_use]
    pub fn display_sql(&self, target: &EditTarget, dialect: Dialect) -> String {
        self.sql(target, dialect, |_, value| {
            let kind = match filter_class(&value.data_type) {
                FilterClass::Number => ExportKind::Number,
                FilterClass::Boolean => ExportKind::Boolean,
                FilterClass::Text | FilterClass::Date | FilterClass::Spatial => ExportKind::Text,
            };
            sql_literal(dialect, Some(kind), value.value.as_deref())
        })
        .0
    }
}

fn key_filter(
    key: &[ColumnValue],
    quote: impl Fn(&str) -> String,
    bind: &mut impl FnMut(&ColumnValue) -> String,
) -> String {
    key.iter()
        .map(|v| format!("{} = {}", quote(&v.column), bind(v)))
        .collect::<Vec<_>>()
        .join(" AND ")
}

/**
 * Changes waiting to be saved for a loaded result of `base_rows` rows.
 * Rows from `base_rows` on are added rows, in the order they were added.
 * Each action is one step that [`Changeset::undo`] takes back.
 */
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changeset {
    base_rows: usize,
    allowed: RowEdits,
    edits: Edits,
    past: VecDeque<Edits>,
    future: Vec<Edits>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Edits {
    /// Loaded rows only, (row, column) to new value.
    updates: BTreeMap<(usize, usize), CellInput>,
    /// Loaded or added rows.
    deleted: BTreeSet<usize>,
    added: BTreeMap<usize, BTreeMap<usize, CellInput>>,
    /// Some of them may be empty or deleted.
    added_count: usize,
}

impl Changeset {
    /// Nothing changed yet, over a result of `base_rows` rows.
    #[must_use]
    pub fn new(base_rows: usize) -> Self {
        Self {
            base_rows,
            ..Self::default()
        }
    }

    /// The same, taking only `allowed` changes.
    #[must_use]
    pub fn with_edits(mut self, allowed: RowEdits) -> Self {
        self.allowed = allowed;
        self
    }

    /// Whether cells are edited and rows added, not only deleted.
    #[must_use]
    pub fn edits_cells(&self) -> bool {
        self.allowed == RowEdits::All
    }

    /// Rows in the grid: the loaded ones plus the added ones.
    #[must_use]
    pub fn row_count(&self) -> usize {
        self.base_rows + self.edits.added_count
    }

    /// Whether nothing waits to be saved.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.change_count() == 0
    }

    /**
     * Sets a cell. Setting a loaded cell back to `original` drops the edit.
     *
     * # Errors
     * The message to show when the cell can't be edited.
     */
    pub fn set_cell(
        &mut self,
        row: usize,
        column: usize,
        value: CellInput,
        original: Option<&Value>,
    ) -> Result<(), &'static str> {
        let before = self.edits.clone();
        let result = self.put_cell(row, column, value, original);
        self.record(before);
        result
    }

    /**
     * Sets several cells as one undo step, each as [`Changeset::set_cell`]
     * would, its outcome returned in order.
     */
    pub fn set_cells<'a>(
        &mut self,
        cells: impl IntoIterator<Item = (usize, usize, CellInput, Option<&'a Value>)>,
    ) -> Vec<Result<(), &'static str>> {
        let before = self.edits.clone();
        let results = cells
            .into_iter()
            .map(|(row, column, value, original)| self.put_cell(row, column, value, original))
            .collect();
        self.record(before);
        results
    }

    fn put_cell(
        &mut self,
        row: usize,
        column: usize,
        value: CellInput,
        original: Option<&Value>,
    ) -> Result<(), &'static str> {
        if !self.edits_cells() {
            return Err(ONLY_DELETED);
        }
        if row >= self.row_count() {
            return Err("There is no such row");
        }
        if self.edits.deleted.contains(&row) {
            return Err("This row is marked for deletion; press Delete again to keep it");
        }
        if row >= self.base_rows {
            self.edits
                .added
                .entry(row)
                .or_default()
                .insert(column, value);
            return Ok(());
        }
        if let Some(bytes @ Value::Bytes(_)) = original
            && bytes.bytes_as_text().is_none()
        {
            return Err(BINARY_NOT_EDITABLE);
        }
        let unchanged = original.map(|v| v.cell_text().map(std::borrow::Cow::into_owned))
            == Some(value.clone());
        if unchanged {
            self.edits.updates.remove(&(row, column));
        } else {
            self.edits.updates.insert((row, column), value);
        }
        Ok(())
    }

    /// Adds an empty row and returns its index; `None` where rows are only deleted.
    pub fn add_row(&mut self) -> Option<usize> {
        if !self.edits_cells() {
            return None;
        }
        let before = self.edits.clone();
        self.edits.added_count += 1;
        self.record(before);
        Some(self.row_count() - 1)
    }

    /// The last row when it was added and is still untouched, so a new record can start there.
    #[must_use]
    pub fn blank_last_row(&self) -> Option<usize> {
        let last = self.row_count().checked_sub(1)?;
        (last >= self.base_rows
            && !self.edits.added.contains_key(&last)
            && !self.edits.deleted.contains(&last))
        .then_some(last)
    }

    /// Marks `rows` for deletion, or keeps them again when every one already is.
    pub fn toggle_deleted(&mut self, rows: &[usize]) {
        let rows: Vec<usize> = rows
            .iter()
            .copied()
            .filter(|r| *r < self.row_count())
            .collect();
        if rows.is_empty() {
            return;
        }
        let before = self.edits.clone();
        if rows.iter().all(|r| self.edits.deleted.contains(r)) {
            for row in rows {
                self.edits.deleted.remove(&row);
            }
        } else {
            self.edits.deleted.extend(rows);
        }
        self.record(before);
    }

    /// Cells holding an edit (loaded rows) or a value (added rows).
    #[must_use]
    pub fn marked_cells(&self) -> Vec<(usize, usize)> {
        let mut cells: Vec<_> = self.edits.updates.keys().copied().collect();
        for (row, values) in &self.edits.added {
            cells.extend(values.keys().map(|col| (*row, *col)));
        }
        cells
    }

    /// Rows marked for deletion.
    pub fn deleted_rows(&self) -> impl Iterator<Item = usize> + '_ {
        self.edits.deleted.iter().copied()
    }

    /// The value an added row's cell was given, if any.
    #[must_use]
    pub fn added_value(&self, row: usize, column: usize) -> Option<&CellInput> {
        self.edits.added.get(&row)?.get(&column)
    }

    /// The new value of a loaded cell, if it was edited.
    #[must_use]
    pub fn updated_value(&self, row: usize, column: usize) -> Option<&CellInput> {
        self.edits.updates.get(&(row, column))
    }

    /// How many changes wait: edited cells, deleted loaded rows and kept added rows.
    #[must_use]
    pub fn change_count(&self) -> usize {
        let edits = self
            .edits
            .updates
            .keys()
            .filter(|(r, _)| !self.edits.deleted.contains(r))
            .count();
        edits + self.deleted_loaded().count() + self.kept_added().count()
    }

    /// How many rows those changes touch.
    #[must_use]
    pub fn changed_row_count(&self) -> usize {
        let mut rows = self.edited_rows();
        rows.extend(self.deleted_loaded());
        rows.extend(self.kept_added());
        rows.len()
    }

    /// Loaded rows with an edited cell that aren't marked for deletion.
    #[must_use]
    pub fn edited_rows(&self) -> BTreeSet<usize> {
        self.edits
            .updates
            .keys()
            .map(|(row, _)| *row)
            .filter(|row| !self.edits.deleted.contains(row))
            .collect()
    }

    /// Loaded rows marked for deletion: the ones saving deletes (an added row's mark only drops it).
    fn deleted_loaded(&self) -> impl Iterator<Item = usize> + '_ {
        self.deleted_rows().filter(move |row| *row < self.base_rows)
    }

    /// Added rows not marked for deletion: the ones saving inserts.
    pub fn kept_added(&self) -> impl Iterator<Item = usize> + '_ {
        (self.base_rows..self.row_count()).filter(|r| !self.edits.deleted.contains(r))
    }

    /**
     * The statements that save the changes to `target`: deletes, then
     * updates, then inserts. `result` is the loaded result, for the keys.
     *
     * # Errors
     * Why the changes can't be saved: a binary key, or a result that no longer matches them.
     */
    pub fn changes(
        &self,
        target: &EditTarget,
        result: &ResultSet,
    ) -> Result<Vec<RowChange>, &'static str> {
        let column = |ix: usize, value: CellInput, binary: bool| -> Option<ColumnValue> {
            let def = target.columns.get(ix)?;
            Some(ColumnValue {
                column: def.name.clone(),
                data_type: def.data_type.clone(),
                value,
                binary,
            })
        };
        // A loaded cell that held bytes takes its new value as bytes too.
        let loaded_binary = |row: usize, col: usize| {
            matches!(
                result.rows.get(row).and_then(|cells| cells.get(col)),
                Some(Value::Bytes(_))
            )
        };
        let key = |row: usize| -> Result<Vec<ColumnValue>, &'static str> {
            let cells = result
                .rows
                .get(row)
                .ok_or("The loaded rows changed; run the query again")?;
            target
                .key_columns()
                .map(|ix| {
                    let value = cells
                        .get(ix)
                        .ok_or("The loaded rows changed; run the query again")?;
                    let (text, binary) = match value {
                        Value::Bytes(_) => match value.bytes_as_text() {
                            Some(text) => (Some(text.to_owned()), true),
                            None => {
                                return Err("Rows keyed by binary data can't be edited yet");
                            }
                        },
                        value => (value.cell_text().map(std::borrow::Cow::into_owned), false),
                    };
                    column(ix, text, binary)
                        .ok_or("The table's columns changed; run the query again")
                })
                .collect()
        };

        let mut changes = Vec::new();
        for row in self.deleted_loaded() {
            changes.push(RowChange::Delete { key: key(row)? });
        }
        let mut by_row: BTreeMap<usize, Vec<ColumnValue>> = BTreeMap::new();
        for ((row, col), value) in &self.edits.updates {
            if self.edits.deleted.contains(row) {
                continue;
            }
            let cv = column(*col, value.clone(), loaded_binary(*row, *col))
                .ok_or("The table's columns changed; run the query again")?;
            by_row.entry(*row).or_default().push(cv);
        }
        for (row, set) in by_row {
            changes.push(RowChange::Update {
                key: key(row)?,
                set,
            });
        }
        for row in self.kept_added() {
            let values = self
                .edits
                .added
                .get(&row)
                .into_iter()
                .flatten()
                .map(|(col, value)| {
                    column(*col, value.clone(), false)
                        .ok_or("The table's columns changed; run the query again")
                })
                .collect::<Result<_, _>>()?;
            changes.push(RowChange::Insert { values });
        }
        Ok(changes)
    }

    /**
     * The edits left once the first `done` of [`Self::changes`] were
     * written, moved onto `fresh`, the rows loaded again: loaded rows found
     * by primary key, an edit whose row is gone dropped, undo starting over.
     */
    #[must_use]
    pub fn carried(
        &self,
        done: usize,
        target: &EditTarget,
        old: &ResultSet,
        fresh: &ResultSet,
    ) -> Self {
        let keys: Vec<usize> = target.key_columns().collect();
        let key = |rows: &[Vec<Value>], row: usize| -> Option<Vec<Value>> {
            let cells = rows.get(row)?;
            keys.iter().map(|ix| cells.get(*ix).cloned()).collect()
        };
        let found = |row: usize| {
            let wanted = key(&old.rows, row)?;
            (0..fresh.rows.len()).find(|at| key(&fresh.rows, *at).as_ref() == Some(&wanted))
        };
        // In the order `changes` writes them, the first `done` skipped.
        let mut left = (0..).map(|ix| ix >= done);
        let mut next = Edits::default();
        for row in self.deleted_loaded() {
            if left.next() == Some(true)
                && let Some(at) = found(row)
            {
                next.deleted.insert(at);
            }
        }
        for row in self.edited_rows() {
            if left.next() == Some(true)
                && let Some(at) = found(row)
            {
                for ((_, col), value) in self.edits.updates.range((row, 0)..(row + 1, 0)) {
                    next.updates.insert((at, *col), value.clone());
                }
            }
        }
        for row in self.kept_added() {
            if left.next() == Some(true) {
                let at = fresh.rows.len() + next.added_count;
                next.added
                    .insert(at, self.edits.added.get(&row).cloned().unwrap_or_default());
                next.added_count += 1;
            }
        }
        Self {
            base_rows: fresh.rows.len(),
            allowed: self.allowed,
            edits: next,
            past: VecDeque::new(),
            future: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Column;

    #[test]
    fn a_collection_page_is_editable_by_its_id_with_the_fields_shown() {
        let collection = TableDef {
            name: "people".into(),
            kind: TableKind::Collection,
            columns: vec![column("_id", true)],
            publish: None,
            caution: None,
        };
        let shown = |names: &[&str]| ResultSet {
            columns: names
                .iter()
                .map(|n| Column {
                    name: (*n).into(),
                    data_type: None,
                })
                .collect(),
            ..ResultSet::default()
        };
        let target = EditTarget::for_result(Some("db"), &collection, &shown(&["_id", "name"]))
            .expect("keyed by _id");
        let keys: Vec<_> = target
            .columns
            .iter()
            .map(|c| (c.name.as_str(), c.primary_key))
            .collect();
        assert_eq!(
            keys,
            [("_id", true), ("name", false)],
            "the page's fields, not the sample's"
        );
        assert_eq!(
            EditTarget::for_result(Some("db"), &collection, &shown(&["name"])),
            None,
            "no _id, nothing to find a document by"
        );
    }

    #[test]
    fn only_an_untouched_added_last_row_is_blank() {
        let mut changes = Changeset::new(2);
        assert_eq!(changes.blank_last_row(), None, "loaded rows aren't");
        let row = changes.add_row().unwrap();
        assert_eq!(changes.blank_last_row(), Some(row));
        changes.set_cell(row, 0, Some("x".into()), None).unwrap();
        assert_eq!(changes.blank_last_row(), None, "it holds a value");
        let row = changes.add_row().unwrap();
        changes.toggle_deleted(&[row]);
        assert_eq!(changes.blank_last_row(), None, "it is marked for deletion");
        assert_eq!(Changeset::new(0).blank_last_row(), None);
    }

    fn column(name: &str, key: bool) -> ColumnDef {
        ColumnDef {
            name: name.into(),
            data_type: if key { "integer" } else { "text" }.into(),
            nullable: !key,
            primary_key: key,
        }
    }

    fn table() -> TableDef {
        TableDef {
            name: "users".into(),
            kind: TableKind::Table,
            columns: vec![
                column("id", true),
                column("name", false),
                column("note", false),
            ],
            publish: None,
            caution: None,
        }
    }

    fn result() -> ResultSet {
        ResultSet {
            columns: ["id", "name", "note"]
                .map(|n| Column {
                    name: n.into(),
                    data_type: None,
                })
                .to_vec(),
            rows: vec![
                vec![Value::Int(1), Value::Text("ana".into()), Value::Null],
                vec![
                    Value::Int(2),
                    Value::Text("bo".into()),
                    Value::Text("hi".into()),
                ],
            ],
            ..ResultSet::default()
        }
    }

    fn target() -> EditTarget {
        EditTarget::for_result(Some("shop"), &table(), &result()).unwrap()
    }

    #[allow(clippy::unnecessary_wraps)] // Reads like the cell value it builds.
    fn text(s: &str) -> CellInput {
        Some(s.into())
    }

    #[test]
    fn edits_left_after_a_partial_save_move_onto_the_rows_loaded_again() {
        // Delete row 0 (id 1), edit row 1 (id 2), add a row.
        let mut changes = Changeset::new(2);
        changes.toggle_deleted(&[0]);
        changes.set_cell(1, 1, text("bea"), None).unwrap();
        let added = changes.add_row().unwrap();
        changes.set_cell(added, 1, text("cy"), None).unwrap();
        assert_eq!(changes.changes(&target(), &result()).unwrap().len(), 3);

        /*
         * The delete was written; reloaded, id 2 is the first row and a
         * row someone else added comes after it.
         */
        let mut fresh = result();
        fresh.rows.remove(0);
        fresh
            .rows
            .push(vec![Value::Int(7), Value::Text("zed".into()), Value::Null]);
        let left = changes.carried(1, &target(), &result(), &fresh);
        let statements = left.changes(&target(), &fresh).unwrap();
        assert_eq!(statements.len(), 2, "{statements:?}");
        assert!(matches!(
            &statements[0],
            RowChange::Update { key, .. } if key[0].value.as_deref() == Some("2")
        ));
        assert!(matches!(&statements[1], RowChange::Insert { .. }));
        assert_eq!(left.row_count(), 3);
        assert!(!left.can_undo());

        // An edited row that's gone takes its edit with it.
        let mut emptied = fresh.clone();
        emptied.rows.clear();
        let left = changes.carried(1, &target(), &result(), &emptied);
        assert_eq!(left.changes(&target(), &emptied).unwrap().len(), 1);
    }

    #[test]
    fn only_select_star_from_a_keyed_table_is_editable() {
        assert!(EditTarget::for_result(None, &table(), &result()).is_some());

        let mut view = table();
        view.kind = TableKind::View;
        assert!(EditTarget::for_result(None, &view, &result()).is_none());

        let mut keyless = table();
        keyless.columns[0].primary_key = false;
        assert!(EditTarget::for_result(None, &keyless, &result()).is_none());

        let mut narrower = result();
        narrower.columns.pop();
        assert!(EditTarget::for_result(None, &table(), &narrower).is_none());
    }

    #[test]
    fn bytes_holding_text_are_edited_and_saved_as_bytes() {
        let mut result = result();
        result.rows[0][0] = Value::Bytes(b"/a/key".to_vec());
        result.rows[0][1] = Value::Bytes(b"/old/path".to_vec());
        let mut changes = Changeset::new(result.rows.len());
        changes
            .set_cell(0, 1, text("/new/path"), result.rows[0].get(1))
            .unwrap();
        let saved = changes.changes(&target(), &result).unwrap();
        let [RowChange::Update { key, set }] = saved.as_slice() else {
            panic!("one update: {saved:?}");
        };
        assert_eq!(
            (key[0].value.as_deref(), key[0].binary),
            (Some("/a/key"), true)
        );
        assert_eq!(
            (set[0].value.as_deref(), set[0].binary),
            (Some("/new/path"), true)
        );
    }

    #[test]
    fn binary_cells_refuse_edits() {
        let mut changes = Changeset::new(1);
        let original = Value::Bytes(vec![0xab; 40]);
        let preview = original.cell_text().map(std::borrow::Cow::into_owned);
        assert_eq!(
            changes.set_cell(0, 1, preview, Some(&original)),
            Err(BINARY_NOT_EDITABLE),
            "the cut preview is never written back"
        );
        assert!(changes.is_empty());
    }

    #[test]
    fn editing_back_to_the_original_drops_the_edit() {
        let mut changes = Changeset::new(2);
        let original = Value::Text("ana".into());
        changes
            .set_cell(0, 1, text("anna"), Some(&original))
            .unwrap();
        assert_eq!(changes.change_count(), 1);
        changes
            .set_cell(0, 1, text("ana"), Some(&original))
            .unwrap();
        assert!(changes.is_empty());

        // NULL back to NULL is also no change.
        changes.set_cell(0, 2, None, Some(&Value::Null)).unwrap();
        assert!(changes.is_empty());
    }

    #[test]
    fn deleted_rows_refuse_edits_and_toggle_back() {
        let mut changes = Changeset::new(2);
        changes.toggle_deleted(&[1]);
        assert!(changes.set_cell(1, 1, text("x"), None).is_err());
        assert_eq!(changes.change_count(), 1);
        changes.toggle_deleted(&[1]);
        assert!(changes.is_empty());
        /*
         * Some of the selection deleted: delete them all. All of it
         * deleted: keep them all. Rows that don't exist are ignored.
         */
        changes.toggle_deleted(&[0]);
        changes.toggle_deleted(&[0, 1, 99]);
        assert_eq!(changes.deleted_rows().collect::<Vec<_>>(), [0, 1]);
        changes.toggle_deleted(&[0, 1]);
        assert!(changes.is_empty());
    }

    #[test]
    fn changes_become_statements_in_a_safe_order() {
        let mut changes = Changeset::new(2);
        changes
            .set_cell(0, 1, text("anna"), Some(&Value::Text("ana".into())))
            .unwrap();
        changes.set_cell(0, 2, None, Some(&Value::Null)).unwrap(); // no change
        changes.toggle_deleted(&[1]);
        let added = changes.add_row().unwrap();
        changes.set_cell(added, 1, text("cy"), None).unwrap();
        let empty = changes.add_row().unwrap();
        let dropped = changes.add_row().unwrap();
        changes.toggle_deleted(&[dropped]);

        assert_eq!(
            changes.change_count(),
            4,
            "1 edit, 1 delete, 2 kept new rows"
        );
        assert_eq!(changes.changed_row_count(), 4);
        let statements = changes.changes(&target(), &result()).unwrap();
        let cv = |column: &str, data_type: &str, value: CellInput| ColumnValue {
            binary: false,
            column: column.into(),
            data_type: data_type.into(),
            value,
        };
        assert_eq!(
            statements,
            [
                RowChange::Delete {
                    key: vec![cv("id", "integer", text("2"))]
                },
                RowChange::Update {
                    key: vec![cv("id", "integer", text("1"))],
                    set: vec![cv("name", "text", text("anna"))],
                },
                RowChange::Insert {
                    values: vec![cv("name", "text", text("cy"))]
                },
                RowChange::Insert { values: vec![] },
            ]
        );
        let _ = empty;
    }

    #[test]
    fn display_sql_writes_the_values_in_as_literals_of_their_type() {
        let value = |column: &str, data_type: &str, value: CellInput| ColumnValue {
            binary: false,
            column: column.into(),
            data_type: data_type.into(),
            value,
        };
        let update = RowChange::Update {
            key: vec![value("id", "integer", text("7"))],
            set: vec![
                value("name", "text", text("O'Neil")),
                value("zip", "text", text("007")),
                value("note", "text", None),
                value("active", "boolean", text("true")),
            ],
        };
        assert_eq!(
            update.display_sql(&target(), Dialect::Postgres),
            "UPDATE \"shop\".\"users\" SET \"name\" = 'O''Neil', \"zip\" = '007', \
             \"note\" = NULL, \"active\" = TRUE WHERE \"id\" = 7"
        );
        let insert = RowChange::Insert {
            values: vec![value("id", "integer", text("not a number"))],
        };
        assert_eq!(
            insert.display_sql(&target(), Dialect::Mysql),
            "INSERT INTO `shop`.`users` (`id`) VALUES ('not a number')",
            "text that isn't a number stays a string"
        );
    }

    #[test]
    fn sql_uses_placeholders_and_quoted_names() {
        let target = target();
        let update = RowChange::Update {
            key: vec![ColumnValue {
                binary: false,
                column: "id".into(),
                data_type: "integer".into(),
                value: text("1"),
            }],
            set: vec![
                ColumnValue {
                    binary: false,
                    column: "na\"me".into(),
                    data_type: "text".into(),
                    value: text("x'); DROP TABLE t; --"),
                },
                ColumnValue {
                    binary: false,
                    column: "note".into(),
                    data_type: "text".into(),
                    value: None,
                },
            ],
        };
        let (sql, params) = update.sql(&target, Dialect::Postgres, |n, cv| {
            format!("CAST(${n} AS {})", cv.data_type)
        });
        assert_eq!(
            sql,
            "UPDATE \"shop\".\"users\" SET \"na\"\"me\" = CAST($1 AS text), \"note\" = CAST($2 AS text) \
             WHERE \"id\" = CAST($3 AS integer)"
        );
        let values: Vec<CellInput> = params.into_iter().map(|p| p.value).collect();
        assert_eq!(values, [text("x'); DROP TABLE t; --"), None, text("1")]);

        let empty = RowChange::Insert { values: vec![] };
        let (sql, _) = empty.sql(&target, Dialect::Sqlite, |_, _| "?".into());
        assert_eq!(sql, "INSERT INTO \"shop\".\"users\" DEFAULT VALUES");
        let (sql, _) = empty.sql(&target, Dialect::Mysql, |_, _| "?".into());
        assert_eq!(sql, "INSERT INTO `shop`.`users` () VALUES ()");
        let delete = RowChange::Delete {
            key: vec![ColumnValue {
                binary: false,
                column: "id".into(),
                data_type: "integer".into(),
                value: text("2"),
            }],
        };
        assert_eq!(
            delete.sql(&target, Dialect::Sqlite, |_, _| "?".into()).0,
            "DELETE FROM \"shop\".\"users\" WHERE \"id\" = ?"
        );
        // MySQL quotes with backticks, doubling one inside a name.
        let update = RowChange::Update {
            key: vec![ColumnValue {
                binary: false,
                column: "id".into(),
                data_type: "int".into(),
                value: text("1"),
            }],
            set: vec![ColumnValue {
                binary: false,
                column: "odd`name".into(),
                data_type: "text".into(),
                value: text("x"),
            }],
        };
        assert_eq!(
            update.sql(&target, Dialect::Mysql, |_, _| "?".into()).0,
            "UPDATE `shop`.`users` SET `odd``name` = ? WHERE `id` = ?"
        );
        assert!(delete.targets_one_row());
    }

    #[test]
    fn binary_keys_and_stale_results_are_refused() {
        let mut changes = Changeset::new(3);
        changes.toggle_deleted(&[2]);
        assert!(
            changes.changes(&target(), &result()).is_err(),
            "row 2 is not in the result"
        );

        let mut binary = result();
        binary.rows[0][0] = Value::Bytes(vec![1]);
        let mut changes = Changeset::new(2);
        changes.toggle_deleted(&[0]);
        assert!(changes.changes(&target(), &binary).is_err());
    }

    #[test]
    fn a_table_whose_rows_are_only_deleted_takes_nothing_else() {
        let mut changes = Changeset::new(2).with_edits(RowEdits::DeleteOnly);
        assert!(!changes.edits_cells());
        assert_eq!(
            changes.set_cell(0, 0, Some("x".into()), None),
            Err(ONLY_DELETED)
        );
        assert_eq!(changes.add_row(), None);
        assert_eq!(changes.row_count(), 2);
        changes.toggle_deleted(&[1]);
        assert_eq!(changes.change_count(), 1);
    }
}
