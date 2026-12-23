//! Reading and writing queries: browsing, completion, checks, plans, safety and transactions.

pub(crate) mod browse;
pub mod command_line;
pub(crate) mod completion;
pub(crate) mod destructive;
pub(crate) mod elastic;
pub(crate) mod format;
pub(crate) mod guard;
pub(crate) mod lint;
pub(crate) mod params;
pub(crate) mod plan;
pub(crate) mod query_source;
pub(crate) mod replace;
pub(crate) mod safety;
pub(crate) mod script;
pub(crate) mod sql_scan;
pub(crate) mod transaction;
