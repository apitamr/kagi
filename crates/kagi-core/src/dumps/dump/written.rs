/*!
 * A dump Kagi writes itself through a session, for a database whose
 * engine's tools can't read it (`pg_dump` and `CockroachDB`), in order:
 *
 * 1. the roles (made if missing, without passwords) and their memberships;
 * 2. its schemas, types, tables, views and sequences as the server writes
 *    them, then its functions and procedures (which may use the tables);
 * 3. each table's rows as `INSERT`s a page at a time, every page read at
 *    one snapshot;
 * 4. each used sequence set where it was;
 * 5. what checks the rows (foreign keys), so a restore never trips on
 *    their order;
 * 6. the grants. One on the database itself is a comment, as the dump
 *    restores into any: restoring with Kagi ([`database_grants`]) runs it
 *    on the database restored into, and plain SQL skips it.
 *
 * Every value is read as text and written as a text literal: the server
 * turns it back into the column's type.
 */

use crate::sql::sql_scan::{first_unquoted, is_blank};
use crate::{Dialect, TableDef, Value};

const DATABASE_GRANT: &str = "-- On the database: ";
const THE_DATABASE: &str = "<it>";

/**
 * A dump read back a piece at a time, its statements given out as each
 * ends: a `;` outside quotes, comments and dollar quotes.
 */
#[derive(Debug, Default)]
pub struct StatementReader {
    pending: String,
}

impl StatementReader {
    /// The statements `text` ends, with what came before it.
    pub fn push(&mut self, text: &str) -> Vec<String> {
        self.pending.push_str(text);
        let mut statements = Vec::new();
        while let Some(end) = first_unquoted(&self.pending, ';') {
            let statement: String = self.pending.drain(..=end).collect();
            if !is_blank(&statement) {
                statements.push(statement.trim().to_owned());
            }
        }
        statements
    }

    /// What is left at the end: a last statement without its `;`, or the grants on the database.
    #[must_use]
    pub fn finish(self) -> Option<String> {
        let rest = self.pending.trim();
        (!rest.is_empty()).then(|| rest.to_owned())
    }
}

/// The grants on the database a piece of a dump holds as comments, on `database`.
#[must_use]
pub fn database_grants(text: &str, dialect: Dialect, database: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| line.trim().strip_prefix(DATABASE_GRANT))
        .map(|grant| grant.replace(THE_DATABASE, &dialect.quote(database)))
        .collect()
}

/// Whether `text` runs anything, beyond comments.
#[must_use]
pub fn runs_anything(text: &str) -> bool {
    !is_blank(text)
}

/// The query for the cluster's roles, but its own: name, options and memberships.
pub const ROLES_SQL: &str = "SELECT username, options::STRING, member_of::STRING \
     FROM [SHOW USERS] WHERE username NOT IN ('admin', 'root') ORDER BY 1";

/// The query for the grants on the database's objects, but to its own roles and on system schemas.
pub const GRANTS_SQL: &str = "SELECT schema_name, object_name, object_type, grantee, \
     privilege_type, is_grantable::STRING FROM [SHOW GRANTS] \
     WHERE grantee NOT IN ('admin', 'root') AND (schema_name IS NULL OR schema_name NOT IN \
     ('pg_catalog', 'information_schema', 'crdb_internal', 'pg_extension')) \
     ORDER BY 1, 2, 4, 5";

/// [`ROLES_SQL`]'s rows as statements: every role made if missing, then its memberships.
#[must_use]
pub fn role_statements(dialect: Dialect, rows: &[Vec<Value>]) -> Vec<String> {
    let mut made = Vec::new();
    let mut members = Vec::new();
    for row in rows {
        let [name, options, member_of] = [0, 1, 2].map(|ix| text(row, ix));
        if name.is_empty() {
            continue;
        }
        let options: Vec<String> = options
            .split(", ")
            .filter(|option| !option.is_empty())
            .map(|option| match option.split_once('=') {
                Some((key, value)) => format!("{key} {}", dialect.string_literal(value)),
                None => option.to_owned(),
            })
            .collect();
        let with = if options.is_empty() {
            String::new()
        } else {
            format!(" WITH {}", options.join(" "))
        };
        // A role that may log in is a user.
        let kind = if options.iter().any(|o| o == "NOLOGIN") {
            "ROLE"
        } else {
            "USER"
        };
        made.push(format!(
            "CREATE {kind} IF NOT EXISTS {}{with};",
            dialect.quote(name)
        ));
        for role in member_of
            .trim_matches(['{', '}'])
            .split(',')
            .filter(|role| !role.is_empty())
        {
            members.push(format!(
                "GRANT {} TO {};",
                dialect.quote(role.trim_matches('"')),
                dialect.quote(name)
            ));
        }
    }
    made.extend(members);
    made
}

/**
 * [`GRANTS_SQL`]'s rows as `GRANT`s; `procedures` (schema and name) tell a
 * procedure from a function, which the server lists alike.
 */
#[must_use]
pub fn grant_statements(
    dialect: Dialect,
    rows: &[Vec<Value>],
    procedures: &[(String, String)],
) -> Vec<String> {
    let mut grants = Vec::new();
    for row in rows {
        let [schema, object, kind, grantee, privilege, grantable] =
            [0, 1, 2, 3, 4, 5].map(|ix| text(row, ix));
        let on = match kind {
            "database" => {
                grants.push(format!(
                    "{DATABASE_GRANT}GRANT {privilege} ON DATABASE {THE_DATABASE} TO {};",
                    dialect.quote(grantee)
                ));
                continue;
            }
            "schema" => format!("SCHEMA {}", dialect.quote(schema)),
            // An enum's array type (`_mood`) comes with it.
            "type" if object.starts_with('_') => continue,
            "table" | "sequence" | "type" => format!(
                "{} {}",
                kind.to_ascii_uppercase(),
                dialect.qualified(Some(schema), object)
            ),
            "routine" => {
                let name = object.split('(').next().unwrap_or(object);
                let procedure = procedures.iter().any(|(s, n)| s == schema && n == name);
                let keyword = if procedure { "PROCEDURE" } else { "FUNCTION" };
                let arguments = &object[name.len()..];
                format!(
                    "{keyword} {}{arguments}",
                    dialect.qualified(Some(schema), name)
                )
            }
            _ => continue,
        };
        let option = if grantable == "true" {
            " WITH GRANT OPTION"
        } else {
            ""
        };
        grants.push(format!(
            "GRANT {privilege} ON {on} TO {}{option};",
            dialect.quote(grantee)
        ));
    }
    grants
}

fn text(row: &[Value], ix: usize) -> &str {
    match row.get(ix) {
        Some(Value::Text(text)) => text,
        _ => "",
    }
}

/**
 * `routines`' statements (schema, name, statement), each after the routines
 * it names, as the server checks a routine's body when it is made.
 */
#[must_use]
pub fn in_dependency_order(routines: Vec<(String, String, String)>) -> Vec<String> {
    let names: Vec<[String; 2]> = routines
        .iter()
        .map(|(schema, name, _)| [format!("{schema}.{name}"), name.clone()])
        .collect();
    let needs: Vec<Vec<usize>> = routines
        .iter()
        .enumerate()
        .map(|(ix, (_, _, statement))| {
            (0..routines.len())
                .filter(|&other| {
                    other != ix && names[other].iter().any(|name| names_word(statement, name))
                })
                .collect()
        })
        .collect();
    let mut done = vec![false; routines.len()];
    let mut order = Vec::with_capacity(routines.len());
    loop {
        let next = (0..routines.len())
            .find(|&ix| !done[ix] && needs[ix].iter().all(|&other| done[other]))
            // Round in a circle: the first left, as listed.
            .or_else(|| (0..routines.len()).find(|&ix| !done[ix]));
        let Some(ix) = next else {
            break;
        };
        done[ix] = true;
        order.push(ix);
    }
    let mut statements: Vec<Option<String>> =
        routines.into_iter().map(|(_, _, s)| Some(s)).collect();
    order
        .into_iter()
        .filter_map(|ix| statements.get_mut(ix).and_then(Option::take))
        .collect()
}

fn names_word(text: &str, name: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(name).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + name.len()..].chars().next();
        !before.is_some_and(|c| word(c) || c == '.') && !after.is_some_and(word)
    })
}

/// The query for the database's own name, which its views use.
pub const DATABASE_SQL: &str = "SELECT current_database()";

/// The queries for the schemas and types, written before the tables.
pub const SCHEMAS_SQL: [&str; 2] = ["SHOW CREATE ALL SCHEMAS", "SHOW CREATE ALL TYPES"];

/// A `CREATE SCHEMA` that leaves one already there (`public` always is).
#[must_use]
pub fn schema_statement(statement: &str) -> String {
    let statement = statement.trim();
    match statement.strip_prefix("CREATE SCHEMA ") {
        Some(rest) if !rest.starts_with("IF NOT EXISTS") => {
            terminated(&format!("CREATE SCHEMA IF NOT EXISTS {rest}"))
        }
        _ => terminated(statement),
    }
}

/// `statement` with names in `database` no longer naming it, so it restores into any.
#[must_use]
pub fn without_database(statement: &str, database: &str) -> String {
    let mut out = String::with_capacity(statement.len());
    let mut rest = statement;
    let named = [format!("{database}."), format!("\"{database}\".")];
    while !rest.is_empty() {
        let at_word = out
            .chars()
            .last()
            .is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == '"' || c == '.'));
        let skip = named
            .iter()
            .find(|prefix| at_word && rest.starts_with(prefix.as_str()));
        if let Some(prefix) = skip {
            rest = &rest[prefix.len()..];
            continue;
        }
        let Some(c) = rest.chars().next() else {
            break;
        };
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// The query for the snapshot every page is read at.
pub const SNAPSHOT_SQL: &str = "SELECT cluster_logical_timestamp()::STRING";

/// The query for the database's sequences: schema, name and lowest value.
pub const SEQUENCES_SQL: &str = "SELECT sequence_schema, sequence_name, minimum_value::STRING \
     FROM information_schema.sequences ORDER BY 1, 2";

/// How a table's columns are made, by the server or by what is inserted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Generated {
    /// Computed from other columns: never inserted.
    pub computed: Vec<String>,
    /// Identity columns, and whether they refuse a value given (`ALWAYS`).
    pub identity: Vec<(String, bool)>,
}

impl Generated {
    /// The query for `table`'s computed and identity columns, read by [`Self::from_rows`].
    #[must_use]
    pub fn sql(dialect: Dialect, namespace: &str, table: &str) -> String {
        format!(
            "SELECT column_name, is_generated, identity_generation \
             FROM information_schema.columns \
             WHERE table_schema = {} AND table_name = {} \
             AND (is_generated = 'ALWAYS' OR is_identity = 'YES')",
            dialect.string_literal(namespace),
            dialect.string_literal(table)
        )
    }

    /// The columns [`Self::sql`]'s rows name.
    #[must_use]
    pub fn from_rows(rows: &[Vec<Value>]) -> Self {
        let mut generated = Self::default();
        for row in rows {
            let name = text(row, 0).to_owned();
            if name.is_empty() {
                continue;
            }
            if text(row, 1) == "ALWAYS" {
                generated.computed.push(name);
            } else {
                generated.identity.push((name, text(row, 2) == "ALWAYS"));
            }
        }
        generated
    }

    /// `table` without its computed columns: what is read and inserted.
    #[must_use]
    pub fn inserted(&self, table: &TableDef) -> TableDef {
        TableDef {
            columns: table
                .columns
                .iter()
                .filter(|c| !self.computed.contains(&c.name))
                .cloned()
                .collect(),
            ..table.clone()
        }
    }

    /// The statements that open the `ALWAYS` identity columns to inserted values, or close them again.
    #[must_use]
    pub fn identity_sql(
        &self,
        dialect: Dialect,
        namespace: &str,
        table: &str,
        open: bool,
    ) -> Vec<String> {
        let to = if open { "BY DEFAULT" } else { "ALWAYS" };
        self.identity
            .iter()
            .filter(|(_, always)| *always)
            .map(|(column, _)| {
                format!(
                    "ALTER TABLE {} ALTER COLUMN {} SET GENERATED {to};",
                    dialect.qualified(Some(namespace), table),
                    dialect.quote(column)
                )
            })
            .collect()
    }
}

/// The query for the sequence identity column `column` of `table` uses.
#[must_use]
pub fn identity_sequence_sql(
    dialect: Dialect,
    namespace: &str,
    table: &str,
    column: &str,
) -> String {
    format!(
        "SELECT pg_get_serial_sequence({}, {})",
        dialect.string_literal(&dialect.qualified(Some(namespace), table)),
        dialect.string_literal(column)
    )
}

/// The query for a sequence's last value (`schema.name`, as listed).
#[must_use]
pub fn last_value_sql(dialect: Dialect, namespace: &str, sequence: &str) -> String {
    format!(
        "SELECT last_value::STRING FROM {}",
        dialect.qualified(Some(namespace), sequence)
    )
}

/**
 * The statement setting `sequence` back to `last_value`, when it was used:
 * one never used reads below its lowest value, and is left to start afresh.
 */
#[must_use]
pub fn restart_sql(sequence: &str, last_value: &str, minimum: &str) -> Option<String> {
    let (last, min) = (
        last_value.parse::<i128>().ok()?,
        minimum.parse::<i128>().ok()?,
    );
    (last >= min).then(|| format!("SELECT setval({sequence}, {last}, true);"))
}

/// Rows read, and written as one `INSERT`, at a time.
pub const PAGE_ROWS: usize = 500;

/**
 * The schema's statements split into those before the rows (`CREATE`) and
 * those after (`ALTER TABLE`: foreign keys). The sequences in `made` are
 * left out: their identity columns make them again.
 */
#[must_use]
pub fn split_schema(statements: Vec<String>, made: &[String]) -> (Vec<String>, Vec<String>) {
    let mut before = Vec::new();
    let mut after = Vec::new();
    let mut comments: Vec<String> = Vec::new();
    for statement in statements {
        let text = statement.trim();
        if text.starts_with("--") {
            comments.push(text.to_owned());
            continue;
        }
        let creates_made = made.iter().any(|name| {
            text.strip_prefix("CREATE SEQUENCE ")
                .and_then(|rest| rest.strip_prefix(name.as_str()))
                .is_some_and(|rest| rest.starts_with([' ', ';']) || rest.is_empty())
        });
        if creates_made {
            continue;
        }
        let side = if text.to_ascii_uppercase().starts_with("ALTER TABLE") {
            &mut after
        } else {
            &mut before
        };
        side.append(&mut comments);
        side.push(terminated(text));
    }
    after.append(&mut comments);
    (before, after)
}

/**
 * The query for page `offset` of `table`'s rows as text, read at snapshot
 * `as_of` so pages neither overlap nor skip; `None` for a table without columns.
 */
#[must_use]
pub fn page_sql(
    dialect: Dialect,
    namespace: Option<&str>,
    table: &TableDef,
    as_of: &str,
    offset: usize,
) -> Option<String> {
    if table.columns.is_empty() {
        return None;
    }
    let columns: Vec<String> = table
        .columns
        .iter()
        .map(|c| format!("{}::TEXT", dialect.quote(&c.name)))
        .collect();
    let keys: Vec<String> = table
        .columns
        .iter()
        .filter(|c| c.primary_key)
        .map(|c| dialect.quote(&c.name))
        .collect();
    let order = if keys.is_empty() {
        (1..=columns.len()).map(|n| n.to_string()).collect()
    } else {
        keys
    };
    Some(format!(
        "SELECT {} FROM {} AS OF SYSTEM TIME {} ORDER BY {} LIMIT {PAGE_ROWS} OFFSET {offset}",
        columns.join(", "),
        dialect.qualified(namespace, &table.name),
        dialect.string_literal(as_of),
        order.join(", ")
    ))
}

/// One `INSERT` of `rows` (read by [`page_sql`]) into `table`; `None` for no rows.
#[must_use]
pub fn insert_sql(
    dialect: Dialect,
    namespace: Option<&str>,
    table: &TableDef,
    rows: &[Vec<Value>],
) -> Option<String> {
    if rows.is_empty() {
        return None;
    }
    let columns: Vec<String> = table
        .columns
        .iter()
        .map(|c| dialect.quote(&c.name))
        .collect();
    let values: Vec<String> = rows
        .iter()
        .map(|row| {
            let cells: Vec<String> = row.iter().map(|value| literal(dialect, value)).collect();
            format!("({})", cells.join(", "))
        })
        .collect();
    Some(format!(
        "INSERT INTO {} ({}) VALUES\n{};",
        dialect.qualified(namespace, &table.name),
        columns.join(", "),
        values.join(",\n")
    ))
}

fn literal(dialect: Dialect, value: &Value) -> String {
    match value.export_text() {
        None => "NULL".to_owned(),
        Some(text) => dialect.string_literal(&text),
    }
}

fn terminated(statement: &str) -> String {
    let statement = statement.trim_end_matches(';').trim_end();
    format!("{statement};")
}
