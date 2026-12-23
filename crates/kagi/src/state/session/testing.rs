//! Sessions for the app's tests, with no database behind them.

use std::sync::Arc;

use kagi_core::{
    BrowseRequest, Canceller, Catalog, EditTarget, QueryRequest, Result, ResultSet, RowChange,
    Session, TableStructure,
};

/// A canceller with nothing to stop.
pub struct NoCancel;

impl Canceller for NoCancel {
    fn cancel(&self) -> Result<()> {
        Ok(())
    }
}

/// A session that answers every call with nothing.
#[derive(Default)]
pub struct Empty {
    pub database_type: Option<&'static str>,
}

impl Session for Empty {
    fn canceller(&self) -> Arc<dyn Canceller> {
        Arc::new(NoCancel)
    }
    fn database_type(&self) -> Option<&'static str> {
        self.database_type
    }
    fn catalog(&mut self) -> Result<Catalog> {
        Ok(Catalog::default())
    }
    fn structure(&mut self, _: Option<&str>, _: &str) -> Result<TableStructure> {
        Ok(TableStructure::default())
    }
    fn execute(&mut self, _: &QueryRequest) -> Result<ResultSet> {
        Ok(ResultSet::default())
    }
    fn browse(&mut self, _: &BrowseRequest) -> Result<ResultSet> {
        Ok(ResultSet::default())
    }
    fn count(&mut self, _: &BrowseRequest) -> Result<u64> {
        Ok(0)
    }
    fn apply(&mut self, _: &EditTarget, _: &[RowChange]) -> Result<u64> {
        Ok(0)
    }
}
