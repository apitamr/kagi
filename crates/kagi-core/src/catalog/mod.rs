//! What a server holds: schemas, tables, roles and activity, and the statements that change them.

pub(crate) mod activity;
pub(crate) mod alter;
pub(crate) mod ddl;
pub(crate) mod diagram;
pub(crate) mod relations;
pub(crate) mod roles;
pub(crate) mod schema;
pub(crate) mod schema_compare;
pub(crate) mod structure_draft;
