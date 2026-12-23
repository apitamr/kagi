//! Users and roles changed from the sidebar, each as the engine's statement; a password goes into the one run, never the one shown.

use crate::Dialect;

const HIDDEN: &str = "'\u{2022}\u{2022}\u{2022}'";

/// A statement to run, and the same with its password hidden, to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleStatement {
    /// What runs.
    pub run: String,
    /// What the review shows: no password in it.
    pub shown: String,
}

impl RoleStatement {
    fn plain(sql: String) -> Self {
        Self {
            shown: sql.clone(),
            run: sql,
        }
    }
}

/// A role (MySQL: a user) to create.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewRole {
    /// Its name; MySQL's may name the host it logs in from (`app@10.%`).
    pub name: String,
    /// Its password; empty for none.
    pub password: String,
    /// Whether it may log in (PostgreSQL: a user, not a group).
    pub can_login: bool,
}

/// What a privilege is granted on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GrantTarget {
    /// A database (MySQL: everything in it).
    Database(String),
    /// A schema itself (PostgreSQL), not its tables.
    Schema(String),
    /// Every table of a schema (MySQL: of a database).
    AllTables(String),
    /// One table.
    Table {
        /// Its namespace.
        namespace: String,
        /// Its name.
        name: String,
    },
}

impl GrantTarget {
    /// The privileges `dialect` takes on this kind of target, in the form's order.
    #[must_use]
    pub fn privileges(&self, dialect: Dialect) -> &'static [&'static str] {
        match (self, dialect) {
            (Self::Database(_), Dialect::Postgres) => &["CONNECT", "CREATE", "TEMPORARY"],
            (Self::Schema(_), Dialect::Postgres) => &["USAGE", "CREATE"],
            (Self::AllTables(_) | Self::Table { .. }, Dialect::Postgres) => &[
                "SELECT",
                "INSERT",
                "UPDATE",
                "DELETE",
                "TRUNCATE",
                "REFERENCES",
                "TRIGGER",
            ],
            (Self::Table { .. }, _) => &[
                "SELECT", "INSERT", "UPDATE", "DELETE", "CREATE", "DROP", "ALTER", "INDEX",
            ],
            // MySQL: a database's privileges are its tables', and more.
            _ => &[
                "SELECT",
                "INSERT",
                "UPDATE",
                "DELETE",
                "CREATE",
                "DROP",
                "ALTER",
                "INDEX",
                "EXECUTE",
                "CREATE VIEW",
                "SHOW VIEW",
            ],
        }
    }

    fn on(&self, dialect: Dialect) -> String {
        let q = |name: &str| dialect.quote(name);
        match (self, dialect) {
            (Self::Database(db), Dialect::Postgres) => format!("DATABASE {}", q(db)),
            (Self::Schema(ns), Dialect::Postgres) => format!("SCHEMA {}", q(ns)),
            (Self::AllTables(ns), Dialect::Postgres) => format!("ALL TABLES IN SCHEMA {}", q(ns)),
            (Self::Table { namespace, name }, Dialect::Postgres) => {
                format!("TABLE {}", dialect.qualified(Some(namespace), name))
            }
            (Self::Table { namespace, name }, _) => dialect.qualified(Some(namespace), name),
            (Self::Database(db) | Self::Schema(db) | Self::AllTables(db), _) => {
                format!("{}.*", q(db))
            }
        }
    }
}

/// A grant or revoke: privileges on a target, or membership of a role.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Grant {
    /// Privileges on a target.
    Privileges {
        /// Which, as the engine names them; none means all of them.
        privileges: Vec<String>,
        /// On what.
        on: GrantTarget,
    },
    /// Membership of another role (PostgreSQL), so this one has its privileges.
    Member(String),
}

/**
 * The statement creating `role`.
 *
 * # Errors
 * No name, or MySQL without a password for a user that logs in.
 */
pub fn create_role(dialect: Dialect, role: &NewRole) -> Result<RoleStatement, String> {
    let name = role.name.trim();
    if name.is_empty() {
        return Err("A role needs a name.".into());
    }
    if dialect == Dialect::Mysql {
        if role.password.is_empty() {
            return Err("Give the user a password: without one it logs in with none.".into());
        }
        /*
         * How the server reads a backslash depends on its SQL mode, so the
         * password stored could differ from the one typed.
         */
        if role.password.contains(['\\', '\'']) {
            return Err("Leave backslashes and quotes out of a MySQL password.".into());
        }
        // MySQL hides the password in its logs and process list itself.
        let head = format!("CREATE USER {} IDENTIFIED BY ", grantee(dialect, name));
        return Ok(RoleStatement {
            run: format!("{head}{}", dialect.string_literal(&role.password)),
            shown: format!("{head}{HIDDEN}"),
        });
    }
    let login = if role.can_login { "LOGIN" } else { "NOLOGIN" };
    let head = format!("CREATE ROLE {} WITH {login}", dialect.quote(name));
    if role.password.is_empty() {
        return Ok(RoleStatement::plain(head));
    }
    /*
     * Sent as a SCRAM-SHA-256 verifier: the password itself never reaches
     * the server, its activity list or its logs.
     */
    let verifier = postgres_protocol::password::scram_sha_256(role.password.as_bytes());
    Ok(RoleStatement {
        run: format!("{head} PASSWORD {}", dialect.string_literal(&verifier)),
        shown: format!("{head} PASSWORD {HIDDEN}"),
    })
}

/// The statement dropping role `name`.
#[must_use]
pub fn drop_role(dialect: Dialect, name: &str) -> RoleStatement {
    let kind = match dialect {
        Dialect::Mysql => "USER",
        _ => "ROLE",
    };
    RoleStatement::plain(format!("DROP {kind} {}", grantee(dialect, name)))
}

/// Whether a grant statement gives or takes away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrantAction {
    /// `GRANT … TO`.
    Grant,
    /// `REVOKE … FROM`.
    Revoke,
}

/// What a role is called: MySQL's are users.
#[must_use]
pub fn role_noun(dialect: Dialect) -> &'static str {
    match dialect {
        Dialect::Mysql => "user",
        _ => "role",
    }
}

/**
 * The statement granting (or revoking) `grant` to role `name`.
 *
 * # Errors
 * A privilege the target doesn't take, a member grant on MySQL, or a target without a name.
 */
pub fn grant_role(
    dialect: Dialect,
    name: &str,
    grant: &Grant,
    action: GrantAction,
) -> Result<RoleStatement, String> {
    let grantee = grantee(dialect, name);
    let (verb, to) = match action {
        GrantAction::Grant => ("GRANT", "TO"),
        GrantAction::Revoke => ("REVOKE", "FROM"),
    };
    let what = match grant {
        Grant::Member(group) if dialect == Dialect::Mysql => {
            return Err(format!(
                "MySQL's users here aren't roles to be a member of (\u{201c}{group}\u{201d})."
            ));
        }
        Grant::Member(group) if group.trim().is_empty() => {
            return Err("Name the role to be a member of.".into());
        }
        Grant::Member(group) => dialect.quote(group.trim()),
        Grant::Privileges { privileges, on } => {
            let named = match on {
                GrantTarget::Database(n) | GrantTarget::Schema(n) | GrantTarget::AllTables(n) => n,
                GrantTarget::Table { name, .. } => name,
            };
            if named.trim().is_empty() {
                return Err("Name what the privileges are on.".into());
            }
            let allowed = on.privileges(dialect);
            if let Some(bad) = privileges.iter().find(|p| !allowed.contains(&p.as_str())) {
                return Err(format!("\u{201c}{bad}\u{201d} isn't a privilege on that."));
            }
            let list = if privileges.is_empty() {
                "ALL PRIVILEGES".to_owned()
            } else {
                privileges.join(", ")
            };
            format!("{list} ON {}", on.on(dialect))
        }
    };
    Ok(RoleStatement::plain(format!(
        "{verb} {what} {to} {grantee}"
    )))
}

fn grantee(dialect: Dialect, name: &str) -> String {
    if dialect == Dialect::Mysql {
        mysql_account(name)
    } else {
        dialect.quote(name)
    }
}

/// MySQL's account `'user'@'host'` from a role's name `user@host` (any host without one).
#[must_use]
pub fn mysql_account(name: &str) -> String {
    let (user, host) = name.rsplit_once('@').unwrap_or((name, "%"));
    format!(
        "{}@{}",
        Dialect::Mysql.string_literal(user),
        Dialect::Mysql.string_literal(host)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn role(name: &str, password: &str, can_login: bool) -> NewRole {
        NewRole {
            name: name.into(),
            password: password.into(),
            can_login,
        }
    }

    #[test]
    fn a_password_runs_but_never_shows() {
        let made = create_role(Dialect::Postgres, &role("app", "s3cr'et", true)).unwrap();
        assert!(
            made.run
                .starts_with(r#"CREATE ROLE "app" WITH LOGIN PASSWORD 'SCRAM-SHA-256$4096:"#),
            "a verifier, not the password: {}",
            made.run
        );
        assert!(!made.run.contains("s3cr"));
        assert_eq!(
            made.shown,
            "CREATE ROLE \"app\" WITH LOGIN PASSWORD '\u{2022}\u{2022}\u{2022}'"
        );
        assert!(!made.shown.contains("s3cr"));
        let group = create_role(Dialect::Postgres, &role("readers", "", false)).unwrap();
        assert_eq!(group.run, r#"CREATE ROLE "readers" WITH NOLOGIN"#);
        assert_eq!(group.run, group.shown);
        let mysql = create_role(Dialect::Mysql, &role("app@10.%", "pw", true)).unwrap();
        assert_eq!(mysql.run, "CREATE USER 'app'@'10.%' IDENTIFIED BY 'pw'");
        assert!(!mysql.shown.contains("pw"));
        assert!(create_role(Dialect::Mysql, &role("app", "p\\w", true)).is_err());
    }

    #[test]
    fn a_role_needs_a_name_and_a_mysql_user_a_password() {
        assert!(create_role(Dialect::Postgres, &role(" ", "", true)).is_err());
        assert!(create_role(Dialect::Mysql, &role("app", "", true)).is_err());
    }

    #[test]
    fn roles_drop_by_name_or_account() {
        assert_eq!(
            drop_role(Dialect::Postgres, "old").run,
            r#"DROP ROLE "old""#
        );
        assert_eq!(drop_role(Dialect::Mysql, "app").run, "DROP USER 'app'@'%'");
        assert_eq!(
            drop_role(Dialect::Mysql, "app@localhost").run,
            "DROP USER 'app'@'localhost'"
        );
    }

    #[test]
    fn privileges_grant_and_revoke_on_each_kind_of_target() {
        let on = |on: GrantTarget, privileges: &[&str]| Grant::Privileges {
            privileges: privileges.iter().map(|p| (*p).to_owned()).collect(),
            on,
        };
        let table = GrantTarget::Table {
            namespace: "app".into(),
            name: "orders".into(),
        };
        assert_eq!(
            grant_role(
                Dialect::Postgres,
                "bob",
                &on(table.clone(), &["SELECT", "UPDATE"]),
                GrantAction::Grant
            )
            .unwrap()
            .run,
            r#"GRANT SELECT, UPDATE ON TABLE "app"."orders" TO "bob""#
        );
        assert_eq!(
            grant_role(
                Dialect::Postgres,
                "bob",
                &on(GrantTarget::AllTables("app".into()), &[]),
                GrantAction::Revoke
            )
            .unwrap()
            .run,
            r#"REVOKE ALL PRIVILEGES ON ALL TABLES IN SCHEMA "app" FROM "bob""#
        );
        assert_eq!(
            grant_role(
                Dialect::Postgres,
                "bob",
                &on(GrantTarget::Schema("app".into()), &["USAGE"]),
                GrantAction::Grant
            )
            .unwrap()
            .run,
            r#"GRANT USAGE ON SCHEMA "app" TO "bob""#
        );
        assert_eq!(
            grant_role(
                Dialect::Mysql,
                "bob@%",
                &on(table, &["SELECT"]),
                GrantAction::Grant
            )
            .unwrap()
            .run,
            "GRANT SELECT ON `app`.`orders` TO 'bob'@'%'"
        );
        assert_eq!(
            grant_role(
                Dialect::Mysql,
                "bob",
                &on(GrantTarget::Database("shop".into()), &[]),
                GrantAction::Revoke
            )
            .unwrap()
            .run,
            "REVOKE ALL PRIVILEGES ON `shop`.* FROM 'bob'@'%'"
        );
    }

    #[test]
    fn membership_and_mistakes() {
        assert_eq!(
            grant_role(
                Dialect::Postgres,
                "bob",
                &Grant::Member("readers".into()),
                GrantAction::Grant
            )
            .unwrap()
            .run,
            r#"GRANT "readers" TO "bob""#
        );
        assert!(
            grant_role(
                Dialect::Mysql,
                "bob",
                &Grant::Member("x".into()),
                GrantAction::Grant
            )
            .is_err()
        );
        let bad = Grant::Privileges {
            privileges: vec!["CONNECT".into()],
            on: GrantTarget::Schema("app".into()),
        };
        assert!(grant_role(Dialect::Postgres, "bob", &bad, GrantAction::Grant).is_err());
        let unnamed = Grant::Privileges {
            privileges: vec![],
            on: GrantTarget::Database(" ".into()),
        };
        assert!(grant_role(Dialect::Postgres, "bob", &unnamed, GrantAction::Grant).is_err());
    }
}
