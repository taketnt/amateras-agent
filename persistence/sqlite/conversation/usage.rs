use super::_store::usage as store;
use crate::persistence::{conversation::usage::*, core::identity::SessionId};
use rusqlite::{Connection, Error, Result};
use std::collections::HashMap;

pub struct SQLiteUsageRepository<'a> {
    db: &'a Connection,
}
impl<'a> SQLiteUsageRepository<'a> {
    pub fn new(db: &'a Connection) -> Self {
        Self { db }
    }
    fn record(&self, id: &SessionId, d: &UsageDelta, model: Option<&str>, aux: bool) -> Result<()> {
        let tx = self.db.unchecked_transaction()?;
        store::update_token_counts(&tx, &id.0, d, model, false, aux)?;
        tx.commit()
    }
}
impl UsageRepository for SQLiteUsageRepository<'_> {
    type Error = Error;
    fn record_auxiliary_usage(
        &self,
        id: SessionId,
        task: String,
        o: RecordAuxiliaryUsageOptions,
    ) -> Result<()> {
        let d = UsageDelta {
            tokens: o.tokens,
            api_call_count: o.api_call_count,
            task,
            ..Default::default()
        };
        self.record(&id, &d, o.model.as_deref(), true)
    }
    fn usage_totals(&self, q: UsageTotalsQuery) -> Result<UsageTotals> {
        store::usage_totals(self.db, &q)
    }
    fn auxiliary_usage_by_task(
        &self,
        id: SessionId,
    ) -> Result<HashMap<String, AuxiliaryTaskUsage>> {
        store::auxiliary_usage_by_task(self.db, &id.0)
    }
    fn prompt_cache_clock(&self, id: SessionId) -> Result<Option<PromptCacheClockRecord>> {
        store::get_prompt_cache_clock(self.db, &id.0)
    }
    fn prompt_cache_generation(&self, id: SessionId) -> Result<i64> {
        store::prompt_cache_generation(self.db, &id.0)
    }
    /// Commit synchronously so accepted deltas cannot be lost when the caller exits.
    fn queue_usage(&self, id: SessionId, delta: UsageDelta) -> Result<()> {
        self.record(&id, &delta, None, false)
    }
    fn flush_usage(&self, timeout: f64) -> Result<bool> {
        if !timeout.is_finite() || timeout < 0.0 {
            return Err(Error::InvalidQuery);
        }
        Ok(true)
    }
}

crate::native::inputs::required! {
    Row {
        api_call_count,
        api_calls,
        cache_read_tokens,
        cache_write_tokens,
        clock,
        estimated_cost_usd,
        generation,
        input_tokens,
        last_assistant_at,
        model,
        output_tokens,
        reasoning_tokens,
    }
    Totals {
        cost_usd,
        tokens,
    }
}
