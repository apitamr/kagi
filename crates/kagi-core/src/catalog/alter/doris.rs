/*!
 * What Apache Doris can't change from the Structure view: `MODIFY` runs as a background
 * job refusing other changes until it ends, so it is left to a query tab.
 */

use super::Refusals;

/// What Doris refuses here, and why.
pub(super) const REFUSALS: Refusals = Refusals {
    columns: COLUMNS,
    indexes: INDEXES,
    keys: KEYS,
    primary: PRIMARY,
};

const COLUMNS: &str = "Doris changes a column's type, NULL or default in a background job: \
     run ALTER TABLE … MODIFY COLUMN in a query tab, and SHOW ALTER TABLE COLUMN says when it's done.";
const INDEXES: &str = "Doris's indexes take a kind: add one with CREATE INDEX … USING INVERTED \
     in a query tab.";
const KEYS: &str = "Doris has no foreign keys.";
const PRIMARY: &str = "Doris sets a table's key (unique, duplicate or aggregate) when \
     it creates it; it can't be changed afterwards.";

#[cfg(test)]
mod tests {
    use super::super::{
        AlterTarget, NewColumn, StructureChange, alter_statements, alters_foreign_keys,
        primary_key_refusal,
    };
    use crate::{Planner, StructureColumn};

    #[test]
    fn doris_adds_renames_and_drops_columns_and_leaves_the_rest_to_a_query() {
        let columns = [StructureColumn {
            name: "name".into(),
            data_type: "varchar(50)".into(),
            nullable: true,
            primary_key: false,
            default: None,
        }];
        let target = AlterTarget {
            namespace: Some("shop"),
            table: "users",
            columns: &columns,
        };
        let made = alter_statements(
            Planner::Doris,
            &target,
            &[
                StructureChange::AddColumn(NewColumn {
                    name: "age".into(),
                    data_type: "INT".into(),
                    nullable: true,
                    default: None,
                }),
                StructureChange::RenameColumn {
                    from: "name".into(),
                    to: "full_name".into(),
                },
                StructureChange::DropColumn("age".into()),
            ],
        )
        .unwrap();
        assert_eq!(
            made.statements,
            [
                "ALTER TABLE `shop`.`users` ADD COLUMN `age` INT",
                "ALTER TABLE `shop`.`users` RENAME COLUMN `name` `full_name`",
                "ALTER TABLE `shop`.`users` DROP COLUMN `age`",
            ]
        );
        let modify = StructureChange::SetType {
            column: "name".into(),
            data_type: "TEXT".into(),
        };
        let refused = alter_statements(Planner::Doris, &target, &[modify]).unwrap_err();
        assert!(refused.why.contains("MODIFY COLUMN"), "{}", refused.why);
        assert!(primary_key_refusal(Planner::Doris, true).is_some());
        assert!(!alters_foreign_keys(Planner::Doris));
    }
}
