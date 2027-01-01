//! Conversation usage contracts and local projections.
use super::super::core::identity::{JsonValue, SessionId};
use std::collections::HashMap;
#[derive(Clone, Debug, PartialEq, Default)]
pub struct TokenCounts {
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub reasoning_tokens: i64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct UsageDelta {
    pub tokens: TokenCounts,
    pub api_call_count: i64,
    pub source: Option<String>,
    pub task: String,
    pub prompt_cache_clock: Option<String>,
}
impl Default for UsageDelta {
    fn default() -> Self {
        Self {
            tokens: Default::default(),
            api_call_count: 0,
            source: Default::default(),
            task: "".to_owned(),
            prompt_cache_clock: Default::default(),
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct UsageTotalsQuery {
    pub min_message_count: i64,
    pub include_archived: bool,
}
impl Default for UsageTotalsQuery {
    fn default() -> Self {
        Self {
            min_message_count: 1,
            include_archived: false,
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct UsageTotals {
    pub tokens: i64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct AuxiliaryTaskUsage {
    pub task: String,
    pub api_call_count: i64,
    pub tokens: TokenCounts,
}
#[derive(Clone, Debug, PartialEq)]
pub struct PromptCacheClockRecord {
    pub clock: Option<String>,
    pub last_assistant_at: Option<f64>,
    pub generation: i64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct RecordAuxiliaryUsageOptions {
    pub model: Option<String>,
    pub tokens: TokenCounts,
    pub api_call_count: i64,
}
impl Default for RecordAuxiliaryUsageOptions {
    fn default() -> Self {
        Self {
            model: Default::default(),
            tokens: Default::default(),
            api_call_count: 1,
        }
    }
}
pub trait UsageRepository {
    type Error;
    fn record_auxiliary_usage(
        &self,
        session_id: SessionId,
        task: String,
        options: RecordAuxiliaryUsageOptions,
    ) -> Result<(), Self::Error>;
    fn usage_totals(&self, query: UsageTotalsQuery) -> Result<UsageTotals, Self::Error>;
    fn auxiliary_usage_by_task(
        &self,
        session_id: SessionId,
    ) -> Result<HashMap<String, AuxiliaryTaskUsage>, Self::Error>;
    fn prompt_cache_clock(
        &self,
        session_id: SessionId,
    ) -> Result<Option<PromptCacheClockRecord>, Self::Error>;
    fn prompt_cache_generation(&self, session_id: SessionId) -> Result<i64, Self::Error>;
    fn queue_usage(&self, session_id: SessionId, delta: UsageDelta) -> Result<(), Self::Error>;
    fn flush_usage(&self, timeout: f64) -> Result<bool, Self::Error>;
}
pub trait UsageAnalytics {
    type Error;
    fn daily_usage(
        &self,
        started_after: f64,
    ) -> Result<Vec<HashMap<String, JsonValue>>, Self::Error>;
    fn session_usage_by_model(
        &self,
        started_after: f64,
    ) -> Result<Vec<HashMap<String, JsonValue>>, Self::Error>;
    fn session_usage_totals(
        &self,
        started_after: f64,
        model_rows_only: bool,
    ) -> Result<HashMap<String, JsonValue>, Self::Error>;
    fn auxiliary_usage_by_model_task(
        &self,
        started_after: f64,
    ) -> Result<Vec<HashMap<String, JsonValue>>, Self::Error>;
    fn insight_sessions(
        &self,
        started_since: f64,
        source: Option<String>,
    ) -> Result<Vec<HashMap<String, JsonValue>>, Self::Error>;
    fn insight_tool_result_counts(
        &self,
        started_since: f64,
        source: Option<String>,
    ) -> Result<Vec<HashMap<String, JsonValue>>, Self::Error>;
    fn insight_tool_call_payloads(
        &self,
        started_since: f64,
        source: Option<String>,
    ) -> Result<Vec<HashMap<String, JsonValue>>, Self::Error>;
    fn insight_skill_call_payloads(
        &self,
        started_since: f64,
        source: Option<String>,
    ) -> Result<Vec<HashMap<String, JsonValue>>, Self::Error>;
    fn insight_message_stats(
        &self,
        started_since: f64,
        source: Option<String>,
    ) -> Result<HashMap<String, JsonValue>, Self::Error>;
    fn insight_model_usage(
        &self,
        started_since: f64,
        source: Option<String>,
    ) -> Result<Vec<HashMap<String, JsonValue>>, Self::Error>;
}
impl TokenCounts {
    pub fn validate(&self) -> Result<(), &'static str> {
        if [
            self.input_tokens,
            self.output_tokens,
            self.cache_read_tokens,
            self.cache_write_tokens,
            self.reasoning_tokens,
        ]
        .iter()
        .any(|n| *n < 0)
        {
            return Err("Token counts must be >= 0");
        }
        Ok(())
    }
}
impl UsageDelta {
    pub fn validate(&self) -> Result<(), &'static str> {
        self.tokens.validate()?;
        if self.api_call_count < 0 {
            return Err("UsageDelta.api_call_count must be >= 0");
        }
        if self.source.as_deref() == Some("") {
            return Err("UsageDelta.source must be None or non-empty");
        }
        Ok(())
    }
}
impl UsageTotalsQuery {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.min_message_count < 0 {
            return Err("UsageTotalsQuery.min_message_count must be >= 0");
        }
        Ok(())
    }
}
crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    PromptCacheClockRecord {
        clock,
        last_assistant_at,
        generation,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_invalid_usage() {
        let mut d = UsageDelta::default();
        assert!(d.validate().is_ok());
        d.tokens.cache_read_tokens = -1;
        assert!(d.validate().is_err());
        d.tokens.cache_read_tokens = 0;
        d.source = Some(String::new());
        assert!(d.validate().is_err());
        assert_eq!(UsageTotalsQuery::default().min_message_count, 1);
    }
}
