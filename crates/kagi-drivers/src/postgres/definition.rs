/*!
 * The `CREATE` statement of a view, function, procedure, sequence or role, as the
 * sidebar opens it. A sequence's and a role's are put together from their
 * settings: PostgreSQL has no function for those.
 */

use kagi_core::{DbObject, Error, Result, Routine, quote_identifier};
use postgres::Client;

use super::query_error;

/// The definition of `object`.
pub fn read(client: &mut Client, object: &DbObject) -> Result<String> {
    match object {
        DbObject::Routine { namespace, routine } => read_routine(client, namespace, routine),
        DbObject::Sequence { namespace, name } => read_sequence(client, namespace, name),
        DbObject::Role(name) => read_role(client, name),
        DbObject::View { namespace, name } => read_view(client, namespace, name),
    }
}

/// The definition of `object` on `CrateDB`.
pub fn read_crate(client: &mut Client, object: &DbObject) -> Result<String> {
    match object {
        DbObject::View { namespace, name } => {
            let body: String = client
                .query_opt(
                    "SELECT view_definition FROM information_schema.views \
                     WHERE table_schema = $1 AND table_name = $2",
                    &[namespace, name],
                )
                .map_err(query_error)?
                .ok_or_else(|| Error::gone(name))?
                .get(0);
            Ok(view_statement(
                "CREATE OR REPLACE VIEW",
                namespace,
                name,
                &body,
            ))
        }
        DbObject::Role(name) => {
            let user = client
                .query_opt("SELECT 1 FROM sys.users WHERE name = $1", &[name])
                .map_err(query_error)?
                .is_some();
            let kind = if user { "USER" } else { "ROLE" };
            Ok(format!("CREATE {kind} {}", quote_identifier(name)))
        }
        DbObject::Routine { routine, .. } => Err(Error::gone(&routine.name)),
        DbObject::Sequence { name, .. } => Err(Error::gone(name)),
    }
}

/// A materialized view's `CREATE MATERIALIZED VIEW` has no `OR REPLACE`.
fn read_view(client: &mut Client, namespace: &str, name: &str) -> Result<String> {
    let row = client
        .query_opt(
            "SELECT pg_get_viewdef(c.oid, true), c.relkind = 'm' FROM pg_class c \
             JOIN pg_namespace n ON n.oid = c.relnamespace \
             WHERE n.nspname = $1 AND c.relname = $2 AND c.relkind IN ('v', 'm')",
            &[&namespace, &name],
        )
        .map_err(query_error)?
        .ok_or_else(|| Error::gone(name))?;
    let (body, materialized): (String, bool) = (row.get(0), row.get(1));
    let kind = if materialized {
        "CREATE MATERIALIZED VIEW"
    } else {
        "CREATE OR REPLACE VIEW"
    };
    Ok(view_statement(kind, namespace, name, &body))
}

fn view_statement(create: &str, namespace: &str, name: &str, body: &str) -> String {
    format!(
        "{create} {}.{} AS\n{}",
        quote_identifier(namespace),
        quote_identifier(name),
        body.trim_end()
    )
}

fn read_routine(client: &mut Client, namespace: &str, routine: &Routine) -> Result<String> {
    /*
     * The identity arguments pick the overload; they carry names, which
     * a `regprocedure` cast would not accept.
     */
    let row = client
        .query_opt(
            "SELECT pg_get_functiondef(p.oid) FROM pg_proc p \
             JOIN pg_namespace n ON n.oid = p.pronamespace \
             WHERE n.nspname = $1 AND p.proname = $2 \
               AND pg_get_function_identity_arguments(p.oid) = $3",
            &[&namespace, &routine.name, &routine.arguments],
        )
        .map_err(query_error)?
        .ok_or_else(|| Error::gone(&routine.name))?;
    let definition: String = row.get(0);
    if definition.trim_start().starts_with("CREATE") {
        return Ok(definition);
    }
    /*
     * CockroachDB writes a procedure's body alone there; its own `SHOW
     * CREATE` lists every overload, the arguments telling which is this.
     */
    let rows = client
        .query(
            &format!(
                "SHOW CREATE PROCEDURE {}.{}",
                quote_identifier(namespace),
                quote_identifier(&routine.name)
            ),
            &[],
        )
        .map_err(query_error)?;
    let statements: Vec<String> = rows.iter().filter_map(|row| row.try_get(1).ok()).collect();
    let arguments = format!("({})", routine.arguments);
    statements
        .iter()
        .find(|s| s.contains(&arguments))
        .or(statements.first())
        .cloned()
        .ok_or_else(|| Error::gone(&routine.name))
}

fn read_sequence(client: &mut Client, namespace: &str, name: &str) -> Result<String> {
    let row = client
        .query_opt(
            "SELECT data_type::text, increment_by, min_value, max_value, start_value, \
                    cache_size, cycle, last_value \
             FROM pg_sequences WHERE schemaname = $1 AND sequencename = $2",
            &[&namespace, &name],
        )
        .map_err(query_error)?
        .ok_or_else(|| Error::gone(name))?;
    Ok(sequence_sql(
        namespace,
        name,
        &SequenceSettings {
            data_type: row.get(0),
            increment: row.get(1),
            min: row.get(2),
            max: row.get(3),
            start: row.get(4),
            cache: row.get(5),
            cycle: row.get(6),
            last: row.get(7),
        },
    ))
}

fn read_role(client: &mut Client, name: &str) -> Result<String> {
    let row = client
        .query_opt(
            "SELECT rolcanlogin, rolsuper, rolinherit, rolcreatedb, rolcreaterole, \
                    rolreplication, rolbypassrls, rolconnlimit, rolvaliduntil::text \
             FROM pg_roles WHERE rolname = $1",
            &[&name],
        )
        .map_err(query_error)?
        .ok_or_else(|| Error::gone(name))?;
    let member_of: Vec<String> = client
        .query(
            "SELECT g.rolname FROM pg_auth_members m \
             JOIN pg_roles g ON g.oid = m.roleid \
             JOIN pg_roles r ON r.oid = m.member \
             WHERE r.rolname = $1 ORDER BY 1",
            &[&name],
        )
        .map_err(query_error)?
        .iter()
        .map(|row| row.get(0))
        .collect();
    Ok(role_sql(
        name,
        &RoleSettings {
            flags: [
                ("LOGIN", row.get(0)),
                ("SUPERUSER", row.get(1)),
                ("INHERIT", row.get(2)),
                ("CREATEDB", row.get(3)),
                ("CREATEROLE", row.get(4)),
                ("REPLICATION", row.get(5)),
                ("BYPASSRLS", row.get(6)),
            ],
            connection_limit: row.get(7),
            valid_until: row.get(8),
            member_of,
        },
    ))
}

struct SequenceSettings {
    data_type: String,
    increment: i64,
    min: i64,
    max: i64,
    start: i64,
    cache: i64,
    cycle: bool,
    /// `None` until the sequence is first used.
    last: Option<i64>,
}

fn sequence_sql(namespace: &str, name: &str, s: &SequenceSettings) -> String {
    let last = s
        .last
        .map_or_else(|| "not used yet".to_owned(), |last| last.to_string());
    format!(
        "-- Last value: {last}\nCREATE SEQUENCE {}.{}\n    AS {}\n    INCREMENT BY {}\n    \
         MINVALUE {}\n    MAXVALUE {}\n    START WITH {}\n    CACHE {}\n    {}CYCLE;\n",
        quote_identifier(namespace),
        quote_identifier(name),
        s.data_type,
        s.increment,
        s.min,
        s.max,
        s.start,
        s.cache,
        if s.cycle { "" } else { "NO " },
    )
}

struct RoleSettings {
    flags: [(&'static str, bool); 7],
    /// `-1` for no limit.
    connection_limit: i32,
    valid_until: Option<String>,
    member_of: Vec<String>,
}

fn role_sql(name: &str, s: &RoleSettings) -> String {
    let role = quote_identifier(name);
    let mut lines = vec![format!("CREATE ROLE {role} WITH")];
    lines.extend(
        s.flags
            .iter()
            .map(|(keyword, on)| format!("    {}{keyword}", if *on { "" } else { "NO" })),
    );
    lines.push(format!("    CONNECTION LIMIT {}", s.connection_limit));
    if let Some(until) = &s.valid_until {
        lines.push(format!("    VALID UNTIL '{}'", until.replace('\'', "''")));
    }
    let grants = s
        .member_of
        .iter()
        .map(|group| format!("GRANT {} TO {role};\n", quote_identifier(group)));
    std::iter::once(lines.join("\n") + ";\n")
        .chain(grants)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sequence_reads_as_create_sequence() {
        let settings = SequenceSettings {
            data_type: "bigint".into(),
            increment: 1,
            min: 1,
            max: i64::MAX,
            start: 1,
            cache: 1,
            cycle: false,
            last: None,
        };
        let sql = sequence_sql("public", "us\"ers_id_seq", &settings);
        assert!(sql.starts_with("-- Last value: not used yet\n"), "{sql}");
        assert!(sql.contains("CREATE SEQUENCE \"public\".\"us\"\"ers_id_seq\""));
        assert!(sql.contains(&format!("MAXVALUE {}", i64::MAX)));
        assert!(sql.trim_end().ends_with("NO CYCLE;"));

        let used = SequenceSettings {
            cycle: true,
            last: Some(42),
            ..settings
        };
        let sql = sequence_sql("public", "s", &used);
        assert!(sql.starts_with("-- Last value: 42\n"));
        assert!(sql.trim_end().ends_with("    CYCLE;"));
    }

    #[test]
    fn a_role_reads_as_create_role_with_its_grants() {
        let settings = RoleSettings {
            flags: [
                ("LOGIN", true),
                ("SUPERUSER", false),
                ("INHERIT", true),
                ("CREATEDB", false),
                ("CREATEROLE", false),
                ("REPLICATION", false),
                ("BYPASSRLS", false),
            ],
            connection_limit: -1,
            valid_until: Some("2030-01-01 00:00:00+00".into()),
            member_of: vec!["readers".into()],
        };
        let sql = role_sql("app", &settings);
        assert!(sql.starts_with("CREATE ROLE \"app\" WITH\n    LOGIN\n    NOSUPERUSER"));
        assert!(sql.contains("CONNECTION LIMIT -1\n    VALID UNTIL '2030-01-01 00:00:00+00';"));
        assert!(sql.ends_with("GRANT \"readers\" TO \"app\";\n"));
    }
}
