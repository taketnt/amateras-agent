//! Metadata-only page ownership contract. No page scripts or credentials are forwarded.
use super::provider_base::ProviderBase;

pub type PageValue = serde_json::Value;

/// Serde enforces string keys and excludes non-finite JSON numbers by construction.
pub fn is_page_value(value: &PageValue) -> bool {
    let mut pending = vec![value];
    while let Some(v) = pending.pop() {
        match v {
            PageValue::Array(items) => pending.extend(items),
            PageValue::Object(map) => pending.extend(map.values()),
            PageValue::Number(n) if !n.as_f64().is_some_and(f64::is_finite) => return false,
            _ => {}
        }
    }
    true
}

pub trait BrowserBackend: ProviderBase {
    /// Local ownership lookup only. A failure is treated as an absent page.
    fn has_page(&self, task_id: &str) -> Result<bool, &'static str>;
}

pub use self::BrowserBackend as BrowserPageBackend;
