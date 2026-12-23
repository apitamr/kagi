//! A table's structure being edited, and the [`StructureChange`]s that get there from what was read.

use crate::{ForeignKeyDef, IndexDef, NewColumn, StructureChange, StructureColumn, TableStructure};

/// One column of the draft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftColumn {
    /// The column it was when read; `None` for one added.
    pub original: Option<StructureColumn>,
    /// Its name now.
    pub name: String,
    /// Its type now.
    pub data_type: String,
    /// Whether it accepts NULL now.
    pub nullable: bool,
    /// Its default as SQL now.
    pub default: Option<String>,
    /// Whether it is to be dropped.
    pub dropped: bool,
}

impl DraftColumn {
    fn read(column: &StructureColumn) -> Self {
        Self {
            original: Some(column.clone()),
            name: column.name.clone(),
            data_type: column.data_type.clone(),
            nullable: column.nullable,
            default: column.default.clone(),
            dropped: false,
        }
    }
}

/// A part of a column the user edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnField {
    /// Its name.
    Name,
    /// Its type.
    Type,
    /// Whether it accepts NULL (`YES` / `NO`).
    Nullable,
    /// Its default as SQL; empty for none.
    Default,
}

/// A table's structure with the user's edits, not yet applied.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StructureDraft {
    columns: Vec<DraftColumn>,
    /// The primary key's index, which isn't dropped as an index.
    primary: Option<String>,
    read_key: Vec<String>,
    /// Empty: none; `None` while it is the key read.
    key: Option<Vec<String>>,
    dropped_indexes: Vec<String>,
    added_indexes: Vec<IndexDef>,
    dropped_keys: Vec<String>,
    added_keys: Vec<ForeignKeyDef>,
}

impl StructureDraft {
    /// The structure as read, nothing changed.
    #[must_use]
    pub fn new(read: &TableStructure) -> Self {
        let primary = read.indexes.iter().find(|index| index.primary);
        /*
         * The index gives the key's order; the columns are flagged when
         * the driver lists no index for it.
         */
        let read_key = primary.map_or_else(
            || {
                read.columns
                    .iter()
                    .filter(|c| c.primary_key)
                    .map(|c| c.name.clone())
                    .collect()
            },
            |index| index.columns.clone(),
        );
        Self {
            columns: read.columns.iter().map(DraftColumn::read).collect(),
            primary: primary.map(|index| index.name.clone()),
            read_key,
            ..Self::default()
        }
    }

    /// The columns, read and added, in order.
    #[must_use]
    pub fn columns(&self) -> &[DraftColumn] {
        &self.columns
    }

    /**
     * Sets part `field` of column `ix` from the text typed.
     *
     * # Errors
     * Why the text can't be that part.
     */
    pub fn set(&mut self, ix: usize, field: ColumnField, text: &str) -> Result<(), String> {
        let text = text.trim();
        let taken = field == ColumnField::Name
            && self
                .columns
                .iter()
                .enumerate()
                .any(|(other, c)| other != ix && !c.dropped && c.name == text);
        let column = self
            .columns
            .get_mut(ix)
            .ok_or_else(|| "That column is gone.".to_owned())?;
        match field {
            ColumnField::Name if text.is_empty() => return Err("A column needs a name.".into()),
            ColumnField::Name if taken => {
                return Err(format!("Another column is named \u{201c}{text}\u{201d}."));
            }
            ColumnField::Name => text.clone_into(&mut column.name),
            ColumnField::Type if text.is_empty() => return Err("A column needs a type.".into()),
            ColumnField::Type => text.clone_into(&mut column.data_type),
            ColumnField::Nullable => {
                column.nullable = match text.to_ascii_lowercase().as_str() {
                    "yes" | "y" | "true" | "null" => true,
                    "no" | "n" | "false" | "not null" => false,
                    _ => return Err("Nullable is YES or NO.".into()),
                };
            }
            ColumnField::Default => column.default = (!text.is_empty()).then(|| text.to_owned()),
        }
        Ok(())
    }

    /// Adds a column named `name` of type `data_type`, accepting NULL; returns its index.
    pub fn add_column(&mut self, name: &str, data_type: &str) -> usize {
        self.columns.push(DraftColumn {
            original: None,
            name: name.to_owned(),
            data_type: data_type.to_owned(),
            nullable: true,
            default: None,
            dropped: false,
        });
        self.columns.len() - 1
    }

    /// The primary key's columns now, by their names now, in key order.
    #[must_use]
    pub fn primary_key(&self) -> Vec<String> {
        if let Some(key) = &self.key {
            return key.clone();
        }
        self.read_key_now()
    }

    /// None once one of its columns is dropped, as dropping it takes the key with it.
    fn read_key_now(&self) -> Vec<String> {
        self.read_key
            .iter()
            .map(|name| {
                self.columns
                    .iter()
                    .find(|c| c.original.as_ref().is_some_and(|o| o.name == *name))
                    .filter(|c| !c.dropped)
                    .map(|c| c.name.clone())
            })
            .collect::<Option<_>>()
            .unwrap_or_default()
    }

    /**
     * Makes `columns` (names separated by commas, in key order; empty for none) the primary key.
     *
     * # Errors
     * A column the table won't have, or one named twice.
     */
    pub fn set_primary_key(&mut self, columns: &str) -> Result<(), String> {
        let key = if names(columns).is_empty() {
            Vec::new()
        } else {
            self.own_columns(columns)?
        };
        if let Some(twice) = key
            .iter()
            .enumerate()
            .find_map(|(ix, name)| key[..ix].contains(name).then_some(name))
        {
            return Err(format!("\u{201c}{twice}\u{201d} is named twice."));
        }
        // A key read with a column dropped since is gone: none is a change.
        let unchanged = key == self.read_key_now() && key.len() == self.read_key.len();
        self.key = (!unchanged).then_some(key);
        Ok(())
    }

    /// Drops column `ix` (an added one is just removed), or keeps it again.
    pub fn set_dropped(&mut self, ix: usize, dropped: bool) {
        if dropped && self.columns.get(ix).is_some_and(|c| c.original.is_none()) {
            self.columns.remove(ix);
        } else if let Some(column) = self.columns.get_mut(ix) {
            column.dropped = dropped;
        }
    }

    /**
     * Adds an index named `name` on `columns` (names separated by commas, in key order).
     *
     * # Errors
     * No name, a name an added index has, no columns, or a column the table won't have.
     */
    pub fn add_index(&mut self, name: &str, columns: &str, unique: bool) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("An index needs a name.".into());
        }
        if self.added_indexes.iter().any(|index| index.name == name) {
            return Err(format!(
                "An index named \u{201c}{name}\u{201d} is being added already."
            ));
        }
        let columns = self.own_columns(columns)?;
        self.added_indexes.push(IndexDef {
            name: name.to_owned(),
            columns,
            unique,
            primary: false,
        });
        Ok(())
    }

    fn own_columns(&self, text: &str) -> Result<Vec<String>, String> {
        let names = names(text);
        if names.is_empty() {
            return Err("Name at least one column.".into());
        }
        let missing = names.iter().find(|name| {
            !self
                .columns
                .iter()
                .any(|column| !column.dropped && column.name == **name)
        });
        match missing {
            Some(name) => Err(format!("The table has no column \u{201c}{name}\u{201d}.")),
            None => Ok(names),
        }
    }

    /// The indexes added, in order.
    #[must_use]
    pub fn added_indexes(&self) -> &[IndexDef] {
        &self.added_indexes
    }

    /// The indexes read that are to be dropped.
    #[must_use]
    pub fn dropped_indexes(&self) -> &[String] {
        &self.dropped_indexes
    }

    /**
     * Drops index `name` (an added one is just removed), or keeps a dropped one again.
     *
     * # Errors
     * The primary key's index: it goes with the table's key, not alone.
     */
    pub fn toggle_index(&mut self, name: &str) -> Result<(), String> {
        if self.primary.as_deref() == Some(name) {
            return Err("The primary key isn't dropped as an index.".into());
        }
        toggle(
            &mut self.added_indexes,
            &mut self.dropped_indexes,
            name,
            |i| &i.name,
        );
        Ok(())
    }

    /**
     * Adds a foreign key: `columns` pointing at `references`'s `ref_columns` (none: its primary key).
     *
     * # Errors
     * No name or referenced table, a column the table won't have, or a column count that differs.
     */
    pub fn add_foreign_key(&mut self, key: &KeyText<'_>) -> Result<(), String> {
        let table = key.references.trim();
        if table.is_empty() {
            return Err("Name the table the key references.".into());
        }
        let columns = self.own_columns(key.columns)?;
        let ref_columns = names(key.ref_columns);
        if !ref_columns.is_empty() && ref_columns.len() != columns.len() {
            return Err("Name as many referenced columns as columns.".into());
        }
        let name = key.name.trim();
        if name.is_empty() {
            return Err("Name the key, so it can be dropped later.".into());
        }
        self.added_keys.push(ForeignKeyDef {
            name: Some(name.to_owned()),
            columns,
            ref_namespace: None,
            ref_table: table.to_owned(),
            ref_columns,
            on_update: String::new(),
            on_delete: key
                .on_delete
                .map_or_default(ReferentialAction::sql)
                .to_owned(),
        });
        Ok(())
    }

    /// The foreign keys added, in order.
    #[must_use]
    pub fn added_foreign_keys(&self) -> &[ForeignKeyDef] {
        &self.added_keys
    }

    /// The foreign keys read that are to be dropped, by name.
    #[must_use]
    pub fn dropped_foreign_keys(&self) -> &[String] {
        &self.dropped_keys
    }

    /**
     * Drops the foreign key named `name` (an added one is just removed), or keeps a dropped one again.
     *
     * # Errors
     * A key without a name: it can't be named to drop it.
     */
    pub fn toggle_foreign_key(&mut self, name: &str) -> Result<(), String> {
        if name.is_empty() {
            return Err("A foreign key without a name can't be dropped here.".into());
        }
        toggle(&mut self.added_keys, &mut self.dropped_keys, name, |k| {
            k.name.as_deref().unwrap_or_default()
        });
        Ok(())
    }

    /// The changes from what was read to the draft, in an order every engine takes.
    #[must_use]
    pub fn changes(&self) -> Vec<StructureChange> {
        /*
         * A key changed goes before the rest, as it may hold a column
         * dropped or renamed, and comes back after columns are added.
         */
        let mut changes: Vec<StructureChange> = self
            .key
            .iter()
            .filter(|_| !self.read_key.is_empty())
            .map(|_| StructureChange::DropPrimaryKey(self.primary.clone()))
            .chain(
                self.dropped_keys
                    .iter()
                    .cloned()
                    .map(StructureChange::DropForeignKey),
            )
            .chain(
                self.dropped_indexes
                    .iter()
                    .cloned()
                    .map(StructureChange::DropIndex),
            )
            .collect();
        // Every drop before a rename, which may take a dropped one's name.
        changes.extend(
            self.columns
                .iter()
                .filter(|column| column.dropped)
                .filter_map(|column| column.original.as_ref())
                .map(|original| StructureChange::DropColumn(original.name.clone())),
        );
        for column in &self.columns {
            let Some(original) = column.original.as_ref().filter(|_| !column.dropped) else {
                continue;
            };
            let name = &column.name;
            if *name != original.name {
                changes.push(StructureChange::RenameColumn {
                    from: original.name.clone(),
                    to: name.clone(),
                });
            }
            if column.data_type != original.data_type {
                changes.push(StructureChange::SetType {
                    column: name.clone(),
                    data_type: column.data_type.clone(),
                });
            }
            if column.nullable != original.nullable {
                changes.push(StructureChange::SetNullable {
                    column: name.clone(),
                    nullable: column.nullable,
                });
            }
            if column.default != original.default {
                changes.push(StructureChange::SetDefault {
                    column: name.clone(),
                    default: column.default.clone(),
                });
            }
        }
        changes.extend(
            self.columns
                .iter()
                .filter(|column| column.original.is_none())
                .map(|column| {
                    StructureChange::AddColumn(NewColumn {
                        name: column.name.clone(),
                        data_type: column.data_type.clone(),
                        nullable: column.nullable,
                        default: column.default.clone(),
                    })
                }),
        );
        changes.extend(
            self.key
                .iter()
                .filter(|key| !key.is_empty())
                .cloned()
                .map(StructureChange::AddPrimaryKey),
        );
        changes.extend(
            self.added_indexes
                .iter()
                .map(|index| StructureChange::AddIndex {
                    name: index.name.clone(),
                    columns: index.columns.clone(),
                    unique: index.unique,
                }),
        );
        changes.extend(
            self.added_keys
                .iter()
                .cloned()
                .map(StructureChange::AddForeignKey),
        );
        changes
    }

    /// Whether anything changed.
    #[must_use]
    pub fn is_changed(&self) -> bool {
        !self.changes().is_empty()
    }
}

/// What a foreign key does when the row it references is deleted (or its key updated).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReferentialAction {
    /// Delete (or update) the rows that reference it too.
    Cascade,
    /// Set their key columns to NULL.
    SetNull,
    /// Set their key columns to their defaults.
    SetDefault,
    /// Refuse, at once.
    Restrict,
    /// Refuse, when the statement ends.
    NoAction,
}

impl ReferentialAction {
    /// Every action, in menu order.
    pub const ALL: [Self; 5] = [
        Self::Cascade,
        Self::SetNull,
        Self::SetDefault,
        Self::Restrict,
        Self::NoAction,
    ];

    /// As SQL writes it, which is also its label.
    #[must_use]
    pub fn sql(self) -> &'static str {
        match self {
            Self::Cascade => "CASCADE",
            Self::SetNull => "SET NULL",
            Self::SetDefault => "SET DEFAULT",
            Self::Restrict => "RESTRICT",
            Self::NoAction => "NO ACTION",
        }
    }
}

/// A foreign key as typed in its form.
#[derive(Debug, Clone, Copy, Default)]
pub struct KeyText<'a> {
    /// The constraint's name.
    pub name: &'a str,
    /// This table's columns, separated by commas.
    pub columns: &'a str,
    /// The referenced table.
    pub references: &'a str,
    /// Its columns, separated by commas; empty for its primary key.
    pub ref_columns: &'a str,
    /// What deleting a referenced row does; `None` for the engine's default.
    pub on_delete: Option<ReferentialAction>,
}

fn names(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect()
}

fn toggle<T>(
    added: &mut Vec<T>,
    dropped: &mut Vec<String>,
    name: &str,
    name_of: impl Fn(&T) -> &str,
) {
    if let Some(ix) = added.iter().position(|item| name_of(item) == name) {
        added.remove(ix);
    } else if let Some(ix) = dropped.iter().position(|n| n == name) {
        dropped.remove(ix);
    } else {
        dropped.push(name.to_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read() -> TableStructure {
        let column = |name: &str, nullable| StructureColumn {
            name: name.into(),
            data_type: "text".into(),
            nullable,
            primary_key: false,
            default: None,
        };
        TableStructure {
            columns: vec![
                column("id", false),
                column("name", true),
                column("note", true),
            ],
            ..TableStructure::default()
        }
    }

    #[test]
    fn edits_become_changes_in_a_safe_order() {
        let mut draft = StructureDraft::new(&read());
        assert!(!draft.is_changed());
        draft.set(1, ColumnField::Name, " full_name ").unwrap();
        draft.set(1, ColumnField::Type, "varchar(80)").unwrap();
        draft.set(1, ColumnField::Nullable, "no").unwrap();
        draft.set(1, ColumnField::Default, "'x'").unwrap();
        draft.set_dropped(2, true);
        let age = draft.add_column("age", "int");
        draft.set(age, ColumnField::Default, "0").unwrap();
        draft.add_index("by_age", "age", false).unwrap();
        draft.toggle_index("old").unwrap();
        assert_eq!(
            draft.changes(),
            [
                StructureChange::DropIndex("old".into()),
                StructureChange::DropColumn("note".into()),
                StructureChange::RenameColumn {
                    from: "name".into(),
                    to: "full_name".into()
                },
                StructureChange::SetType {
                    column: "full_name".into(),
                    data_type: "varchar(80)".into()
                },
                StructureChange::SetNullable {
                    column: "full_name".into(),
                    nullable: false
                },
                StructureChange::SetDefault {
                    column: "full_name".into(),
                    default: Some("'x'".into())
                },
                StructureChange::AddColumn(NewColumn {
                    name: "age".into(),
                    data_type: "int".into(),
                    nullable: true,
                    default: Some("0".into())
                }),
                StructureChange::AddIndex {
                    name: "by_age".into(),
                    columns: vec!["age".into()],
                    unique: false
                },
            ]
        );
    }

    #[test]
    fn bad_text_is_refused_and_changes_nothing() {
        let mut draft = StructureDraft::new(&read());
        assert!(draft.set(0, ColumnField::Name, "").is_err());
        assert!(draft.set(0, ColumnField::Name, "name").is_err(), "taken");
        assert!(draft.set(0, ColumnField::Type, " ").is_err());
        assert!(draft.set(0, ColumnField::Nullable, "maybe").is_err());
        assert!(draft.set(9, ColumnField::Name, "x").is_err());
        assert!(!draft.is_changed());
        draft.set(1, ColumnField::Nullable, "YES").unwrap();
        draft.set(1, ColumnField::Default, "").unwrap();
        assert!(!draft.is_changed());
        draft.set_dropped(1, true);
        draft.set(0, ColumnField::Name, "name").unwrap();
        draft.set_dropped(1, false);
        assert!(draft.is_changed());
    }

    #[test]
    fn indexes_and_keys_toggle() {
        let mut read = read();
        read.indexes.push(IndexDef {
            name: "pk".into(),
            columns: vec!["id".into()],
            unique: true,
            primary: true,
        });
        let mut draft = StructureDraft::new(&read);
        assert!(draft.toggle_index("pk").is_err());
        draft.add_index("new", "id", true).unwrap();
        draft.toggle_index("new").unwrap();
        assert!(
            draft.added_indexes().is_empty(),
            "an added one is just removed"
        );
        draft.toggle_index("old").unwrap();
        assert_eq!(draft.dropped_indexes(), ["old"]);
        draft.toggle_index("old").unwrap();
        assert!(!draft.is_changed(), "kept again");
        draft.toggle_foreign_key("fk").unwrap();
        assert!(draft.toggle_foreign_key("").is_err(), "unnamed");
        assert_eq!(
            draft.changes(),
            [StructureChange::DropForeignKey("fk".into())]
        );
    }

    #[test]
    fn indexes_and_keys_name_columns_the_table_has() {
        let mut draft = StructureDraft::new(&read());
        draft.set_dropped(2, true);
        assert!(draft.add_index(" ", "id", false).is_err());
        assert!(draft.add_index("i", " , ", false).is_err());
        assert_eq!(
            draft.add_index("i", "id, note", false).unwrap_err(),
            "The table has no column \u{201c}note\u{201d}.",
            "dropped"
        );
        draft.add_index("i", " name , id ", true).unwrap();
        assert_eq!(draft.added_indexes()[0].columns, ["name", "id"]);
        assert!(draft.add_index("i", "id", false).is_err(), "taken");

        let key = KeyText {
            name: "k",
            columns: "id",
            references: "teams",
            ref_columns: "a, b",
            ..KeyText::default()
        };
        assert!(draft.add_foreign_key(&key).is_err(), "counts differ");
        assert!(
            draft
                .add_foreign_key(&KeyText {
                    references: "",
                    ..key
                })
                .is_err()
        );
        let named = KeyText {
            ref_columns: "",
            on_delete: Some(ReferentialAction::Cascade),
            ..key
        };
        assert!(
            draft
                .add_foreign_key(&KeyText { name: " ", ..named })
                .is_err(),
            "no name"
        );
        draft.add_foreign_key(&named).unwrap();
        let added = &draft.added_foreign_keys()[0];
        assert_eq!(
            (added.name.as_deref(), added.ref_columns.len()),
            (Some("k"), 0)
        );
        assert_eq!(added.on_delete, "CASCADE");
    }

    #[test]
    fn a_column_takes_the_name_of_one_dropped() {
        let mut draft = StructureDraft::new(&read());
        draft.set_dropped(2, true);
        draft.set(1, ColumnField::Name, "note").unwrap();
        assert_eq!(
            draft.changes(),
            [
                StructureChange::DropColumn("note".into()),
                StructureChange::RenameColumn {
                    from: "name".into(),
                    to: "note".into()
                },
            ]
        );
    }

    #[test]
    fn an_added_column_dropped_is_gone() {
        let mut draft = StructureDraft::new(&read());
        let ix = draft.add_column("tmp", "int");
        draft.set_dropped(ix, true);
        assert_eq!(draft.columns().len(), 3);
        assert!(!draft.is_changed());
    }

    fn keyed() -> TableStructure {
        let mut read = read();
        read.columns[0].primary_key = true;
        read.indexes.push(IndexDef {
            name: "t_pkey".into(),
            columns: vec!["id".into()],
            unique: true,
            primary: true,
        });
        read
    }

    #[test]
    fn the_primary_key_is_changed_dropped_or_made() {
        let mut draft = StructureDraft::new(&keyed());
        assert_eq!(draft.primary_key(), ["id"]);
        draft.set_primary_key("id, name").unwrap();
        assert_eq!(draft.primary_key(), ["id", "name"]);
        assert_eq!(
            draft.changes(),
            [
                StructureChange::DropPrimaryKey(Some("t_pkey".into())),
                StructureChange::AddPrimaryKey(vec!["id".into(), "name".into()]),
            ]
        );
        draft.set_primary_key("").unwrap();
        assert_eq!(
            draft.changes(),
            [StructureChange::DropPrimaryKey(Some("t_pkey".into()))],
            "dropped, none made"
        );
        draft.set_primary_key(" id ").unwrap();
        assert!(!draft.is_changed(), "back to the key read");

        let mut draft = StructureDraft::new(&read());
        assert_eq!(draft.primary_key(), Vec::<String>::new());
        draft.set_primary_key("note").unwrap();
        assert_eq!(
            draft.changes(),
            [StructureChange::AddPrimaryKey(vec!["note".into()])]
        );
    }

    #[test]
    fn the_key_follows_renames_and_is_made_after_added_columns() {
        let mut draft = StructureDraft::new(&keyed());
        draft.set(0, ColumnField::Name, "user_id").unwrap();
        assert_eq!(draft.primary_key(), ["user_id"], "renamed with its column");
        draft.set_primary_key("user_id").unwrap();
        assert_eq!(draft.changes().len(), 1, "only the rename");

        let added = draft.add_column("code", "text");
        draft.set_primary_key("code").unwrap();
        let changes = draft.changes();
        assert_eq!(
            changes.first(),
            Some(&StructureChange::DropPrimaryKey(Some("t_pkey".into())))
        );
        assert_eq!(
            changes.last(),
            Some(&StructureChange::AddPrimaryKey(vec!["code".into()]))
        );
        assert!(matches!(
            changes[changes.len() - 2],
            StructureChange::AddColumn(_)
        ));
        assert_eq!(added, 3);

        let mut draft = StructureDraft::new(&keyed());
        draft.set_dropped(0, true);
        assert_eq!(draft.primary_key(), Vec::<String>::new());
        draft.set_primary_key("").unwrap();
        assert!(
            draft
                .changes()
                .contains(&StructureChange::DropPrimaryKey(Some("t_pkey".into())))
        );
    }

    #[test]
    fn a_key_names_columns_the_table_has_once() {
        let mut draft = StructureDraft::new(&read());
        assert!(draft.set_primary_key("nope").is_err());
        assert!(
            draft
                .set_primary_key("id, id")
                .unwrap_err()
                .contains("twice")
        );
        assert!(!draft.is_changed(), "refused keys change nothing");
    }

    #[test]
    fn dropping_one_of_a_composite_keys_columns_drops_the_key() {
        let mut read = keyed();
        read.columns[1].primary_key = true;
        read.indexes[0].columns.push("name".into());
        let mut draft = StructureDraft::new(&read);
        assert_eq!(draft.primary_key(), ["id", "name"]);
        draft.set_dropped(1, true);
        assert_eq!(
            draft.primary_key(),
            Vec::<String>::new(),
            "PostgreSQL drops the whole key with it"
        );
        draft.set_primary_key("id").unwrap();
        assert_eq!(
            draft.changes().first(),
            Some(&StructureChange::DropPrimaryKey(Some("t_pkey".into())))
        );
    }
}
