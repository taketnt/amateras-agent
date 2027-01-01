use super::_store::search as store;
use crate::persistence::conversation::search::*;
use rusqlite::{Connection, Error, Result};

pub struct SQLiteSessionSearch<'a> {
    db: &'a Connection,
}
impl<'a> SQLiteSessionSearch<'a> {
    pub fn new(db: &'a Connection) -> Self {
        Self { db }
    }
}
impl SessionSearch for SQLiteSessionSearch<'_> {
    type Error = Error;
    fn rebuild_search_index(&self) -> Result<i64> {
        store::rebuild_search_index(self.db)
    }
    fn retry_deferred_search_recovery(&self) -> Result<bool> {
        store::retry_deferred_search_recovery(self.db)
    }
    fn search_messages(
        &self,
        query: String,
        options: SearchMessagesOptions,
    ) -> Result<Vec<SearchHit>> {
        store::search_messages(self.db, &query, &options)
    }
    fn any_term_query(&self, query: String) -> Result<Option<String>> {
        Ok(store::or_relaxed_query(&query))
    }
    fn search_index_rebuild_status(&self) -> Result<Option<SearchIndexRebuildStatus>> {
        store::fts_rebuild_status(self.db)
    }
}

crate::native::inputs::required! {
    Row {
        content,
        role,
    }
    Status {
        indexed,
        total,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Match {
        context,
        id,
        model,
        role,
        session_id,
        session_started,
        snippet,
        source,
        timestamp,
        tool_name,
    }
}
