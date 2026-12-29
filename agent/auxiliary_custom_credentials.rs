//! Local, endpoint-scoped credential lookup. No command execution or network access.
use super::auxiliary_openai_url::{loopback, parse_endpoint};
use serde_json::Value;
use sha2::{Digest, Sha256};

fn field<'a>(value: &'a Value, name: &str) -> &'a str {
    value[name].as_str().unwrap_or_default().trim()
}

pub fn valid_endpoint(url: &str) -> bool {
    let Some(parsed) = parse_endpoint(url) else {
        return false;
    };
    !url.contains(['?', '#'])
        && (url.starts_with("https://") || loopback(&parsed.host))
        && !parsed.path.split('/').any(|p| matches!(p, "." | ".."))
        && !matches!(parsed.host.as_str(), "nousresearch.com" | "nousportal.com")
        && !parsed.host.ends_with(".nousresearch.com")
        && !parsed.host.ends_with(".nousportal.com")
}

pub fn custom_entry_for_endpoint<'a>(
    entries: &'a [Value],
    base_url: &str,
    provider: &str,
) -> Option<&'a Value> {
    let url = base_url.trim().trim_end_matches('/');
    if !valid_endpoint(url) {
        return None;
    }
    let mut matching = entries.iter().filter(|e| {
        field(e, "base_url").trim_end_matches('/') == url
            && (provider.is_empty()
                || provider == "custom"
                || [field(e, "provider_key"), field(e, "name")].contains(&provider))
    });
    let found = matching.next()?;
    matching.next().is_none().then_some(found)
}

pub fn declared_custom_key_for_base_url<'a>(
    entries: &'a [Value],
    base_url: &str,
    provider: &str,
) -> Option<&'a str> {
    let key = field(
        custom_entry_for_endpoint(entries, base_url, provider)?,
        "api_key",
    );
    (!matches!(key, "" | "no-key-required")).then_some(key)
}

pub fn declared_custom_credential_identity(
    entry: &Value,
    pool: &[Value],
    scoped_env: &str,
) -> Option<[u8; 32]> {
    if !["api_key", "key_env", "api_key_env", "key_cmd"]
        .iter()
        .any(|name| !field(entry, name).is_empty())
    {
        return None;
    }
    let mut hash = Sha256::new();
    let mut append = |part: &str| {
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part.as_bytes());
    };
    for key in [
        "base_url",
        "provider_key",
        "name",
        "api_key",
        "key_env",
        "api_key_env",
        "key_cmd",
    ] {
        append(field(entry, key));
    }
    append(scoped_env);
    let mut rows: Vec<_> = pool
        .iter()
        .filter(|r| r.is_object())
        .map(|r| (field(r, "id"), field(r, "access_token")))
        .collect();
    rows.sort_unstable();
    for (id, token) in rows {
        append(id);
        append(token);
    }
    Some(hash.finalize().into())
}

pub fn entry_pool_key<'a>(
    scoped_pool: &'a [Value],
    current: Option<&str>,
    eligible: impl Fn(&Value) -> bool,
) -> Option<&'a str> {
    let mut first = None;
    for row in scoped_pool.iter().filter(|r| eligible(r)) {
        if let Some(key) = ["runtime_api_key", "access_token"]
            .into_iter()
            .map(|k| field(row, k))
            .find(|s| !s.is_empty())
        {
            if Some(key) == current {
                return Some(key);
            }
            first.get_or_insert(key);
        }
    }
    first
}

pub fn fast_catalog_provider<'a>(
    entries: &'a [Value],
    base_url: &str,
    main: &'a str,
    requested: &str,
    known: impl Fn(&str) -> bool,
) -> &'a str {
    if main != "custom" || matches!(requested, "" | "custom") {
        return main;
    }
    custom_entry_for_endpoint(entries, base_url, requested)
        .map(|row| field(row, "provider_key"))
        .filter(|k| !k.is_empty() && !known(k))
        .unwrap_or(main)
}
