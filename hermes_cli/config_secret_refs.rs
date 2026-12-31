//! Credential references. These helpers neither fetch nor publish credentials.
use super::config_secret_display::redact_config_value;
use serde_json::Value;
use sha2::{Digest, Sha256};

pub fn is_sensitive_key(key: &str) -> bool {
    let leaf = key
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
        .replace('-', "_");
    matches!(
        leaf.as_str(),
        "api_key"
            | "apikey"
            | "key"
            | "token"
            | "secret"
            | "password"
            | "passwd"
            | "passphrase"
            | "authorization"
            | "private_key"
            | "bearer"
            | "jwt"
            | "cookie"
            | "set_cookie"
            | "aws_bearer_token_bedrock"
            | "proxy_authorization"
    ) || [
        "_key",
        "_token",
        "_secret",
        "_password",
        "_passwd",
        "_passphrase",
    ]
    .iter()
    .any(|s| leaf.ends_with(s))
        || (leaf.starts_with("terminal_ssh")
            && !["_url", "_host", "_user", "_id", "_domain", "_scheme"]
                .iter()
                .any(|s| leaf.ends_with(s)))
}

pub fn is_env_reference(value: &str) -> bool {
    value
        .trim()
        .strip_prefix("${")
        .and_then(|s| s.strip_suffix('}'))
        .is_some_and(|s| !s.is_empty() && !s.contains('}'))
}

pub fn masked_display_value(key: &str, value: &Value) -> Value {
    if is_sensitive_key(key) && !value.is_null() && value != "" {
        if let Some(v) = value.as_str().filter(|v| is_env_reference(v)) {
            if super::config_env_routing::valid_name(&v.trim()[2..v.trim().len() - 1]) {
                return value.clone();
            }
        }
        return Value::from("***");
    }
    redact_config_value(value, &is_sensitive_key, &|_| "***".into())
}

fn digest(text: &str) -> String {
    format!("{:X}", Sha256::digest(text.as_bytes()))[..8].to_string()
}

fn slug(s: &str, keep: bool) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in s.to_uppercase().chars() {
        if c.is_ascii_alphanumeric() || (keep && c == '_') {
            out.push(c);
            gap = false;
        } else if !gap {
            out.push('_');
            gap = true;
        }
    }
    if keep {
        out
    } else {
        out.trim_matches('_').to_string()
    }
}

pub fn model_api_key_env() -> &'static str {
    "AMATERAS_MODEL_API_KEY"
}

pub fn aux_api_key_env(task: &str) -> String {
    if task == "delegation" {
        return "AMATERAS_DELEGATION_API_KEY".into();
    }
    let mut key = slug(task, true);
    if task.is_empty()
        || !task
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    {
        key.push_str(&format!("_{}", digest(task)));
    }
    format!("AUXILIARY_{key}_API_KEY")
}

pub fn provider_name_key_env(name: &str) -> String {
    let name_slug = slug(name, false);
    let token = if name_slug.is_empty() {
        "CUSTOM"
    } else {
        &name_slug
    };
    format!("AMATERAS_PROVIDER_{token}_{}_API_KEY", digest(name))
}

fn endpoint(url: &str) -> Option<(String, String)> {
    let (scheme, rest) = url.trim().split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    let default = match scheme.as_str() {
        "https" => 443,
        "http" => 80,
        _ => return None,
    };
    let base = rest.split(['?', '#']).next()?;
    let (authority, path) = base.split_once('/').unwrap_or((base, ""));
    if authority.contains('@')
        || authority.is_empty()
        || base.contains('\\')
        || base.chars().any(char::is_whitespace)
    {
        return None;
    }
    let (host, suffix) = if let Some(ip) = authority.strip_prefix('[') {
        ip.split_once(']')?
    } else {
        authority.split_at(authority.find(':').unwrap_or(authority.len()))
    };
    if host.is_empty() {
        return None;
    }
    let mut identity = host.to_ascii_lowercase();
    let port = if suffix.is_empty() {
        default
    } else {
        let n = suffix.strip_prefix(':')?.parse::<u16>().ok()?;
        if n == 0 {
            return None;
        }
        identity.push_str(&format!("_{n}"));
        n
    };
    let mut canonical = format!("{scheme}://{}:{port}", host.to_ascii_lowercase());
    let path = path.trim_end_matches('/');
    if !path.is_empty() {
        canonical.push('/');
        canonical.push_str(path);
        if !path.eq_ignore_ascii_case("v1") {
            identity.push_str(&format!("_{path}"));
        }
    }
    identity.push_str(&format!("_{}", digest(&canonical)));
    Some((canonical, identity))
}

pub fn endpoint_identity(url: &str) -> String {
    endpoint(url).map(|v| v.1).unwrap_or_default()
}

pub fn endpoint_api_key_env(url: &str) -> String {
    let identity = endpoint_identity(url);
    if identity.is_empty() {
        return model_api_key_env().into();
    }
    format!("AMATERAS_CUSTOM_{}_API_KEY", slug(&identity, false))
}

fn blocks(config: &Value) -> Vec<&Value> {
    let mut result = vec![&config["model"], &config["delegation"]];
    for section in ["auxiliary", "providers"] {
        if let Some(obj) = config[section].as_object() {
            result.extend(obj.values());
        }
    }
    for section in ["custom_providers", "fallback_providers", "fallback_model"] {
        if let Some(rows) = config[section].as_array() {
            result.extend(rows);
        } else {
            result.push(&config[section]);
        }
    }
    result.retain(|v| v.is_object());
    result
}

fn base_url(block: &Value) -> &str {
    ["base_url", "url", "api"]
        .iter()
        .filter_map(|&k| block[k].as_str())
        .map(str::trim)
        .find(|s| !s.is_empty())
        .unwrap_or("")
}

pub fn env_reference_owners<'a>(cfg: &'a Value, name: &str) -> Vec<&'a Value> {
    let reference = format!("${{{name}}}");
    blocks(cfg)
        .into_iter()
        .filter(|v| {
            v["key_env"] == name
                || v["api_key_env"] == name
                || v["api_key"].as_str().map(str::trim) == Some(reference.as_str())
        })
        .collect()
}

pub fn env_still_referenced(cfg: &Value, name: &str, stored: Option<&str>) -> bool {
    !env_reference_owners(cfg, name).is_empty()
        || stored.filter(|s| !s.is_empty()).is_some_and(|s| {
            blocks(cfg)
                .iter()
                .any(|b| b["api_key"].as_str().map(str::trim) == Some(s))
        })
}

pub fn other_endpoint_reads(cfg: &Value, name: &str, url: &str) -> bool {
    let Some((canonical, _)) = endpoint(url) else {
        return true;
    };
    env_reference_owners(cfg, name).iter().any(|v| {
        let other = base_url(v);
        !other.is_empty() && endpoint(other).is_none_or(|e| e.0 != canonical)
    })
}

pub fn config_path_api_key_env(key: &str, cfg: &Value) -> Option<String> {
    let head = key.strip_suffix(".api_key")?;
    if head == "model" {
        return Some(model_api_key_env().into());
    }
    if head == "delegation" {
        return Some(aux_api_key_env(head));
    }
    let (kind, name) = head.split_once('.')?;
    if name.is_empty() || (name.contains('.') && cfg[kind].get(name).is_none()) {
        return None;
    }
    match kind {
        "auxiliary" => Some(aux_api_key_env(name)),
        "providers" => Some(provider_name_key_env(name)),
        "custom_providers" => {
            let block = &cfg[kind][name.parse::<usize>().ok()?];
            let url = base_url(block);
            if !url.is_empty() {
                endpoint(url)?;
                return Some(endpoint_api_key_env(url));
            }
            let fallback = format!("{kind}_{name}");
            Some(provider_name_key_env(
                block["name"]
                    .as_str()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .unwrap_or(&fallback),
            ))
        }
        _ => None,
    }
}

crate::hermes_cli::config::readers! {
    Cfg {
        model,
        delegation,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn endpoint_isolation() {
        let cfg = json!({"model":{"key_env":"PRIVATE_KEY","base_url":"https://a.test/v1"}});
        assert!(!other_endpoint_reads(
            &cfg,
            "PRIVATE_KEY",
            "HTTPS://A.TEST:443/v1/"
        ));
        assert!(other_endpoint_reads(
            &cfg,
            "PRIVATE_KEY",
            "https://a.test/V1"
        ));
        assert_ne!(aux_api_key_env("abc_x"), aux_api_key_env("abc-x"));
        assert_eq!(endpoint_identity("https://user@a.test"), "");
    }

    #[test]
    fn masked_leaves() {
        assert!(is_sensitive_key("X-API-Key"));
        assert!(!is_sensitive_key("token_count"));
        assert_eq!(masked_display_value("password", &json!("value")), "***");
        assert_eq!(masked_display_value("token", &json!("${REF}")), "${REF}");
    }
}
