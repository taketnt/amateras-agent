use super::credential_pool::pool::Pool;
use serde_json::Value;
pub fn external_process_pool_key(
    pool: &Pool,
    provider: &str,
    model: &str,
    now: f64,
) -> Option<String> {
    if provider.is_empty()
        || !provider
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return None;
    }
    pool.peek(&format!("process://{provider}"), model, now, 0)
}
pub fn expiring(row: &Value, now_ms: u64, skew_ms: Option<u64>) -> bool {
    row["expires_at_ms"]
        .as_u64()
        .is_some_and(|deadline| deadline <= now_ms.saturating_add(skew_ms.unwrap_or(120000)))
}
