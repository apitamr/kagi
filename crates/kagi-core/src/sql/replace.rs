//! Saving an edited definition back: `CREATE OR REPLACE`, or the old one dropped first where the engine has none for the kind.

use crate::sql::{
    guard::{Word, name_at, statements},
    sql_scan::first_unquoted,
};
use crate::{AlterPlan, DbObject, Dialect, Planner, RoutineKind};

/// How an edited definition is saved back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replacement {
    /// The statements, run in turn.
    pub plan: AlterPlan,
    /// What dropping the old one first costs, where it does.
    pub warning: Option<&'static str>,
}

const MYSQL_ROUTINE: &str = "MySQL has no CREATE OR REPLACE for routines: the old one is \
     dropped first and stays gone if creating the new one fails (the text stays here, to fix \
     and save again).";
const SINGLESTORE_VIEW: &str = "SingleStore has no CREATE OR REPLACE for views: the old one \
     is dropped first and stays gone if creating the new one fails (the text stays here, to fix \
     and save again).";
const MATERIALIZED: &str = "A materialized view is dropped and made again: its indexes, \
     grants and comments go with it, and views that use it stop the drop.";

/**
 * The statements that save `text`, an edited `CREATE` statement of `object`, back in place of it on `server`.
 *
 * # Errors
 * `text` isn't one `CREATE` statement of `object`, or `object` is a sequence or a role.
 */
pub fn replace_plan(
    server: impl Into<Planner>,
    object: &DbObject,
    text: &str,
) -> Result<Replacement, String> {
    let server = server.into();
    let dialect = server.dialect();
    let (text, words) = one_statement(text)?;
    let Some(create) = words.first().filter(|w| w.is("create")) else {
        return Err("Saving runs the CREATE statement; this text doesn't start with one.".into());
    };
    let (kinds, name) = match object {
        DbObject::View { name, .. } => (&["view"][..], name),
        DbObject::Routine { routine, .. } => match routine.kind {
            RoutineKind::Function => (&["function", "macro"][..], &routine.name),
            RoutineKind::Procedure => (&["procedure"][..], &routine.name),
        },
        DbObject::Sequence { .. } | DbObject::Role(_) => {
            return Err("Sequences and roles are changed with ALTER, not saved back.".into());
        }
    };
    let kind = words
        .iter()
        .find(|w| kinds.iter().any(|k| w.is(k)))
        .ok_or_else(|| format!("This text creates something else than a {}.", kinds[0]))?;
    let named = last_part(name_at(text, kind.end));
    if !named.eq_ignore_ascii_case(name) {
        return Err(format!(
            "This text creates \u{201c}{named}\u{201d}, not \u{201c}{name}\u{201d}; \
             saving would replace one with the other. Run it as a query to make a new one."
        ));
    }
    let replaces = words.get(1).is_some_and(|w| w.is("or"));
    let materialized = words
        .iter()
        .take_while(|w| !w.is("view"))
        .any(|w| w.is("materialized"));
    let qualified = |namespace: &str, name: &str| dialect.qualified(Some(namespace), name);
    let drop_first = |what: &str, name: String, transactional: bool| AlterPlan {
        statements: vec![format!("DROP {what} IF EXISTS {name}"), text.to_owned()],
        transactional,
    };
    Ok(match (object, dialect) {
        (DbObject::View { namespace, name }, _) if server == Planner::Singlestore => Replacement {
            // Its DDL commits each statement, as MySQL's does.
            plan: drop_first("VIEW", qualified(namespace, name), false),
            warning: Some(SINGLESTORE_VIEW),
        },
        (DbObject::View { namespace, name }, Dialect::Postgres) if materialized => Replacement {
            plan: drop_first("MATERIALIZED VIEW", qualified(namespace, name), true),
            warning: Some(MATERIALIZED),
        },
        (DbObject::View { namespace, name }, Dialect::Sqlite) => Replacement {
            plan: drop_first("VIEW", qualified(namespace, name), true),
            warning: None,
        },
        // `SingleStore` replaces its routines in place.
        (DbObject::Routine { namespace, routine }, Dialect::Mysql)
            if server != Planner::Singlestore =>
        {
            let keyword = match routine.kind {
                RoutineKind::Function => "FUNCTION",
                RoutineKind::Procedure => "PROCEDURE",
            };
            Replacement {
                // MySQL commits each DDL statement.
                plan: drop_first(keyword, qualified(namespace, &routine.name), false),
                warning: Some(MYSQL_ROUTINE),
            }
        }
        _ => Replacement {
            plan: AlterPlan::single(if replaces {
                text.to_owned()
            } else {
                format!("{} OR REPLACE{}", &text[..create.end], &text[create.end..])
            }),
            warning: None,
        },
    })
}

/// Whether `object`'s definition can be edited and saved back.
#[must_use]
pub fn saves_back(object: &DbObject) -> bool {
    matches!(object, DbObject::View { .. } | DbObject::Routine { .. })
}

/// `text` cut after its one statement, with its top-level words.
fn one_statement(text: &str) -> Result<(&str, Vec<Word<'_>>), String> {
    let text = text.trim();
    let mut found = statements(text)
        .into_iter()
        .filter(|words| !words.is_empty());
    let words = found
        .next()
        .ok_or_else(|| "There is no statement to save.".to_owned())?;
    if found.next().is_some() {
        return Err("Save one CREATE statement at a time.".into());
    }
    let end = words.last().map_or(0, |w| w.end);
    let cut = first_unquoted(&text[end..], ';').map_or(text.len(), |at| end + at);
    Ok((text[..cut].trim_end(), words))
}

fn last_part(name: &str) -> String {
    let part = name.rsplit('.').next().unwrap_or(name);
    part.trim_matches(|c| matches!(c, '"' | '`' | '[' | ']'))
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Routine;

    fn view() -> DbObject {
        DbObject::View {
            namespace: "app".into(),
            name: "active".into(),
        }
    }

    fn routine(kind: RoutineKind) -> DbObject {
        DbObject::Routine {
            namespace: "app".into(),
            routine: Routine {
                name: "f".into(),
                kind,
                arguments: String::new(),
            },
        }
    }

    #[test]
    fn or_replace_goes_in_once() {
        let plan = replace_plan(
            Dialect::Postgres,
            &view(),
            "CREATE VIEW app.active AS SELECT 1;",
        )
        .unwrap()
        .plan;
        assert_eq!(
            plan.statements,
            ["CREATE OR REPLACE VIEW app.active AS SELECT 1"]
        );
        let plan = replace_plan(
            Dialect::Postgres,
            &routine(RoutineKind::Function),
            "-- edited\ncreate or replace function app.f() returns int as $$ select 1 $$ language sql",
        )
        .unwrap()
        .plan;
        assert!(
            plan.statements[0].starts_with("-- edited\ncreate or replace function"),
            "{plan:?}"
        );
        let mysql = replace_plan(
            Dialect::Mysql,
            &view(),
            "CREATE ALGORITHM=UNDEFINED DEFINER=`root`@`%` VIEW `active` AS select 1",
        )
        .unwrap()
        .plan;
        assert_eq!(
            mysql.statements,
            ["CREATE OR REPLACE ALGORITHM=UNDEFINED DEFINER=`root`@`%` VIEW `active` AS select 1"]
        );
        let duckdb = replace_plan(
            Dialect::Duckdb,
            &routine(RoutineKind::Function),
            "CREATE MACRO app.f() AS 1",
        )
        .unwrap()
        .plan;
        assert_eq!(duckdb.statements, ["CREATE OR REPLACE MACRO app.f() AS 1"]);
    }

    #[test]
    fn engines_without_or_replace_drop_it_first() {
        let sqlite = replace_plan(Dialect::Sqlite, &view(), "CREATE VIEW active AS SELECT 2")
            .unwrap()
            .plan;
        assert_eq!(
            sqlite.statements,
            [
                r#"DROP VIEW IF EXISTS "app"."active""#,
                "CREATE VIEW active AS SELECT 2"
            ]
        );
        assert!(sqlite.transactional);
        let mysql = replace_plan(
            Dialect::Mysql,
            &routine(RoutineKind::Procedure),
            "CREATE PROCEDURE `f`() BEGIN SELECT 1; END",
        )
        .unwrap()
        .plan;
        assert_eq!(mysql.statements[0], "DROP PROCEDURE IF EXISTS `app`.`f`");
        assert!(!mysql.transactional, "MySQL commits each DDL statement");
        let materialized = replace_plan(
            Dialect::Postgres,
            &view(),
            "CREATE MATERIALIZED VIEW app.active AS SELECT 1",
        )
        .unwrap()
        .plan;
        assert_eq!(
            materialized.statements[0],
            r#"DROP MATERIALIZED VIEW IF EXISTS "app"."active""#
        );
    }

    #[test]
    fn singlestore_drops_views_first_and_replaces_routines() {
        let view = replace_plan(
            Planner::Singlestore,
            &view(),
            "CREATE DEFINER=`root`@`%` SCHEMA_BINDING=OFF VIEW `active` AS SELECT 2",
        )
        .unwrap();
        assert_eq!(
            view.plan.statements,
            [
                "DROP VIEW IF EXISTS `app`.`active`",
                "CREATE DEFINER=`root`@`%` SCHEMA_BINDING=OFF VIEW `active` AS SELECT 2"
            ]
        );
        assert!(!view.plan.transactional);
        assert_eq!(view.warning, Some(SINGLESTORE_VIEW));
        let procedure = replace_plan(
            Planner::Singlestore,
            &routine(RoutineKind::Procedure),
            "CREATE PROCEDURE `f`() AS BEGIN ECHO SELECT 1; END",
        )
        .unwrap();
        assert_eq!(
            procedure.plan.statements,
            ["CREATE OR REPLACE PROCEDURE `f`() AS BEGIN ECHO SELECT 1; END"]
        );
        assert_eq!(procedure.warning, None);
    }

    #[test]
    fn dropping_first_says_what_it_costs() {
        let mysql = replace_plan(
            Dialect::Mysql,
            &routine(RoutineKind::Function),
            "CREATE FUNCTION f() RETURNS INT RETURN 1",
        )
        .unwrap();
        assert_eq!(mysql.warning, Some(MYSQL_ROUTINE));
        let materialized = replace_plan(
            Dialect::Postgres,
            &view(),
            "CREATE MATERIALIZED VIEW app.active AS SELECT 1",
        )
        .unwrap();
        assert_eq!(materialized.warning, Some(MATERIALIZED));
        let plain =
            replace_plan(Dialect::Postgres, &view(), "CREATE VIEW active AS SELECT 1").unwrap();
        assert_eq!(plain.warning, None);
    }

    #[test]
    fn another_name_or_kind_is_refused() {
        let renamed = replace_plan(Dialect::Sqlite, &view(), "CREATE VIEW other AS SELECT 1");
        assert!(renamed.unwrap_err().contains("\u{201c}other\u{201d}, not"));
        assert!(replace_plan(Dialect::Sqlite, &view(), "CREATE TABLE active (a int)").is_err());
        assert!(
            replace_plan(
                Dialect::Postgres,
                &view(),
                r#"CREATE VIEW "app"."ACTIVE" AS SELECT 1"#
            )
            .is_ok(),
            "names compare without quotes or case"
        );
    }

    #[test]
    fn one_statement_is_saved_and_a_trailing_comment_dropped() {
        let plan = replace_plan(
            Dialect::Postgres,
            &view(),
            "CREATE VIEW active AS SELECT 'a;b'; -- note",
        )
        .unwrap()
        .plan;
        assert_eq!(
            plan.statements,
            ["CREATE OR REPLACE VIEW active AS SELECT 'a;b'"]
        );
        assert_eq!(
            replace_plan(
                Dialect::Postgres,
                &view(),
                "CREATE VIEW active AS SELECT 1; SELECT 2"
            )
            .unwrap_err(),
            "Save one CREATE statement at a time."
        );
        let body = replace_plan(
            Dialect::Mysql,
            &routine(RoutineKind::Procedure),
            "CREATE PROCEDURE f() BEGIN SELECT 1; SELECT 2; END;",
        )
        .unwrap()
        .plan;
        assert_eq!(
            body.statements[1],
            "CREATE PROCEDURE f() BEGIN SELECT 1; SELECT 2; END"
        );
    }

    #[test]
    fn only_a_create_of_a_view_or_routine_saves() {
        assert!(replace_plan(Dialect::Postgres, &view(), "SELECT 1").is_err());
        assert!(replace_plan(Dialect::Postgres, &view(), "  ").is_err());
        let sequence = DbObject::Sequence {
            namespace: "app".into(),
            name: "s".into(),
        };
        assert!(replace_plan(Dialect::Postgres, &sequence, "CREATE SEQUENCE s").is_err());
        assert!(!saves_back(&sequence) && saves_back(&view()));
    }
}
