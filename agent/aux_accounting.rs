//! Explicit session binding for auxiliary token accounting.
use super::usage_pricing::normalize_usage;
use crate::persistence::{
    conversation::usage::{RecordAuxiliaryUsageOptions, UsageRepository},
    core::identity::SessionId,
};
use serde_json::Value;

pub struct AccountingContext<'a, R: UsageRepository> {
    pub store: &'a R,
    pub session_id: SessionId,
}

pub fn set_accounting_context<'a, R: UsageRepository>(
    store: Option<&'a R>,
    session: &str,
) -> Option<AccountingContext<'a, R>> {
    if session.is_empty() {
        return None;
    }
    Some(AccountingContext {
        store: store?,
        session_id: session.into(),
    })
}

pub fn record_aux_usage<R: UsageRepository>(
    ctx: Option<&AccountingContext<'_, R>>,
    response: &Value,
    task: &str,
    provider: &str,
    mode: &str,
) -> Result<bool, R::Error> {
    let Some(ctx) = ctx else { return Ok(false) };
    if matches!(task, "" | "moa_reference" | "moa_aggregator") || response["usage"].is_null() {
        return Ok(false);
    }
    let usage = normalize_usage(&response["usage"], provider, mode);
    if !usage.has_token_usage() {
        return Ok(false);
    }
    let model = response["model"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("unknown");
    ctx.store.record_auxiliary_usage(
        ctx.session_id.clone(),
        task.into(),
        RecordAuxiliaryUsageOptions {
            model: Some(model.into()),
            tokens: usage.tokens,
            api_call_count: 1,
        },
    )?;
    Ok(true)
}

crate::native::records::record! {
    pub struct ServingCredential {
        base_url: String,
        api_key: Option<String>,
    }
}
