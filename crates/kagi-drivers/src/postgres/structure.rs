/*!
 * A table's structure from `pg_catalog`: columns with their defaults, indexes
 * and foreign keys, one query each. `CrateDB` indexes every column itself, so its
 * primary key is its one index, and it has no foreign keys.
 */

use kagi_core::{ForeignKeyDef, IndexDef, Result, StructureColumn, TableStructure};
use postgres::Client;

use super::query_error;

/// The table `$1.$2`, its schema the session's when `$1` is NULL.
const TABLE: &str = "c.relname = $2 AND n.nspname = COALESCE($1, current_schema())";

/// Where a server keeps its columns' defaults, and which listed columns are the table's own.
struct ColumnSource {
    default: &'static str,
    join: &'static str,
    own: &'static str,
}

const POSTGRES_COLUMNS: ColumnSource = ColumnSource {
    default: "pg_get_expr(d.adbin, d.adrelid)",
    join: "LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum",
    own: "true",
};

/**
 * `CrateDB`'s defaults are in `information_schema` only; an object column's keys
 * are left out (see `catalog`).
 */
const CRATE_COLUMNS: ColumnSource = ColumnSource {
    default: "ic.column_default",
    join: "LEFT JOIN information_schema.columns ic ON ic.table_schema = n.nspname \
           AND ic.table_name = c.relname AND ic.column_name = a.attname",
    own: "a.attname NOT LIKE '%[%'",
};

/// The structure of `namespace.table`.
pub fn read(client: &mut Client, namespace: Option<&str>, table: &str) -> Result<TableStructure> {
    Ok(TableStructure {
        columns: columns(client, &POSTGRES_COLUMNS, namespace, table)?,
        indexes: indexes(client, namespace, table)?,
        foreign_keys: foreign_keys(client, namespace, table)?,
    })
}

/// The structure of `namespace.table` on `CrateDB`.
pub fn read_crate(
    client: &mut Client,
    namespace: Option<&str>,
    table: &str,
) -> Result<TableStructure> {
    let columns = columns(client, &CRATE_COLUMNS, namespace, table)?;
    let key = client
        .query(
            "SELECT tc.constraint_name, kcu.column_name \
             FROM information_schema.table_constraints tc \
             JOIN information_schema.key_column_usage kcu \
               ON kcu.constraint_name = tc.constraint_name \
              AND kcu.table_schema = tc.table_schema AND kcu.table_name = tc.table_name \
             WHERE tc.constraint_type = 'PRIMARY KEY' \
               AND tc.table_schema = COALESCE($1, current_schema()) AND tc.table_name = $2 \
             ORDER BY kcu.ordinal_position",
            &[&namespace, &table],
        )
        .map_err(query_error)?;
    let indexes = key
        .first()
        .map(|first| IndexDef {
            name: first.get(0),
            unique: true,
            primary: true,
            columns: key.iter().map(|row| row.get(1)).collect(),
        })
        .into_iter()
        .collect();
    Ok(TableStructure {
        columns,
        indexes,
        foreign_keys: Vec::new(),
    })
}

fn columns(
    client: &mut Client,
    source: &ColumnSource,
    namespace: Option<&str>,
    table: &str,
) -> Result<Vec<StructureColumn>> {
    let ColumnSource { default, join, own } = source;
    let sql = format!(
        "SELECT a.attname::text, format_type(a.atttypid, a.atttypmod), NOT a.attnotnull, \
                {default}, COALESCE(a.attnum = ANY(pk.indkey), false) \
         FROM pg_attribute a \
         JOIN pg_class c ON c.oid = a.attrelid \
         JOIN pg_namespace n ON n.oid = c.relnamespace \
         {join} \
         LEFT JOIN pg_index pk ON pk.indrelid = c.oid AND pk.indisprimary \
         WHERE {TABLE} AND a.attnum > 0 AND NOT a.attisdropped AND {own} \
         ORDER BY a.attnum"
    );
    Ok(client
        .query(&sql, &[&namespace, &table])
        .map_err(query_error)?
        .iter()
        .map(|row| StructureColumn {
            name: row.get(0),
            data_type: row.get(1),
            nullable: row.get(2),
            default: row.get(3),
            primary_key: row.get(4),
        })
        .collect())
}

fn indexes(client: &mut Client, namespace: Option<&str>, table: &str) -> Result<Vec<IndexDef>> {
    /*
     * `pg_get_indexdef(index, k)` names the kth key: a column, or the
     * expression of an index on one.
     */
    let sql = format!(
        "SELECT ic.relname::text, i.indisunique, i.indisprimary, \
                ARRAY(SELECT pg_get_indexdef(i.indexrelid, k, true) \
                      FROM generate_series(1, i.indnkeyatts) k ORDER BY k) \
         FROM pg_index i \
         JOIN pg_class ic ON ic.oid = i.indexrelid \
         JOIN pg_class c ON c.oid = i.indrelid \
         JOIN pg_namespace n ON n.oid = c.relnamespace \
         WHERE {TABLE} \
         ORDER BY i.indisprimary DESC, ic.relname"
    );
    Ok(client
        .query(&sql, &[&namespace, &table])
        .map_err(query_error)?
        .iter()
        .map(|row| IndexDef {
            name: row.get(0),
            unique: row.get(1),
            primary: row.get(2),
            columns: row.get(3),
        })
        .collect())
}

fn foreign_keys(
    client: &mut Client,
    namespace: Option<&str>,
    table: &str,
) -> Result<Vec<ForeignKeyDef>> {
    Ok(keys(client, TABLE, &[&namespace, &table])?
        .into_iter()
        .map(|(_, key)| key)
        .collect())
}

/// Every foreign key the tables of `namespace` declare, each with its table's name.
pub fn namespace_keys(
    client: &mut Client,
    namespace: &str,
) -> Result<Vec<(String, ForeignKeyDef)>> {
    keys(client, "n.nspname = $1", &[&namespace])
}

/// `filter` is over `c`, the table, and `n`, its namespace.
fn keys(
    client: &mut Client,
    filter: &str,
    params: &[&(dyn postgres::types::ToSql + Sync)],
) -> Result<Vec<(String, ForeignKeyDef)>> {
    let names = |keys: &str, rel: &str| {
        format!(
            "ARRAY(SELECT a.attname::text FROM unnest(con.{keys}) WITH ORDINALITY k(num, ord) \
                   JOIN pg_attribute a ON a.attrelid = con.{rel} AND a.attnum = k.num \
                   ORDER BY k.ord)"
        )
    };
    let sql = format!(
        "SELECT con.conname::text, {}, rn.nspname::text, rc.relname::text, {}, \
                con.confupdtype::text, con.confdeltype::text, n.nspname::text, c.relname::text \
         FROM pg_constraint con \
         JOIN pg_class c ON c.oid = con.conrelid \
         JOIN pg_namespace n ON n.oid = c.relnamespace \
         JOIN pg_class rc ON rc.oid = con.confrelid \
         JOIN pg_namespace rn ON rn.oid = rc.relnamespace \
         WHERE con.contype = 'f' AND {filter} \
         ORDER BY c.relname, con.conname",
        names("conkey", "conrelid"),
        names("confkey", "confrelid"),
    );
    Ok(client
        .query(&sql, params)
        .map_err(query_error)?
        .iter()
        .map(|row| {
            let (ref_namespace, own): (String, String) = (row.get(2), row.get(7));
            let key = ForeignKeyDef {
                name: Some(row.get(0)),
                columns: row.get(1),
                ref_namespace: (ref_namespace != own).then_some(ref_namespace),
                ref_table: row.get(3),
                ref_columns: row.get(4),
                on_update: action(row.get(5)),
                on_delete: action(row.get(6)),
            };
            (row.get(8), key)
        })
        .collect())
}

fn action(code: String) -> String {
    match code.as_str() {
        "a" => "NO ACTION",
        "r" => "RESTRICT",
        "c" => "CASCADE",
        "n" => "SET NULL",
        "d" => "SET DEFAULT",
        _ => return code,
    }
    .into()
}
