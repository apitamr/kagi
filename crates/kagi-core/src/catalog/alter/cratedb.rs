//! What `CrateDB` can't change with `ALTER TABLE`: all but adding, renaming and dropping columns.

use super::Refusals;

/// What `CrateDB` refuses, and why.
pub(super) const REFUSALS: Refusals = Refusals {
    columns: COLUMNS,
    indexes: INDEXES,
    keys: KEYS,
    primary: PRIMARY,
};

const COLUMNS: &str = "CrateDB can't change a column's type, NULL or default: \
     copy the table into a new one with INSERT INTO … SELECT.";
const INDEXES: &str =
    "CrateDB indexes every column itself; a full-text index is set when the table is created.";
const KEYS: &str = "CrateDB has no foreign keys.";
const PRIMARY: &str =
    "CrateDB sets a table's primary key when it creates it; it can't be changed afterwards.";

#[cfg(test)]
mod tests {
    use super::super::StructureChange;
    use super::super::{
        AlterPlan, AlterRefused, AlterTarget, NewColumn, alter_statements, alters_foreign_keys,
        primary_key_refusal,
    };
    use crate::{Planner, StructureColumn};

    fn plan(server: Planner, changes: &[StructureChange]) -> Result<AlterPlan, AlterRefused> {
        let column = |name: &str, data_type: &str| StructureColumn {
            name: name.into(),
            data_type: data_type.into(),
            nullable: name != "id",
            primary_key: name == "id",
            default: None,
        };
        let columns = [column("id", "integer"), column("name", "text")];
        let target = AlterTarget {
            namespace: Some("app"),
            table: "users",
            columns: &columns,
        };
        alter_statements(server, &target, changes)
    }

    #[test]
    fn cratedb_adds_renames_and_drops_columns_one_at_a_time() {
        let columns = [
            StructureChange::AddColumn(NewColumn {
                name: "age".into(),
                data_type: "integer".into(),
                nullable: true,
                default: Some("0".into()),
            }),
            StructureChange::RenameColumn {
                from: "name".into(),
                to: "full_name".into(),
            },
            StructureChange::DropColumn("age".into()),
        ];
        let made = plan(Planner::Crate, &columns).unwrap();
        assert_eq!(
            made.statements,
            [
                "ALTER TABLE \"app\".\"users\" ADD COLUMN \"age\" integer DEFAULT 0",
                "ALTER TABLE \"app\".\"users\" RENAME COLUMN \"name\" TO \"full_name\"",
                "ALTER TABLE \"app\".\"users\" DROP COLUMN \"age\"",
            ]
        );
        assert!(!made.transactional, "no transactions to undo them in");

        for (change, says) in [
            (
                StructureChange::SetType {
                    column: "id".into(),
                    data_type: "bigint".into(),
                },
                "INSERT INTO",
            ),
            (
                StructureChange::SetNullable {
                    column: "name".into(),
                    nullable: false,
                },
                "INSERT INTO",
            ),
            (
                StructureChange::AddIndex {
                    name: "by_name".into(),
                    columns: vec!["name".into()],
                    unique: false,
                },
                "indexes every column",
            ),
            (
                StructureChange::DropForeignKey("fk".into()),
                "no foreign keys",
            ),
            (
                StructureChange::AddPrimaryKey(vec!["id".into()]),
                "primary key",
            ),
        ] {
            let refused = plan(Planner::Crate, &[change]).unwrap_err();
            assert!(refused.why.contains(says), "{}", refused.why);
        }
        assert!(primary_key_refusal(Planner::Crate, true).is_some());
        assert!(!alters_foreign_keys(Planner::Crate));
    }
}
