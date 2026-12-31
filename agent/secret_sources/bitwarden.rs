use super::base::{valid_name, ErrorKind, Values};
use serde_json::Value;
pub fn retry_delay(message: &str, attempt: usize) -> Option<u64> {
    if attempt >= 2 {
        return None;
    }
    let lower = message.to_ascii_lowercase();
    let (_, tail) = lower.split_once("try again in ")?;
    let n = tail.find(|c: char| !c.is_ascii_digit())?;
    if !tail[n..].trim_start().starts_with('s') {
        return None;
    }
    Some(tail[..n].parse::<u64>().ok()?.min(5))
}
pub fn project_values(rows: &Value, project: &str) -> Result<Values, ErrorKind> {
    if project.is_empty() {
        return Err(ErrorKind::NotConfigured);
    }
    let mut values = Values::new();
    for row in rows.as_array().ok_or(ErrorKind::InvalidReference)? {
        if row["projectId"] != project {
            continue;
        }
        if let (Some(name), Some(value)) = (row["key"].as_str(), row["value"].as_str()) {
            if valid_name(name) && !value.is_empty() && !value.contains('\0') {
                values.entry(name.into()).or_insert_with(|| value.into());
            }
        }
    }
    if values.is_empty() {
        return Err(ErrorKind::EmptyValue);
    }
    Ok(values)
}

crate::hermes_cli::config::readers! {
    Cfg {
        project_id,
        auto_install => true,
        encrypted_cache,
        cache_ttl_seconds => 300,
        server_url => "",
    }
    EncryptedCfg {
        enabled => false,
        max_stale_seconds => 0,
    }
}

crate::native::failure::named! {
    BitwardenConfigError: ["RuntimeError", "Exception"],
}

pub fn matches_loopback_hosts(value: &str) -> bool {
    matches!(value, "localhost" | "127.0.0.1" | "::1" | "[::1]")
}
