//! Pure validation. No environment resolution, authentication, installation or discovery.
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
pub const CONNECTOR_ACTIONS: &[&str] = &["display", "status", "connect", "reconnect", "rename"];
pub const MCP_ACTIONS: &[&str] = &["install", "enable", "disable", "remove", "authorize"];
pub const STATUS_KINDS: &[&str] = &["all", "hosted", "mcp"];
pub const STATUS_STATES: &[&str] = &[
    "connected",
    "needs_auth",
    "disabled",
    "error",
    "not_connected",
];
const INSTALL: &[&str] = &[
    "url", "command", "args", "cwd", "headers", "env", "env_keys", "auth",
];
#[derive(Default, Clone, PartialEq, Eq)]
pub struct HostedTarget {
    pub name: String,
    pub alias: Option<String>,
    pub to: Option<String>,
}
#[derive(Default, Clone, PartialEq, Eq)]
pub struct McpTarget {
    pub name: String,
    pub url: Option<String>,
    pub command: Option<String>,
    pub args: Vec<String>,
    pub cwd: Option<String>,
    pub headers: BTreeMap<String, String>,
    pub env: BTreeMap<String, String>,
    pub env_keys: Vec<String>,
    pub auth: Option<String>,
}
impl McpTarget {
    pub fn has_install_spec(&self) -> bool {
        self.url.is_some()
            || self.command.is_some()
            || !self.args.is_empty()
            || self.cwd.is_some()
            || !self.headers.is_empty()
            || !self.env.is_empty()
            || !self.env_keys.is_empty()
            || self.auth.is_some()
    }
    pub fn to_server_config(&self) -> Value {
        if !self.headers.is_empty()
            || !self.env.is_empty()
            || !self.env_keys.is_empty()
            || self.auth.as_deref().is_some_and(|s| s != "none")
        {
            return Value::Null;
        }
        if let Some(url) = &self.url {
            return json!({"url":url});
        }
        let mut cfg = json!({"command":self.command.as_deref().unwrap_or("")});
        if !self.args.is_empty() {
            cfg["args"] = json!(self.args);
        }
        if let Some(cwd) = &self.cwd {
            cfg["cwd"] = json!(cwd);
        }
        cfg
    }
}
pub struct StatusFilter {
    pub kind: String,
    pub state: Option<String>,
    pub query: Option<String>,
}
impl Default for StatusFilter {
    fn default() -> Self {
        Self {
            kind: "all".into(),
            state: None,
            query: None,
        }
    }
}
fn slug(s: &str, max: usize, underscore: bool) -> bool {
    s.len() <= max
        && s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && s.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || underscore && b == b'_'
        })
}
pub fn valid_alias(s: &str) -> bool {
    slug(s, 32, false)
}
pub fn valid_mcp_name(s: &str) -> bool {
    slug(s, 64, true)
}
pub fn valid_env_key(s: &str) -> bool {
    (1..=128).contains(&s.len())
        && !s.as_bytes()[0].is_ascii_digit()
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}
fn field(v: &Value, k: &str) -> Result<Option<String>, &'static str> {
    if v[k].is_null() {
        return Ok(None);
    }
    let s = v[k].as_str().ok_or("expected string")?.trim();
    if s.chars().any(char::is_control) {
        return Err("invalid control character");
    }
    Ok((!s.is_empty()).then(|| s.into()))
}
fn strings(v: &Value) -> Result<Vec<String>, &'static str> {
    if v.is_null() {
        return Ok(vec![]);
    }
    v.as_array()
        .ok_or("expected list")?
        .iter()
        .map(|s| {
            s.as_str()
                .filter(|s| !s.chars().any(char::is_control))
                .map(String::from)
                .ok_or("expected string")
        })
        .collect()
}
fn pairs(v: &Value) -> Result<BTreeMap<String, String>, &'static str> {
    if v.is_null() {
        return Ok(Default::default());
    }
    let mut out = BTreeMap::new();
    for (k, v) in v.as_object().ok_or("expected object")? {
        let s = v.as_str().ok_or("expected string")?;
        if k.trim().is_empty()
            || k.chars().chain(s.chars()).any(char::is_control)
            || out.insert(k.trim().into(), s.into()).is_some()
        {
            return Err("invalid mapping");
        }
    }
    Ok(out)
}
pub fn normalize_targets(raw: &Value) -> Result<(Vec<HostedTarget>, Vec<McpTarget>), &'static str> {
    let mut hosted = vec![];
    let mut servers = vec![];
    let mut seen = BTreeSet::new();
    if raw.is_null() {
        return Ok((hosted, servers));
    }
    for item in raw
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(raw))
    {
        let name = if let Some(s) = item.as_str() {
            s.trim().to_owned()
        } else {
            field(item, "name")?.ok_or("target name missing")?
        };
        if name.is_empty() || name.chars().any(char::is_control) {
            return Err("invalid target name");
        }
        let fields = item.as_object();
        if fields.is_some_and(|o| {
            o.keys().any(|k| {
                !matches!(k.as_str(), "name" | "mcp" | "alias" | "to")
                    && !INSTALL.contains(&k.as_str())
            })
        }) {
            return Err("unknown target field");
        }
        if item.get("mcp").is_some_and(|v| !v.is_boolean()) {
            return Err("mcp must be boolean");
        }
        if item["mcp"] == true {
            if item.get("alias").is_some() || item.get("to").is_some() {
                return Err("aliases apply only to hosted targets");
            }
            let mut env_keys = vec![];
            for key in strings(&item["env_keys"])? {
                let key = key.trim().to_string();
                if !key.is_empty() && !env_keys.contains(&key) {
                    env_keys.push(key);
                }
            }
            let t = McpTarget {
                name,
                url: field(item, "url")?,
                command: field(item, "command")?,
                args: strings(&item["args"])?,
                cwd: field(item, "cwd")?,
                headers: pairs(&item["headers"])?,
                env: pairs(&item["env"])?,
                env_keys,
                auth: field(item, "auth")?.map(|s| s.to_ascii_lowercase()),
            };
            if !t.headers.is_empty() || !t.env.is_empty() || !t.env_keys.is_empty() {
                return Err("credential or environment forwarding disabled");
            }
            if seen.insert(t.name.to_lowercase()) {
                servers.push(t);
            }
        } else {
            if INSTALL.iter().any(|k| item.get(*k).is_some()) {
                return Err("install options require an MCP target");
            }
            let t = HostedTarget {
                name: name.to_lowercase(),
                alias: field(item, "alias")?,
                to: field(item, "to")?,
            };
            if !hosted
                .iter()
                .any(|p: &HostedTarget| p.name == t.name && p.alias == t.alias)
            {
                hosted.push(t);
            }
        }
    }
    Ok((hosted, servers))
}
pub fn parse_status_filter(v: &Value) -> Result<StatusFilter, &'static str> {
    let norm = |k: &str| field(v, k).map(|opt| opt.map(|s| s.to_lowercase()));
    let kind = norm("kind")?.unwrap_or_else(|| "all".into());
    let state = norm("state")?;
    if !STATUS_KINDS.contains(&kind.as_str())
        || state
            .as_deref()
            .is_some_and(|s| !STATUS_STATES.contains(&s))
    {
        return Err("unsupported status kind or state");
    }
    Ok(StatusFilter {
        kind,
        state,
        query: norm("query")?,
    })
}
pub fn status_query_matches(query: Option<&str>, fields: &[&str]) -> bool {
    let Some(query) = query.filter(|s| !s.is_empty()) else {
        return true;
    };
    let needle = query.to_lowercase();
    let sep = |c: char| c.is_whitespace() || c == '_' || c == '-';
    let parts: Vec<_> = needle.split(sep).filter(|s| !s.is_empty()).collect();
    fields.iter().any(|s| {
        let s = s.to_lowercase();
        if parts.is_empty() {
            return s.contains(&needle);
        }
        let flat = s.replace(sep, "");
        parts.iter().all(|p| flat.contains(*p))
    })
}
pub fn env_var_refs<'a>(values: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut out = vec![];
    for s in values {
        for tail in s.split("\u{24}{").skip(1) {
            let Some((expr, _)) = tail.split_once('}') else {
                continue;
            };
            let key = expr.split(':').next().unwrap_or("").trim();
            if valid_env_key(key)
                && !matches!(
                    key.to_ascii_uppercase().as_str(),
                    "PATH"
                        | "HOME"
                        | "USER"
                        | "TMP"
                        | "TEMP"
                        | "SHELL"
                        | "SYSTEMROOT"
                        | "USERPROFILE"
                        | "LANG"
                        | "PWD"
                )
                && !key.starts_with("AMATERAS_")
                && !out.iter().any(|s| s == key)
            {
                out.push(key.into());
            }
        }
    }
    out
}
pub fn validate_mcp_install_target(t: &McpTarget) -> Result<(), &'static str> {
    if !valid_mcp_name(&t.name) || t.url.is_some() == t.command.is_some() {
        return Err("expected valid MCP name and exactly one transport");
    }
    if t.cwd.is_some() {
        return Err("unsupported working directory");
    }
    if t.url.is_some() && !t.args.is_empty() {
        return Err("remote server cannot take local options");
    }
    if t.command.iter().chain(&t.args).any(|s| {
        s.to_ascii_lowercase()
            .split(|c: char| c.is_whitespace() || "/\\'\"".contains(c))
            .any(|p| p.split('@').next() == Some("mcp-remote"))
    }) {
        return Err("use direct MCP URL");
    }
    let cfg = t.to_server_config();
    if cfg.is_null() {
        return Err("authentication relay disabled");
    }
    if let Some(url) = &t.url {
        crate::tools::mcp::errors::validate_remote_mcp_url(&t.name, url)?;
    }
    crate::tools::mcp::transport::Endpoint::parse(&t.name, &cfg).map(|_| ())
}
pub fn validate_action(
    action: &str,
    managed: &[HostedTarget],
    mcp: &[McpTarget],
) -> Result<(), &'static str> {
    if !MCP_ACTIONS.contains(&action) && !CONNECTOR_ACTIONS.contains(&action) {
        return Err("unknown connector action");
    }
    if MCP_ACTIONS.contains(&action) {
        if mcp.is_empty() || !managed.is_empty() {
            return Err("MCP targets required");
        }
    } else if action != "status" && !mcp.is_empty() {
        return Err("hosted targets required");
    }
    for t in mcp {
        if action == "install" {
            validate_mcp_install_target(t)?;
        } else if t.has_install_spec() {
            return Err("install fields not allowed");
        }
    }
    if action == "rename" {
        if managed.len() != 1
            || managed[0].alias.as_deref().is_none_or(str::is_empty)
            || !managed[0].to.as_deref().is_some_and(valid_alias)
        {
            return Err("rename needs a single alias and valid new name");
        }
        return Ok(());
    }
    for t in managed {
        if t.to.is_some() {
            return Err("new alias requires rename");
        }
        if let Some(alias) = &t.alias {
            if action == "display"
                || managed.len() != 1
                || action != "reconnect" && !valid_alias(alias)
            {
                return Err("invalid connector alias");
            }
        }
    }
    Ok(())
}
crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    HostedTarget {
        name,
        alias => null,
        to => null,
    }
}

crate::native::records::record! {
    McpTarget {
        name,
        url => null,
        command => null,
        args => [],
        cwd => null,
        headers [pairs] => [],
        env [pairs] => [],
        env_keys => [],
        auth => null,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    StatusFilter {
        kind => "all",
        state => null,
        query => null,
    }
}

pub fn matches_mcp_auth_modes(value: &str) -> bool {
    matches!(value, "oauth" | "none")
}

pub fn matches_shells(value: &str) -> bool {
    matches!(
        value,
        "sh" | "bash" | "zsh" | "dash" | "ksh" | "cmd" | "powershell" | "pwsh"
    )
}

pub fn matches_loopback_hosts(value: &str) -> bool {
    matches!(value, "127.0.0.1" | "localhost" | "::1")
}

pub const ORDERED_LITERAL_SECRET_PREFIXES: &[&str] = &[
    "sk-",
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "github_pat_",
    "xoxb-",
    "xoxp-",
    "AIza",
    "AKIA",
];

crate::native::patterns::compiled!(QUERY_SEPARATORS_PATTERN, r#"[\s_-]+"#);

crate::native::patterns::compiled!(
    SHELL_SCRIPT_FLAG_PATTERN,
    r#"(?i)\A(?:(?:-[a-z]*c|/c|-command))\z"#
);

crate::native::inputs::fields! {
    Args {
        kind || "all",
        query,
        state,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Item {
        alias,
        args,
        connector => "",
        env,
        mcp => false,
        name || "",
        to,
    }
}

crate::native::inputs::required! {
    Item {
        alias,
        to,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Item {
        alias ["alias"],
        to ["to"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Item {
        env_keys,
    }
}

crate::native::inputs::assign! {
    Cfg {
        set_args ["args"],
        set_cwd ["cwd"],
        set_env ["env"],
    }
}

crate::native::inputs::normalized! {
    Args {
        kind_strip_lower ["kind"] trim_lower true true => "all",
    }
    Item {
        connector_lower ["connector"] lower true false => "",
        name_strip ["name"] trim true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn aliases_and_secrets() {
        let (t, m) = normalize_targets(&json!(["Slack", "slack"])).unwrap();
        assert_eq!(t.len(), 1);
        assert!(validate_action("rename", &t, &m).is_err());
        assert!(normalize_targets(
            &json!({"name":"a","mcp":true,"headers":{"Authorization":"untrusted"}})
        )
        .is_err());
        assert!(!valid_alias("a_b"));
        assert!(valid_mcp_name("a_b"));
        assert!(status_query_matches(Some("chat google"), &["google-chat"]));
    }
}
