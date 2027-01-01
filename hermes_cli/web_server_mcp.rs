//! Dashboard MCP configuration and process-local tracking of authorized sign-ins.
use super::mcp_config::{build_server_config, env_key_for_server};
use crate::tools::mcp::models::mcp_server_enabled;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, LazyLock, Mutex, Weak,
    },
};

/// Header authentication requires an existing local secret reference. A browser
/// must never relay raw credentials through this configuration endpoint.
pub fn normalize_mcp_server_create(
    body: &Value,
    has_local_key: impl FnOnce(&str) -> bool,
) -> Result<(String, Value), String> {
    fn text<'a>(body: &'a Value, key: &str) -> Result<&'a str, String> {
        match &body[key] {
            Value::Null => Ok(""),
            Value::String(s) => Ok(s.trim()),
            _ => Err("expected text configuration".into()),
        }
    }
    let name = text(body, "name")?;
    if name.is_empty() {
        return Err("Server name is required".into());
    }
    let url = text(body, "url")?;
    let command = text(body, "command")?;
    if url.is_empty() == command.is_empty() {
        return Err("Provide exactly one URL or command".into());
    }
    if !body["bearer_token"].is_null() || !body["headers"].is_null() {
        return Err("Use a local credential reference".into());
    }
    let auth = text(body, "auth")?.to_ascii_lowercase();
    let args = match &body["args"] {
        Value::Null => vec![],
        Value::Array(items) if items.iter().all(Value::is_string) => items.clone(),
        _ => return Err("Invalid arguments".into()),
    };
    let mut env = Vec::new();
    if !body["env"].is_null() {
        for (key, value) in body["env"].as_object().ok_or("Invalid environment")? {
            let value = value.as_str().ok_or("Invalid environment value")?;
            env.push(format!("{key}={value}"));
        }
    }
    let raw = if !url.is_empty() {
        if !args.is_empty() || !env.is_empty() {
            return Err("Arguments and environment require stdio".into());
        }
        let mode = match auth.as_str() {
            "" | "none" => "none",
            "oauth" => "oauth",
            "header" => "bearer",
            _ => return Err("Unsupported authentication mode".into()),
        };
        json!({"url":url,"auth":mode})
    } else {
        if !matches!(auth.as_str(), "" | "none") {
            return Err("HTTP authentication is unavailable for stdio".into());
        }
        json!({"mcp_command":command,"args":args,"env":env})
    };
    let config = build_server_config(name, &raw)?;
    if auth == "header" && !has_local_key(&env_key_for_server(name)) {
        return Err("Missing local credential reference".into());
    }
    Ok((name.to_owned(), config))
}

pub fn redact_mcp_env(env: &Value) -> Value {
    let mut masked = json!({});
    for (key, value) in env.as_object().into_iter().flatten() {
        masked[key] = json!(if value.is_null() || value == "" {
            ""
        } else {
            "***"
        });
    }
    masked
}

pub fn mcp_server_summary(
    name: &str,
    cfg: &Value,
    plugin: Option<&str>,
    description: Option<&str>,
) -> Value {
    let url = cfg["url"].as_str().filter(|s| !s.is_empty());
    let command = cfg["command"].as_str().filter(|s| !s.is_empty());
    let transport = if url.is_some() {
        "http"
    } else if command.is_some() {
        "stdio"
    } else {
        "unknown"
    };
    let header = cfg["headers"]
        .as_object()
        .is_some_and(|h| h.keys().any(|k| k.eq_ignore_ascii_case("authorization")));
    let auth = cfg["auth"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or(header.then_some("header"));
    let safe_url = url.map(|u| {
        let base = u.split(['?', '#']).next().unwrap_or_default();
        if base.contains('@') {
            "***"
        } else {
            base
        }
    });
    let args = cfg["args"].as_array().cloned().unwrap_or_default();
    let mut out = json!({
        "name":name, "transport":transport, "url":safe_url, "command":command,
        "args":args, "env":redact_mcp_env(&cfg["env"]), "auth":auth,
        "enabled":mcp_server_enabled(cfg), "tools":cfg["tools"],
        "source":if plugin.is_some() { "plugin" } else { "config" }, "plugin":plugin
    });
    if let Some(text) = description.filter(|s| !s.is_empty()) {
        out["description"] = text.into();
    }
    out
}

type Transactions = HashMap<(PathBuf, String), Weak<Mutex<()>>>;
static TRANSACTIONS: LazyLock<Mutex<Transactions>> = LazyLock::new(Mutex::default);
static PENDING: AtomicUsize = AtomicUsize::new(0);

pub fn pending_oauth_flow_count() -> usize {
    PENDING.load(Ordering::SeqCst)
}

struct Pending;
impl Drop for Pending {
    fn drop(&mut self) {
        PENDING.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Serialize an explicitly authorized host operation per profile and server.
/// No OAuth transport, token exchange or automatic reconnect is performed here.
pub fn with_oauth_transaction<T>(
    home: &Path,
    server: &str,
    authorized: bool,
    local_operation: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    if !authorized || server.trim().is_empty() {
        return Err("Sign-in not authorized".into());
    }
    let home = home.canonicalize().map_err(|_| "Unknown local profile")?;
    PENDING.fetch_add(1, Ordering::SeqCst);
    let _pending = Pending;
    let lock = {
        let mut table = TRANSACTIONS
            .lock()
            .map_err(|_| "Sign-in registry unavailable")?;
        table.retain(|_, lock| lock.strong_count() > 0);
        let slot = table.entry((home, server.to_owned())).or_default();
        let lock = slot.upgrade().unwrap_or_default();
        *slot = Arc::downgrade(&lock);
        lock
    };
    let _guard = lock.lock().map_err(|_| "Sign-in lock unavailable")?;
    local_operation()
}

crate::hermes_cli::config::readers! {
    Cfg {
        url,
        command,
        auth,
        headers,
        args,
        env,
        tools,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Cfg {
        args || [],
        env || {},
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        command,
        url,
    }
}

crate::native::inputs::assign! {
    Out {
        set_description ["description"],
    }
    ServerConfig {
        set_args ["args"],
        set_command ["command"],
        set_env ["env"],
        set_url ["url"],
    }
}

use super::mcp_config::{normalize_mcp_tools_filter, server_configs_with_sources, ConfigHost};
use crate::tools::mcp::{
    models::canonical_digest,
    transport::{sensitive_arguments, valid_name},
};

/// Discovery results and the raw, writable document are kept separate.
pub struct ServerSnapshot {
    pub config: Value,
    pub portable: Value,
    pub owners: Value,
    pub descriptions: Value,
}
impl ServerSnapshot {
    pub fn from_config(config: Value) -> Self {
        Self {
            config,
            portable: json!({}),
            owners: json!({}),
            descriptions: json!({}),
        }
    }
    pub fn resolved(&self, h: &dyn ConfigHost) -> Result<(Value, Value), u16> {
        if !self.config.is_object()
            || self
                .config
                .get("mcp_servers")
                .is_some_and(|v| !v.is_object())
            || !self.portable.is_object()
            || !self.owners.is_object()
        {
            return Err(503);
        }
        Ok(server_configs_with_sources(
            &self.config,
            &self.portable,
            &self.owners,
            h,
        ))
    }
    pub fn list(&self, h: &dyn ConfigHost) -> Result<Value, u16> {
        let (servers, sources) = self.resolved(h)?;
        let mut rows = Vec::new();
        for (name, item) in servers.as_object().into_iter().flatten() {
            if !h.authorized("get", name, &canonical_digest(item)) {
                continue;
            }
            let mut row = mcp_server_summary(
                name,
                item,
                sources[name].as_str(),
                self.descriptions[name].as_str(),
            );
            if sensitive_arguments(&item["args"])
                || row["args"]
                    .as_array()
                    .is_some_and(|args| args.iter().any(|v| !v.is_string()))
            {
                row["args"] = json!(["***"])
            }
            row["tools"] = json!(normalize_mcp_tools_filter(&item["tools"]).ok().flatten());
            rows.push(row)
        }
        rows.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        Ok(json!({"servers":rows}))
    }
}

/// The JSON editor accepts the same transports and reference-only
/// credentials as the add form. It never turns a masked summary into a key.
pub fn checked_server(
    name: &str,
    entry: &Value,
    has_key: impl FnOnce(&str) -> bool,
) -> Result<Value, u16> {
    let fields = entry.as_object().ok_or(400u16)?;
    if !valid_name(name)
        || fields.keys().any(|k| {
            !matches!(
                k.as_str(),
                "url"
                    | "auth"
                    | "headers"
                    | "command"
                    | "args"
                    | "env"
                    | "tools"
                    | "enabled"
                    | "disabled"
                    | "timeout"
                    | "connect_timeout"
            )
        })
    {
        return Err(400);
    }
    if entry["tools"].as_object().is_some_and(|m| {
        m.keys()
            .any(|k| !matches!(k.as_str(), "include" | "exclude"))
    }) {
        return Err(400);
    }
    let mut body = entry.clone();
    body["name"] = json!(name);
    if let Some(headers) = fields.get("headers") {
        let expected = format!("Bearer ${{{}}}", env_key_for_server(name));
        if headers != &json!({"Authorization":expected}) || fields.contains_key("auth") {
            return Err(400);
        }
        body.as_object_mut().unwrap().remove("headers");
        body["auth"] = json!("header")
    }
    let (_, mut result) = normalize_mcp_server_create(&body, has_key).map_err(|_| 400u16)?;
    if fields.contains_key("enabled") && fields.contains_key("disabled") {
        return Err(400);
    }
    if let Some(on) = fields.get("enabled") {
        result["enabled"] = json!(on.as_bool().ok_or(400u16)?)
    } else if let Some(off) = fields.get("disabled") {
        result["enabled"] = json!(!off.as_bool().ok_or(400u16)?)
    }
    for k in ["timeout", "connect_timeout"] {
        if let Some(v) = fields.get(k) {
            if !v.as_f64().is_some_and(|n| n > 0.0 && n.is_finite()) {
                return Err(400);
            }
            result[k] = v.clone()
        }
    }
    if let Some(filter) = normalize_mcp_tools_filter(&entry["tools"]).map_err(|_| 400u16)? {
        result["tools"] = filter
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_bearer_input_and_masks_configured_secrets() {
        let body = json!({"name":"demo","url":"https://example.org","bearer_token":"private"});
        assert!(normalize_mcp_server_create(&body, |_| panic!()).is_err());
        let cfg = json!({"headers":{"Authorization":"private"},"env":{"KEY":"private"}});
        let out = mcp_server_summary("demo", &cfg, None, None);
        assert_eq!(out["auth"], "header");
        assert_eq!(out["env"]["KEY"], "***");
        assert!(!out.to_string().contains("private"));
    }

    #[test]
    fn pending_worker_is_counted_during_authorized_work_only() {
        let root = std::env::temp_dir();
        assert!(with_oauth_transaction::<()>(&root, "demo", false, || panic!()).is_err());
        with_oauth_transaction(&root, "demo", true, || {
            assert!(pending_oauth_flow_count() > 0);
            Ok(())
        })
        .unwrap();
    }
}
