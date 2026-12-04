use crate::engine::PagedDatabase;
use crate::relational::PersistentCatalog;

#[derive(Debug, Clone, Copy)]
pub struct ExecutionContext<'a> {
    db: &'a PagedDatabase,
    catalog: &'a PersistentCatalog,
}

impl<'a> ExecutionContext<'a> {
    pub fn new(db: &'a PagedDatabase, catalog: &'a PersistentCatalog) -> Self {
        Self { db, catalog }
    }

    pub fn db(&self) -> &'a PagedDatabase {
        self.db
    }

    pub fn catalog(&self) -> &'a PersistentCatalog {
        self.catalog
    }
}
