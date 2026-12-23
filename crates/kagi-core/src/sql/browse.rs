//! Browsing a table a page at a time: the filter bar's filters and the SQL for a page and the row count.

use std::fmt::Write as _;

use crate::data::query::grouped;
use crate::{Area, ColumnDef, TableDef, declared_srid, quote_identifier};

/// How a SQL engine spells what browsing needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    /// `?` parameters, `LIKE` (ignores case for ASCII only).
    Sqlite,
    /// `$n` parameters cast to the column's type, `ILIKE`.
    Postgres,
    /// DuckDB: PostgreSQL's spellings (`$n` parameters with casts, `ILIKE`).
    Duckdb,
    /// MySQL and MariaDB: backtick identifiers, `?` parameters, `LIKE` on lowercased text.
    Mysql,
    /// SQL Server: `[bracket]` identifiers, `@Pn` parameters, `N'…'` strings, `OFFSET … FETCH` paging.
    Sqlserver,
    /// ClickHouse: backtick identifiers, `{pN:String}` parameters, `ILIKE`, backslash escapes in strings.
    Clickhouse,
    /// Trino and Presto: `?` parameters the driver writes in as literals, `OFFSET … FETCH FIRST` paging.
    Trino,
}

impl Dialect {
    /// The SQL dialect `engine` speaks; `None` for engines without SQL.
    #[must_use]
    pub fn of(engine: crate::Engine) -> Option<Self> {
        match engine {
            crate::Engine::Sqlite | crate::Engine::Turso => Some(Self::Sqlite),
            crate::Engine::Postgres => Some(Self::Postgres),
            crate::Engine::Mysql | crate::Engine::Mariadb => Some(Self::Mysql),
            crate::Engine::Duckdb => Some(Self::Duckdb),
            crate::Engine::Clickhouse => Some(Self::Clickhouse),
            crate::Engine::Trino => Some(Self::Trino),
            crate::Engine::Sqlserver => Some(Self::Sqlserver),
            crate::Engine::Redis
            | crate::Engine::Mongo
            | crate::Engine::S3
            | crate::Engine::Mqtt
            | crate::Engine::Nats
            | crate::Engine::Rabbitmq
            | crate::Engine::Kafka
            | crate::Engine::Elastic => None,
        }
    }

    /// `name` as an identifier: `"name"`, or `` `name` `` for MySQL, whose double quotes make strings.
    #[must_use]
    pub fn quote(self, name: &str) -> String {
        match self {
            Self::Sqlite | Self::Postgres | Self::Duckdb | Self::Trino => quote_identifier(name),
            Self::Mysql => format!("`{}`", name.replace('`', "``")),
            Self::Sqlserver => format!("[{}]", name.replace(']', "]]")),
            Self::Clickhouse => format!("`{}`", name.replace('\\', "\\\\").replace('`', "\\`")),
        }
    }

    /// `text` as a string literal: `'it''s'`, backslashes doubled where they escape (MySQL).
    #[must_use]
    pub fn string_literal(self, text: &str) -> String {
        let text = if matches!(self, Self::Mysql | Self::Clickhouse) {
            text.replace('\\', "\\\\")
        } else {
            text.to_owned()
        };
        // `N`: SQL Server's literals are Unicode only so marked.
        let prefix = if self == Self::Sqlserver { "N" } else { "" };
        format!("{prefix}'{}'", text.replace('\'', "''"))
    }

    /// `namespace.table`, quoted, or the table alone without a namespace.
    #[must_use]
    pub fn qualified(self, namespace: Option<&str>, table: &str) -> String {
        match namespace {
            Some(ns) => format!("{}.{}", self.quote(ns), self.quote(table)),
            None => self.quote(table),
        }
    }

    /// Where parameter `n`, counted from 1, goes in a statement.
    fn placeholder(self, n: usize) -> String {
        match self {
            Self::Sqlite | Self::Mysql | Self::Trino => "?".into(),
            Self::Postgres | Self::Duckdb => format!("${n}"),
            Self::Clickhouse => format!("{{p{n}:String}}"),
            Self::Sqlserver => format!("@P{n}"),
        }
    }

    /// `value`, a placeholder or a literal, is text, so it is cast to `data_type`.
    fn typed(self, value: &str, data_type: &str) -> String {
        match self {
            // SQLite converts text to the column's affinity when comparing, MySQL to the other side's type.
            Self::Sqlite | Self::Mysql => value.to_owned(),
            Self::Postgres | Self::Duckdb => format!("CAST({value}::text AS {data_type})"),
            Self::Clickhouse | Self::Sqlserver | Self::Trino => {
                format!("CAST({value} AS {data_type})")
            }
        }
    }

    /// Whether shapes are found by the area they touch here: PostGIS's `&&`.
    #[must_use]
    pub fn finds_by_area(self) -> bool {
        self == Self::Postgres
    }

    /// A PostGIS shape's EWKT rather than the hex its text cast gives (DuckDB's spatial types are its own).
    fn text_of(self, column: &str, data_type: &str) -> String {
        if self == Self::Postgres && crate::is_spatial(data_type) {
            format!("ST_AsEWKT({column})")
        } else {
            column.to_owned()
        }
    }

    fn like(self, column: &str, value: &str) -> String {
        match self {
            Self::Sqlite => format!("CAST({column} AS TEXT) LIKE {value} ESCAPE '\\'"),
            Self::Postgres | Self::Duckdb => {
                format!("CAST({column} AS text) ILIKE {value} ESCAPE '\\'")
            }
            /*
             * Backslash is MySQL's escape already, and `'\'` would not even
             * end a string there. Lowercased: a binary collation (TiDB's
             * default) would otherwise match case.
             */
            Self::Mysql => format!("LOWER(CAST({column} AS CHAR)) LIKE LOWER({value})"),
            Self::Clickhouse => format!("toString({column}) ILIKE {value}"),
            Self::Sqlserver => format!("CAST({column} AS nvarchar(max)) LIKE {value} ESCAPE '\\'"),
            Self::Trino => {
                format!("LOWER(CAST({column} AS varchar)) LIKE LOWER({value}) ESCAPE '\\'")
            }
        }
    }
}

/// Sort direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// Smallest first.
    Ascending,
    /// Largest first.
    Descending,
}

/// A comparison of a column with a value (`>= 10`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompareOp {
    /// `=`
    Eq,
    /// `!=` or `<>`
    Ne,
    /// `<`
    Lt,
    /// `<=`
    Le,
    /// `>`
    Gt,
    /// `>=`
    Ge,
}

impl CompareOp {
    fn sql(self) -> &'static str {
        match self {
            Self::Eq => "=",
            Self::Ne => "<>",
            Self::Lt => "<",
            Self::Le => "<=",
            Self::Gt => ">",
            Self::Ge => ">=",
        }
    }
}

/// What a condition of the filter bar asks of a column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Filter {
    /// The value's text contains this, ignoring case.
    Contains(String),
    /// The value's text doesn't contain this, ignoring case (NULL passes).
    NotContains(String),
    /// The value's text starts with this, ignoring case.
    StartsWith(String),
    /// The value's text ends with this, ignoring case.
    EndsWith(String),
    /// The value compares so with this (read as the column's type).
    Compare(CompareOp, String),
    /// The value lies between these two, both included.
    Between(String, String),
    /// The value is NULL.
    IsNull,
    /// The value is not NULL.
    NotNull,
    /// The value is true.
    IsTrue,
    /// The value is false.
    IsFalse,
    /// A shape whose bounding box touches this box, as [`crate::Area`] reads it (PostGIS only).
    InArea(String),
}

/// What a column holds as far as filtering cares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterClass {
    /// Text, and anything else compared as text.
    Text,
    /// Numbers.
    Number,
    /// Dates, times and intervals.
    Date,
    /// True or false.
    Boolean,
    /// PostGIS shapes: matched by their text, or by where they lie.
    Spatial,
}

/// The class of a column declared as `data_type`; text when unsure.
#[must_use]
pub fn filter_class(data_type: &str) -> FilterClass {
    let lower = data_type.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| lower.contains(word));
    // Before the words: `geometry(Point,4326)` has "int" in it.
    if crate::is_spatial(data_type) {
        FilterClass::Spatial
    } else if matches!(lower.as_str(), "long" | "unsigned_long" | "short" | "byte") {
        /*
         * Whole names, as MySQL's `longtext` and PostgreSQL's `bytea` hold
         * these words: Elasticsearch's and MongoDB's integers.
         */
        FilterClass::Number
    } else if has(&["bool"]) {
        FilterClass::Boolean
    } else if has(&["date", "time", "interval"]) {
        FilterClass::Date
    } else if has(&[
        "int", "serial", "numeric", "decimal", "real", "double", "float", "money", "year", "bit",
    ]) {
        FilterClass::Number
    } else {
        FilterClass::Text
    }
}

/// One page of a table, sorted and filtered by the database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowseRequest {
    /// The table's namespace; `None` for the connection's default.
    pub namespace: Option<String>,
    /// The table, for its name and its columns' types and keys.
    pub table: TableDef,
    /// Sort keys by column name, most significant first.
    pub sort: Vec<(String, Direction)>,
    /// Filters by column name, in groups: `a AND b OR c` is `[[a, b], [c]]`.
    pub filters: Vec<Vec<(String, Filter)>>,
    /// Rows skipped before the page.
    pub offset: usize,
    /// Rows in a page.
    pub limit: usize,
}

/// Keeps each value in `params` and writes its placeholder.
fn binding(dialect: Dialect, params: &mut Vec<String>) -> impl FnMut(String) -> String {
    move |value| {
        params.push(value);
        dialect.placeholder(params.len())
    }
}

impl BrowseRequest {
    /**
     * The page's query and its parameters: one row more than the page, so the caller sees whether
     * another follows, the primary key ending the sort so pages neither overlap nor skip rows.
     *
     * # Errors
     * A sort or filter naming a column the table doesn't have (the schema changed since it was read).
     */
    pub fn select_sql(&self, dialect: Dialect) -> Result<(String, Vec<String>), String> {
        let mut params = Vec::new();
        let limit = self.limit.saturating_add(1);
        let sql = self.page_sql(limit, " ", dialect, &mut binding(dialect, &mut params))?;
        Ok((sql, params))
    }

    /**
     * The page's query as the user would write it, a clause a line: its values written in, and
     * only the page's own rows asked for.
     *
     * # Errors
     * As for [`Self::select_sql`].
     */
    pub fn shown_sql(&self, dialect: Dialect) -> Result<String, String> {
        self.page_sql(self.limit, "\n", dialect, &mut |value| {
            dialect.string_literal(&value)
        })
    }

    /// `write` gives what stands for a value in the statement.
    fn page_sql(
        &self,
        rows: usize,
        between: &str,
        dialect: Dialect,
        write: &mut dyn FnMut(String) -> String,
    ) -> Result<String, String> {
        let mut sql = self.filtered_from("SELECT *", between, dialect, write)?;
        let mut keys = Vec::new();
        for (name, direction) in &self.sort {
            self.column(name)?;
            let dir = match direction {
                Direction::Ascending => "ASC",
                Direction::Descending => "DESC",
            };
            keys.push(format!("{} {dir}", self.column_ref(name, dialect)));
        }
        for key in self.table.columns.iter().filter(|c| c.primary_key) {
            if !self.sort.iter().any(|(name, _)| *name == key.name) {
                keys.push(self.column_ref(&key.name, dialect));
            }
        }
        // SQL Server's OFFSET … FETCH needs an ORDER BY, even one that orders nothing.
        if keys.is_empty() && dialect == Dialect::Sqlserver {
            keys.push("(SELECT NULL)".into());
        }
        if !keys.is_empty() {
            let _ = write!(sql, "{between}ORDER BY {}", keys.join(", "));
        }
        let offset = self.offset;
        if matches!(dialect, Dialect::Sqlserver | Dialect::Trino) {
            // FIRST, not NEXT: Presto reads only that, Trino and SQL Server either.
            let _ = write!(sql, " OFFSET {offset} ROWS FETCH FIRST {rows} ROWS ONLY");
        } else {
            let _ = write!(sql, " LIMIT {rows} OFFSET {offset}");
        }
        Ok(sql)
    }

    /**
     * The query counting the rows that pass the filters, and its parameters.
     *
     * # Errors
     * As for [`Self::select_sql`].
     */
    pub fn count_sql(&self, dialect: Dialect) -> Result<(String, Vec<String>), String> {
        let mut params = Vec::new();
        let sql = self.filtered_from(
            "SELECT count(*)",
            " ",
            dialect,
            &mut binding(dialect, &mut params),
        )?;
        Ok((sql, params))
    }

    fn filtered_from(
        &self,
        select: &str,
        between: &str,
        dialect: Dialect,
        write: &mut dyn FnMut(String) -> String,
    ) -> Result<String, String> {
        let table = dialect.qualified(self.namespace.as_deref(), &self.table.name);
        let mut sql = format!("{select} FROM {table}");
        let groups: Vec<&Vec<(String, Filter)>> =
            self.filters.iter().filter(|g| !g.is_empty()).collect();
        let mut alternatives = Vec::new();
        for group in &groups {
            let all = group
                .iter()
                .map(|(name, filter)| self.condition_sql(name, filter, dialect, write))
                .collect::<Result<Vec<_>, _>>()?
                .join(" AND ");
            // Parentheses only where an OR could otherwise split them.
            alternatives.push(if groups.len() > 1 && group.len() > 1 {
                format!("({all})")
            } else {
                all
            });
        }
        if !alternatives.is_empty() {
            let _ = write!(sql, "{between}WHERE {}", alternatives.join(" OR "));
        }
        Ok(sql)
    }

    fn condition_sql(
        &self,
        name: &str,
        filter: &Filter,
        dialect: Dialect,
        write: &mut dyn FnMut(String) -> String,
    ) -> Result<String, String> {
        let column = self.column(name)?;
        let quoted = self.column_ref(name, dialect);
        let matched = dialect.text_of(&quoted, &column.data_type);
        Ok(match filter {
            Filter::IsNull => format!("{quoted} IS NULL"),
            Filter::NotNull => format!("{quoted} IS NOT NULL"),
            Filter::IsTrue => format!("{quoted} IS TRUE"),
            Filter::IsFalse => format!("{quoted} IS FALSE"),
            Filter::Contains(text) => dialect.like(
                &matched,
                &write(format!("%{}%", escape_like(text, dialect))),
            ),
            Filter::StartsWith(text) => {
                dialect.like(&matched, &write(format!("{}%", escape_like(text, dialect))))
            }
            Filter::EndsWith(text) => {
                dialect.like(&matched, &write(format!("%{}", escape_like(text, dialect))))
            }
            Filter::NotContains(text) => {
                let like = dialect.like(
                    &matched,
                    &write(format!("%{}%", escape_like(text, dialect))),
                );
                format!("({quoted} IS NULL OR NOT {like})")
            }
            Filter::Compare(op, value) => {
                let value = write(value.clone());
                format!(
                    "{quoted} {} {}",
                    op.sql(),
                    dialect.typed(&value, &column.data_type)
                )
            }
            Filter::Between(low, high) => {
                let (low, high) = (write(low.clone()), write(high.clone()));
                format!(
                    "{quoted} BETWEEN {} AND {}",
                    dialect.typed(&low, &column.data_type),
                    dialect.typed(&high, &column.data_type)
                )
            }
            Filter::InArea(text) => {
                if !dialect.finds_by_area() || !crate::is_spatial(&column.data_type) {
                    return Err("Only a PostGIS column is filtered by area.".into());
                }
                let area = Area::parse(text).ok_or_else(|| {
                    format!(
                        "\u{201c}{text}\u{201d} isn't an area: write it as west south, east north."
                    )
                })?;
                let edges: Vec<String> = [area.west, area.south, area.east, area.north]
                    .into_iter()
                    .map(|edge| dialect.typed(&write(edge.to_string()), "double precision"))
                    .collect();
                let edges = edges.join(", ");
                /*
                 * A declared SRID keeps the box constant, so the spatial
                 * index serves it; a bare `geometry` takes each row's.
                 */
                if crate::is_geography(&column.data_type) {
                    format!("{quoted} && ST_MakeEnvelope({edges}, 4326)::geography")
                } else if let Some(srid) = declared_srid(&column.data_type) {
                    format!("{quoted} && ST_MakeEnvelope({edges}, {srid})")
                } else {
                    format!("{quoted} && ST_MakeEnvelope({edges}, ST_SRID({quoted}))")
                }
            }
        })
    }

    /**
     * Qualified, so a dropped column is an error: SQLite reads an unknown bare `"name"` as the
     * string `'name'` and would quietly match nothing.
     */
    fn column_ref(&self, name: &str, dialect: Dialect) -> String {
        format!(
            "{}.{}",
            dialect.quote(&self.table.name),
            dialect.quote(name)
        )
    }

    fn column(&self, name: &str) -> Result<&ColumnDef, String> {
        self.table
            .columns
            .iter()
            .find(|c| c.name == name)
            .ok_or_else(|| {
                format!(
                    "{name} is not a column of {}; refresh the schema",
                    self.table.name
                )
            })
    }
}

/// Where a table tab is in its table: the sort, the filters and the page.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Browse {
    /// Sort keys by column name, most significant first.
    pub sort: Vec<(String, Direction)>,
    /// The filter bar's conditions, grouped as [`BrowseRequest::filters`].
    pub filters: Vec<Vec<(String, Filter)>>,
    /// The page shown, from 0.
    pub page: usize,
}

impl Browse {
    /// The request for the current page of `table`.
    #[must_use]
    pub fn request(
        &self,
        namespace: Option<&str>,
        table: &TableDef,
        page_size: usize,
    ) -> BrowseRequest {
        BrowseRequest {
            namespace: namespace.map(str::to_owned),
            table: table.clone(),
            sort: self.sort.clone(),
            filters: self.filters.clone(),
            offset: self.page.saturating_mul(page_size),
            limit: page_size,
        }
    }

    /// Which rows the page shows, for the pager: "Rows 1,001\u{2013}2,000 of 5,210", or "No rows".
    #[must_use]
    pub fn rows_label(&self, page_size: usize, shown: usize, total: Option<u64>) -> String {
        if shown == 0 {
            return if self.page == 0 {
                "No rows".into()
            } else {
                "No rows on this page".into()
            };
        }
        let first = self.page.saturating_mul(page_size) as u64 + 1;
        let last = first + shown as u64 - 1;
        let mut label = format!("Rows {}\u{2013}{}", grouped(first), grouped(last));
        if let Some(total) = total {
            let _ = write!(label, " of {}", grouped(total));
        }
        label
    }
}

fn escape_like(text: &str, dialect: Dialect) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        // SQL Server's `[` starts a set of characters.
        if matches!(ch, '\\' | '%' | '_') || (ch == '[' && dialect == Dialect::Sqlserver) {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TableKind;

    fn request() -> BrowseRequest {
        let column = |name: &str, data_type: &str, primary_key: bool| ColumnDef {
            name: name.into(),
            data_type: data_type.into(),
            nullable: !primary_key,
            primary_key,
        };
        BrowseRequest {
            namespace: Some("shop".into()),
            table: TableDef {
                name: "users".into(),
                kind: TableKind::Table,
                columns: vec![
                    column("id", "integer", true),
                    column("name", "text", false),
                    column("score", "numeric", false),
                ],
                publish: None,
                caution: None,
            },
            sort: Vec::new(),
            filters: Vec::new(),
            offset: 0,
            limit: 100,
        }
    }

    #[test]
    fn search_integers_are_numbers_but_words_holding_them_arent() {
        for name in ["long", "unsigned_long", "short", "byte"] {
            assert_eq!(filter_class(name), FilterClass::Number, "{name}");
        }
        for name in ["longtext", "longblob", "bytea", "keyword"] {
            assert_eq!(filter_class(name), FilterClass::Text, "{name}");
        }
    }

    #[test]
    fn a_plain_page_is_ordered_by_the_primary_key() {
        let (sql, params) = request().select_sql(Dialect::Postgres).unwrap();
        assert_eq!(
            sql,
            "SELECT * FROM \"shop\".\"users\" ORDER BY \"users\".\"id\" LIMIT 101 OFFSET 0"
        );
        assert_eq!(params, Vec::<String>::new());
        let (count, _) = request().count_sql(Dialect::Sqlite).unwrap();
        assert_eq!(count, "SELECT count(*) FROM \"shop\".\"users\"");
    }

    #[test]
    fn a_page_reads_as_sql_with_its_values_written_in() {
        let mut request = request();
        request.namespace = None;
        request.table.name = "us'$1?ers".into();
        assert_eq!(
            request.shown_sql(Dialect::Sqlite).unwrap(),
            "SELECT * FROM \"us'$1?ers\"\nORDER BY \"us'$1?ers\".\"id\" LIMIT 100 OFFSET 0"
        );
        request.filters = vec![vec![
            ("name".into(), Filter::Contains("o'$2".into())),
            ("score".into(), Filter::Between("1".into(), "2".into())),
        ]];
        for dialect in [
            Dialect::Sqlite,
            Dialect::Postgres,
            Dialect::Mysql,
            Dialect::Duckdb,
            Dialect::Clickhouse,
            Dialect::Sqlserver,
            Dialect::Trino,
        ] {
            let sql = request.shown_sql(dialect).unwrap();
            let literal = |text: &str| dialect.string_literal(text);
            for value in ["%o'$2%", "1", "2"] {
                assert!(sql.contains(&literal(value)), "{dialect:?}: {sql}");
            }
            let quoted = dialect.quote("us'$1?ers");
            let rest = sql.replace(&quoted, "").replace(&literal("%o'$2%"), "");
            assert!(
                !rest.contains(['?', '$', '@', '{']),
                "no placeholder is left: {dialect:?}: {sql}"
            );
            assert!(
                sql.contains("\nWHERE ") && sql.contains("\nORDER BY "),
                "{sql}"
            );
        }
    }

    #[test]
    fn sorts_and_filters_become_order_by_and_where() {
        let mut request = request();
        request.namespace = None;
        request.sort = vec![("score".into(), Direction::Descending)];
        request.filters = vec![vec![
            ("name".into(), Filter::Contains("50%_a\\b".into())),
            ("score".into(), Filter::Compare(CompareOp::Ge, "1.5".into())),
            ("id".into(), Filter::NotNull),
        ]];
        request.offset = 200;
        let (pg, params) = request.select_sql(Dialect::Postgres).unwrap();
        assert_eq!(
            pg,
            "SELECT * FROM \"users\" WHERE CAST(\"users\".\"name\" AS text) ILIKE $1 ESCAPE '\\' \
             AND \"users\".\"score\" >= CAST($2::text AS numeric) AND \"users\".\"id\" IS NOT NULL \
             ORDER BY \"users\".\"score\" DESC, \"users\".\"id\" LIMIT 101 OFFSET 200"
        );
        assert_eq!(params, ["%50\\%\\_a\\\\b%", "1.5"]);
        let (lite, lite_params) = request.count_sql(Dialect::Sqlite).unwrap();
        assert_eq!(
            lite,
            "SELECT count(*) FROM \"users\" WHERE CAST(\"users\".\"name\" AS TEXT) LIKE ? ESCAPE '\\' \
             AND \"users\".\"score\" >= ? AND \"users\".\"id\" IS NOT NULL"
        );
        assert_eq!(lite_params, params);
    }

    #[test]
    fn every_kind_of_condition_has_its_sql_and_groups_join_with_or() {
        let mut request = request();
        request.namespace = None;
        let one = |name: &str, filter| vec![(name.to_owned(), filter)];
        request.filters = vec![
            one("name", Filter::NotContains("x".into())),
            one("name", Filter::StartsWith("a_".into())),
            one("name", Filter::EndsWith("z".into())),
            one("score", Filter::Between("1".into(), "2".into())),
            one("id", Filter::IsTrue),
            one("id", Filter::IsFalse),
        ];
        let (pg, params) = request.count_sql(Dialect::Postgres).unwrap();
        assert_eq!(
            pg,
            "SELECT count(*) FROM \"users\" WHERE \
             (\"users\".\"name\" IS NULL OR NOT CAST(\"users\".\"name\" AS text) ILIKE $1 ESCAPE '\\') \
             OR CAST(\"users\".\"name\" AS text) ILIKE $2 ESCAPE '\\' \
             OR CAST(\"users\".\"name\" AS text) ILIKE $3 ESCAPE '\\' \
             OR \"users\".\"score\" BETWEEN CAST($4::text AS numeric) AND CAST($5::text AS numeric) \
             OR \"users\".\"id\" IS TRUE OR \"users\".\"id\" IS FALSE"
        );
        assert_eq!(params, ["%x%", "a\\_%", "%z", "1", "2"]);
    }

    #[test]
    fn column_types_have_filter_classes() {
        for (data_type, class) in [
            ("integer", FilterClass::Number),
            ("BIGSERIAL", FilterClass::Number),
            ("double precision", FilterClass::Number),
            ("REAL", FilterClass::Number),
            ("numeric(10,2)", FilterClass::Number),
            ("boolean", FilterClass::Boolean),
            ("timestamp with time zone", FilterClass::Date),
            ("date", FilterClass::Date),
            ("interval", FilterClass::Date),
            ("int(11) unsigned", FilterClass::Number),
            ("tinyint(1)", FilterClass::Number),
            ("decimal(8,2)", FilterClass::Number),
            ("year", FilterClass::Number),
            ("bit(1)", FilterClass::Number),
            ("datetime(3)", FilterClass::Date),
            ("varchar(40)", FilterClass::Text),
            ("enum('a','b')", FilterClass::Text),
            ("text", FilterClass::Text),
            ("character varying", FilterClass::Text),
            ("uuid", FilterClass::Text),
            ("", FilterClass::Text),
            ("geometry(Point,4326)", FilterClass::Spatial),
            ("geography(MultiPoint,4326)", FilterClass::Spatial),
        ] {
            assert_eq!(filter_class(data_type), class, "{data_type}");
        }
    }

    #[test]
    fn a_spatial_column_is_matched_by_its_ewkt_and_compared_as_a_shape() {
        let mut request = request();
        request.namespace = None;
        request.table.columns.push(ColumnDef {
            name: "stop".into(),
            data_type: "geometry(Point,4326)".into(),
            nullable: true,
            primary_key: false,
        });
        request.filters = vec![vec![
            ("stop".into(), Filter::Contains("106.8".into())),
            (
                "stop".into(),
                Filter::Compare(CompareOp::Eq, "SRID=4326;POINT(1 2)".into()),
            ),
        ]];
        let (pg, params) = request.count_sql(Dialect::Postgres).unwrap();
        assert_eq!(
            pg,
            "SELECT count(*) FROM \"users\" WHERE CAST(ST_AsEWKT(\"users\".\"stop\") AS text) \
             ILIKE $1 ESCAPE '\\' AND \"users\".\"stop\" = CAST($2::text AS geometry(Point,4326))"
        );
        assert_eq!(params, ["%106.8%", "SRID=4326;POINT(1 2)"]);
    }

    #[test]
    fn a_spatial_column_is_filtered_by_area_with_its_srid() {
        let mut request = request();
        request.namespace = None;
        for (name, data_type) in [
            ("stop", "geometry(Point,4326)"),
            ("route", "geometry"),
            ("zone", "geography(Polygon,4326)"),
        ] {
            request.table.columns.push(ColumnDef {
                name: name.into(),
                data_type: data_type.into(),
                nullable: true,
                primary_key: false,
            });
        }
        let area = || Filter::InArea("106.84 -6.16, 106.8 -6.21".into());
        let edges = "CAST($1::text AS double precision), CAST($2::text AS double precision), \
                     CAST($3::text AS double precision), CAST($4::text AS double precision)";
        for (column, envelope) in [
            ("stop", format!("ST_MakeEnvelope({edges}, 4326)")),
            (
                "route",
                format!("ST_MakeEnvelope({edges}, ST_SRID(\"users\".\"route\"))"),
            ),
            ("zone", format!("ST_MakeEnvelope({edges}, 4326)::geography")),
        ] {
            request.filters = vec![vec![(column.into(), area())]];
            let (sql, params) = request.count_sql(Dialect::Postgres).unwrap();
            assert_eq!(
                sql,
                format!(
                    "SELECT count(*) FROM \"users\" WHERE \"users\".\"{column}\" && {envelope}"
                )
            );
            assert_eq!(
                params,
                ["106.8", "-6.21", "106.84", "-6.16"],
                "west south east north"
            );
        }

        request.filters = vec![vec![("stop".into(), Filter::InArea("near Monas".into()))]];
        let why = request.count_sql(Dialect::Postgres).unwrap_err();
        assert!(why.contains("west south, east north"), "{why}");
        request.filters = vec![vec![("stop".into(), area())]];
        assert!(request.count_sql(Dialect::Sqlite).is_err(), "PostGIS only");
        request.filters = vec![vec![("name".into(), area())]];
        assert!(request.count_sql(Dialect::Postgres).is_err(), "not a shape");
    }

    #[test]
    fn and_binds_tighter_than_or() {
        let mut request = request();
        request.namespace = None;
        request.filters = vec![
            vec![
                ("id".into(), Filter::NotNull),
                ("name".into(), Filter::IsNull),
            ],
            vec![("score".into(), Filter::IsNull)],
            Vec::new(),
        ];
        let (sql, _) = request.count_sql(Dialect::Sqlite).unwrap();
        assert_eq!(
            sql,
            "SELECT count(*) FROM \"users\" WHERE (\"users\".\"id\" IS NOT NULL \
             AND \"users\".\"name\" IS NULL) OR \"users\".\"score\" IS NULL"
        );
        request.filters = vec![vec![
            ("id".into(), Filter::NotNull),
            ("name".into(), Filter::IsNull),
        ]];
        let (sql, _) = request.count_sql(Dialect::Sqlite).unwrap();
        assert!(
            sql.ends_with("WHERE \"users\".\"id\" IS NOT NULL AND \"users\".\"name\" IS NULL"),
            "{sql}"
        );
    }

    #[test]
    fn a_sorted_key_is_not_repeated_and_names_are_quoted() {
        let mut request = request();
        request.sort = vec![("id".into(), Direction::Descending)];
        let (sql, _) = request.select_sql(Dialect::Sqlite).unwrap();
        assert!(
            sql.ends_with("ORDER BY \"users\".\"id\" DESC LIMIT 101 OFFSET 0"),
            "{sql}"
        );

        request.table.columns[1].name = "we\"ird".into();
        request.sort = vec![("we\"ird".into(), Direction::Ascending)];
        let (sql, _) = request.select_sql(Dialect::Sqlite).unwrap();
        assert!(
            sql.contains("ORDER BY \"users\".\"we\"\"ird\" ASC, \"users\".\"id\""),
            "{sql}"
        );
    }

    #[test]
    fn unknown_columns_are_errors() {
        let mut request = request();
        request.sort = vec![("gone".into(), Direction::Ascending)];
        assert_eq!(
            request.select_sql(Dialect::Sqlite),
            Err("gone is not a column of users; refresh the schema".into())
        );
        request.sort.clear();
        request.filters = vec![vec![("gone".into(), Filter::IsNull)]];
        assert!(request.count_sql(Dialect::Postgres).is_err());
    }

    #[test]
    fn browse_state_makes_requests_and_labels() {
        let mut browse = Browse {
            page: 2,
            filters: vec![vec![("name".into(), Filter::Contains("ana".into()))]],
            ..Browse::default()
        };
        let table = request().table;
        let request = browse.request(None, &table, 1000);
        assert_eq!((request.offset, request.limit), (2000, 1000));
        assert_eq!(request.namespace, None);
        assert_eq!(request.filters, browse.filters);
        assert_eq!(
            browse.rows_label(1000, 450, Some(2450)),
            "Rows 2,001\u{2013}2,450 of 2,450"
        );
        assert_eq!(
            browse.rows_label(1000, 450, None),
            "Rows 2,001\u{2013}2,450"
        );
        assert_eq!(browse.rows_label(1000, 0, Some(5)), "No rows on this page");
        browse.page = 0;
        assert_eq!(browse.rows_label(1000, 0, Some(0)), "No rows");
        assert_eq!(browse.rows_label(1000, 1, Some(1)), "Rows 1\u{2013}1 of 1");
    }

    #[test]
    fn a_huge_limit_does_not_overflow() {
        let mut request = request();
        request.limit = usize::MAX;
        let (sql, _) = request.select_sql(Dialect::Sqlite).unwrap();
        assert!(sql.contains(&format!("LIMIT {}", usize::MAX)), "{sql}");
    }

    #[test]
    fn sql_server_pages_with_offset_fetch_and_escapes_its_sets() {
        let mut browse = request();
        browse.filters = vec![vec![("name".into(), Filter::Contains("[ab]_".into()))]];
        let (sql, params) = browse.select_sql(Dialect::Sqlserver).unwrap();
        assert!(sql.contains("LIKE @P1 ESCAPE"), "{sql}");
        assert!(
            sql.ends_with("OFFSET 0 ROWS FETCH FIRST 101 ROWS ONLY"),
            "{sql}"
        );
        assert_eq!(params, ["%\\[ab]\\_%"]);
    }
}
