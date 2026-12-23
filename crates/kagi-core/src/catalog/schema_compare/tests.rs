use super::*;

fn column(name: &str, data_type: &str, nullable: bool) -> StructureColumn {
    StructureColumn {
        name: name.into(),
        data_type: data_type.into(),
        nullable,
        primary_key: false,
        default: None,
    }
}

fn users(extra: bool) -> TableStructure {
    let mut id = column("id", "bigint", false);
    id.primary_key = true;
    let mut columns = vec![id, column("email", "text", false)];
    if extra {
        columns.push(column("nickname", "text", true));
    }
    TableStructure {
        columns,
        indexes: vec![
            IndexDef {
                name: "users_pkey".into(),
                columns: vec!["id".into()],
                unique: true,
                primary: true,
            },
            IndexDef {
                name: "users_email".into(),
                columns: vec!["email".into()],
                unique: true,
                primary: false,
            },
        ],
        foreign_keys: Vec::new(),
    }
}

fn orders() -> TableStructure {
    TableStructure {
        columns: vec![
            column("id", "bigint", false),
            column("user_id", "bigint", false),
        ],
        indexes: Vec::new(),
        foreign_keys: vec![ForeignKeyDef {
            name: Some("orders_user".into()),
            columns: vec!["user_id".into()],
            ref_namespace: None,
            ref_table: "users".into(),
            ref_columns: vec!["id".into()],
            on_update: "NO ACTION".into(),
            on_delete: "CASCADE".into(),
        }],
    }
}

fn schemas() -> (SchemaTables, SchemaTables) {
    let source: SchemaTables = [
        ("users".to_owned(), users(true)),
        ("orders".to_owned(), orders()),
    ]
    .into();
    let mut old_users = users(false);
    old_users.columns[1].data_type = "VARCHAR(80)".into();
    old_users.indexes[1].unique = false;
    let target: SchemaTables = [
        ("users".to_owned(), old_users),
        ("legacy".to_owned(), users(false)),
    ]
    .into();
    (source, target)
}

#[test]
fn tables_are_missing_extra_or_changed() {
    let (source, target) = schemas();
    let diffs = compare_schemas(&source, &target);
    let kinds: Vec<(&str, &TableDifference)> = diffs
        .iter()
        .map(|d| (d.table.as_str(), &d.difference))
        .collect();
    assert_eq!(kinds[0], ("legacy", &TableDifference::Extra));
    assert_eq!(kinds[1], ("orders", &TableDifference::Missing));
    let TableDifference::Changed(changes) = kinds[2].1 else {
        panic!("users changed");
    };
    assert_eq!(
        changes,
        &[
            StructureChange::DropIndex("users_email".into()),
            StructureChange::SetType {
                column: "email".into(),
                data_type: "text".into()
            },
            StructureChange::AddColumn(NewColumn {
                name: "nickname".into(),
                data_type: "text".into(),
                nullable: true,
                default: None,
            }),
            StructureChange::AddIndex {
                name: "users_email".into(),
                columns: vec!["email".into()],
                unique: true
            },
        ]
    );
    assert!(
        compare_schemas(&source, &source).is_empty(),
        "the same schema"
    );
}

#[test]
fn types_compare_without_case_or_spaces() {
    let mut want = users(false);
    want.columns[1].data_type = "DECIMAL(10, 2)".into();
    let mut have = users(false);
    have.columns[1].data_type = "decimal(10,2)".into();
    assert_eq!(table_changes(&want, &have), []);
}

#[test]
fn the_text_lists_columns_indexes_and_keys() {
    let tables: SchemaTables = [("orders".to_owned(), orders())].into();
    assert_eq!(
        schema_text(&tables),
        "TABLE orders\n  id bigint NOT NULL\n  user_id bigint NOT NULL\n  \
         FOREIGN KEY orders_user (user_id) REFERENCES users (id) ON UPDATE NO ACTION ON DELETE CASCADE\n\n"
    );
}

#[test]
fn the_script_creates_drops_and_alters_on_the_target() {
    let (source, target) = schemas();
    let diffs = compare_schemas(&source, &target);
    let script = sync_script(
        Dialect::Postgres,
        Some(Dialect::Postgres),
        Some("public"),
        &diffs,
        &source,
        &target,
    );
    assert!(
        script.contains("DROP TABLE \"public\".\"legacy\";"),
        "{script}"
    );
    assert!(
        script.contains("CREATE TABLE \"public\".\"orders\" ("),
        "{script}"
    );
    assert!(
        script.contains("FOREIGN KEY (\"user_id\") REFERENCES \"public\".\"users\""),
        "{script}"
    );
    assert!(
        script.contains("ALTER TABLE \"public\".\"users\" ALTER COLUMN \"email\" TYPE text;"),
        "{script}"
    );
    assert!(script.contains("ADD COLUMN \"nickname\" text"), "{script}");

    let sqlite = sync_script(
        Dialect::Sqlite,
        Some(Dialect::Postgres),
        Some("main"),
        &diffs,
        &source,
        &target,
    );
    assert!(sqlite.contains("-- users: SQLite can't"), "{sqlite}");
    assert!(
        sqlite.starts_with("-- The source is another engine"),
        "{sqlite}"
    );
    assert!(
        sqlite.contains("CREATE TABLE \"main\".\"orders\""),
        "{sqlite}"
    );
    assert!(
        sqlite.contains("-- orders: SQLite can't add a foreign key"),
        "{sqlite}"
    );
}

#[test]
fn a_different_primary_key_is_a_note() {
    let want = users(false);
    let mut have = users(false);
    have.columns[0].primary_key = false;
    have.columns[1].primary_key = true;
    let source: SchemaTables = [("users".to_owned(), want)].into();
    let target: SchemaTables = [("users".to_owned(), have)].into();
    let diffs = compare_schemas(&source, &target);
    assert_eq!(diffs.len(), 1, "differs though no change can say how");
    let note = diffs[0].note.as_deref().unwrap();
    assert!(note.contains("(email)") && note.contains("(id)"), "{note}");
    let script = sync_script(Dialect::Postgres, None, None, &diffs, &source, &target);
    assert!(script.starts_with("-- users: its primary key"), "{script}");
}
