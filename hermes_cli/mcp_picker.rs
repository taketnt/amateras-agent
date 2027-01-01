//! Host-rendered MCP selection. Snapshots contain no bearer headers or argument strings.
use super::mcp_security::validate_mcp_server_entry;
use crate::tools::{
    ansi_strip::strip_ansi,
    mcp::{
        models::{canonical_digest, mcp_server_enabled, sanitize_error, ToolFilterPolicy},
        policy::valid_identifier,
        schema::matches_name_filter,
    },
};
use serde_json::{json, Value};
use std::collections::BTreeSet;

fn shorten(s: &str, width: usize) -> String {
    if s.chars().count() > width {
        format!(
            "{}…",
            s.chars()
                .take(width.saturating_sub(1).max(1))
                .collect::<String>()
        )
    } else {
        s.into()
    }
}
pub fn sanitize_display_text(text: &str, max: Option<usize>) -> String {
    let clean = strip_ansi(text);
    let line:String=clean.split(['\n','\r','\x0b','\x0c','\x1c','\x1d','\x1e','\u{85}','\u{2028}','\u{2029}']).next().unwrap_or_default()
        .chars().filter(|c|!c.is_control()&&!matches!(*c as u32,0xad|0x600..=0x605|0x61c|0x6dd|0x70f|0x890..=0x891|0x8e2|0x180e|0x200b..=0x200f|0x202a..=0x202e|0x2060..=0x206f|0xfeff|0xfff9..=0xfffb|0x110bd|0x110cd|0x13430..=0x1343f|0x1bca0..=0x1bca3|0x1d173..=0x1d17a|0xe0001|0xe0020..=0xe007f)).collect();
    shorten(line.trim(), max.unwrap_or(usize::MAX))
}
pub fn format_padded_column(text: &str, width: usize) -> String {
    format!("{:<width$}", shorten(text, width))
}
#[derive(Clone)]
pub struct PickerTool {
    pub name: String,
    pub display_name: String,
    pub description: String,
    pub enabled: bool,
    pub destructive: bool,
}
#[derive(Clone)]
pub struct PickerServer {
    pub name: String,
    pub transport: &'static str,
    pub target: String,
    pub status: &'static str,
    pub plugin: Option<String>,
    pub auth_mode: &'static str,
    pub enabled: bool,
    pub tool_count: usize,
    pub has_tokens: bool,
    revision: String,
    timeout: f64,
    blocked: bool,
}
impl PickerServer {
    pub fn display_title(&self) -> String {
        let title = self.plugin.as_ref().map_or_else(
            || self.name.clone(),
            |p| format!("plugin:{p}:{}", self.name),
        );
        sanitize_display_text(&title, Some(48))
    }
    pub fn detail(&self) -> String {
        let target = if self.transport == "http" {
            "URL:"
        } else {
            "Command:"
        };
        let mut out = format!(
            "Status:  {}\n{target:<8} {}",
            status_display(self.status).0,
            self.target
        );
        if let Some(p) = &self.plugin {
            out.push_str(&format!(
                "\nPlugin:  {}",
                sanitize_display_text(p, Some(48))
            ))
        }
        out
    }
}
pub fn derive_status(enabled: bool, row: &Value, tokens: bool, explicit: bool) -> &'static str {
    if !enabled {
        return "disabled";
    }
    if row["needs_auth"] == true {
        return "auth_required";
    }
    if row["connected"] == true {
        return "connected";
    }
    let s = row["status"]
        .as_str()
        .unwrap_or_default()
        .to_ascii_lowercase();
    for (key, status) in [
        ("park", "parked"),
        ("fail", "failed"),
        ("error", "failed"),
        ("connect", "connecting"),
        ("lazy", "lazy"),
        ("config", "configured"),
    ] {
        if s.contains(key) {
            return status;
        }
    }
    if explicit && !tokens {
        "auth_required"
    } else {
        "configured"
    }
}
pub fn status_display(status: &str) -> (&'static str, &'static str) {
    match status {
        "connected" => ("● connected", "green"),
        "configured" => ("◦ configured", "dim"),
        "connecting" => ("◐ connecting", "yellow"),
        "lazy" => ("◦ lazy", "dim"),
        "auth_required" => ("⚠ needs sign-in", "yellow"),
        "parked" => ("⏸ parked", "yellow"),
        "disabled" => ("○ disabled", "dim"),
        _ => ("✖ failed", "red"),
    }
}
pub fn server_actions(s: &PickerServer) -> Vec<(&'static str, String)> {
    let mut result = vec![];
    if s.blocked {
        if s.enabled {
            result.push(("disable", "Disable".into()))
        }
    } else if !s.enabled {
        result.push(("enable", "Enable".into()))
    } else if s.status == "auth_required" {
        result.extend([
            ("authenticate", "Authenticate".into()),
            ("disable", "Disable".into()),
        ])
    } else if matches!(s.status, "parked" | "failed") {
        result.push(("reconnect", "Reconnect".into()));
        if s.auth_mode == "oauth" {
            result.push(("authenticate", "Authenticate".into()))
        }
        result.push(("disable", "Disable".into()));
    } else {
        let label = if s.status == "connected" && s.tool_count > 0 {
            format!("View tools ({} live)", s.tool_count)
        } else {
            "View tools".into()
        };
        result.extend([
            ("tools", label),
            ("reconnect", "Reconnect".into()),
            ("disable", "Disable".into()),
        ]);
        if s.auth_mode == "oauth" {
            result.push(if s.has_tokens {
                ("deauthenticate", "Deauthenticate".into())
            } else {
                ("authenticate", "Authenticate".into())
            })
        }
    }
    result.push(("back", "Back".into()));
    result
}
fn public_target(cfg: &Value) -> String {
    let target = if let Some(url) = cfg["url"].as_str().filter(|s| !s.is_empty()) {
        match url.split_once("://") {
            Some((scheme, body)) if matches!(scheme, "http" | "https") && !body.contains('\\') => {
                let host = body
                    .split(['/', '?', '#'])
                    .next()
                    .unwrap_or_default()
                    .rsplit('@')
                    .next()
                    .unwrap_or_default();
                format!("{scheme}://{host}")
            }
            _ => "[REDACTED]".to_owned(),
        }
    } else {
        sanitize_error(
            cfg["command"]
                .as_str()
                .unwrap_or_default()
                .split_whitespace()
                .next()
                .unwrap_or_default(),
        )
    };
    sanitize_display_text(&target, Some(96))
}
pub fn load_picker_servers(
    config: &Value,
    plugins: &Value,
    runtime: &[Value],
    tokens: &BTreeSet<String>,
) -> Vec<PickerServer> {
    let mut items = Vec::new();
    for (name, cfg) in config.as_object().into_iter().flatten() {
        let row = runtime
            .iter()
            .find(|r| r["name"] == name.as_str())
            .unwrap_or(&Value::Null);
        let http = cfg["url"].as_str().is_some_and(|s| !s.is_empty());
        let headers = cfg["headers"].as_object().is_some_and(|s| !s.is_empty());
        let explicit = cfg["auth"]
            .as_str()
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("oauth"));
        let auth_mode = if explicit || http && !headers {
            "oauth"
        } else if headers {
            "bearer"
        } else {
            "none"
        };
        let has_tokens = auth_mode == "oauth" && tokens.contains(name);
        let enabled = mcp_server_enabled(cfg);
        let blocked = !valid_identifier(name) || !validate_mcp_server_entry(name, cfg).is_empty();
        let timeout = cfg["connect_timeout"]
            .as_f64()
            .or_else(|| cfg["connect_timeout"].as_str()?.parse().ok())
            .filter(|n| n.is_finite())
            .unwrap_or(30.)
            .max(1.)
            + 10.;
        items.push(PickerServer {
            name: name.clone(),
            transport: if http { "http" } else { "stdio" },
            target: public_target(cfg),
            status: if blocked && enabled {
                "failed"
            } else {
                derive_status(enabled, row, has_tokens, explicit)
            },
            plugin: plugins[name].as_str().map(str::to_owned),
            auth_mode,
            enabled,
            has_tokens,
            tool_count: row["tools"].as_u64().unwrap_or_default() as usize,
            revision: canonical_digest(cfg),
            timeout,
            blocked,
        });
    }
    items.sort_by(|a, b| a.name.cmp(&b.name));
    items
}
pub type RadioRow = Vec<(String, Option<&'static str>)>;
pub fn build_server_radio_rows(servers: &[PickerServer]) -> (Vec<RadioRow>, Vec<String>) {
    let width = (servers
        .iter()
        .map(|s| s.display_title().chars().count())
        .max()
        .unwrap_or(0)
        + 2)
    .clamp(18, 36);
    servers
        .iter()
        .map(|s| {
            let title = s.display_title();
            let (text, style) = status_display(s.status);
            let count = if s.status == "connected" && s.tool_count > 0 {
                format!("  {} tools", s.tool_count)
            } else {
                String::new()
            };
            (
                vec![
                    (format!("{} ", format_padded_column(&title, width)), None),
                    (format_padded_column(text, 16), Some(style)),
                    (count, Some("dim")),
                ],
                format!("{title} {text} {}", s.target),
            )
        })
        .unzip()
}
pub fn load_server_tools(cfg: &Value, result: &Value) -> Result<Vec<PickerTool>, String> {
    if result["ok"] != true {
        return Err("Could not read MCP tools".into());
    }
    let policy = ToolFilterPolicy::from_raw(&cfg["tools"]);
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for entry in result["tools"].as_array().into_iter().flatten() {
        let Some(name) = entry["name"].as_str().filter(|v| !v.is_empty()) else {
            continue;
        };
        if !valid_identifier(name) || !seen.insert(name) {
            return Err("Invalid or duplicate MCP tool name".into());
        }
        out.push(PickerTool {
            name: name.to_owned(),
            display_name: sanitize_display_text(name, Some(36)),
            description: sanitize_display_text(
                entry["description"].as_str().unwrap_or_default(),
                Some(64),
            ),
            enabled: policy.allows(name),
            destructive: entry["annotations"]["destructiveHint"] == true,
        });
    }
    Ok(out)
}
pub fn tool_selection(
    cfg: &Value,
    tools: &[PickerTool],
    chosen: &BTreeSet<usize>,
) -> Result<Value, String> {
    if tools.is_empty() || chosen.iter().any(|n| *n >= tools.len()) {
        return Err("Invalid tool selection".into());
    }
    let mut filter = cfg["tools"].as_object().cloned().unwrap_or_default();
    let excluded: Vec<String> = filter
        .get("exclude")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let exclude_mode = !excluded.is_empty() && !filter.get("include").is_some_and(Value::is_array);
    filter.remove("include");
    filter.remove("exclude");
    if exclude_mode {
        let (mut glob, literal): (Vec<_>, Vec<_>) = excluded
            .iter()
            .cloned()
            .partition(|s| s.contains(['*', '?', '[']));
        let mut literal: BTreeSet<_> = literal.into_iter().collect();
        for (i, t) in tools.iter().enumerate() {
            if chosen.contains(&i) {
                literal.remove(&t.name);
            } else if !matches_name_filter(&t.name, &excluded) {
                literal.insert(t.name.clone());
            }
        }
        glob.extend(literal);
        if !glob.is_empty() {
            filter.insert("exclude".into(), json!(glob));
        }
    } else if chosen.len() != tools.len() {
        filter.insert(
            "include".into(),
            json!(chosen.iter().map(|i| &tools[*i].name).collect::<Vec<_>>()),
        );
    }
    Ok(Value::Object(filter))
}
/// Implementations must recheck the revision and operation approval at commit time.
/// Authentication stays local to the host. No tokens pass through this interface.
pub trait PickerHost {
    fn authorized(&mut self, server: &str, revision: &str, action: &str, request: &Value) -> bool;
    fn execute(
        &mut self,
        server: &str,
        revision: &str,
        action: &str,
        request: &Value,
    ) -> Result<Value, String>;
    fn reload(&mut self);
}
pub fn execute_server_action(
    host: &mut impl PickerHost,
    server: &PickerServer,
    action: &str,
) -> Result<Value, String> {
    if action == "back" || !server_actions(server).iter().any(|(k, _)| *k == action) {
        return Err("Unavailable MCP action".into());
    }
    let request = match action {
        "tools" => json!({"timeout":server.timeout}),
        "authenticate" => json!({"persist_config":server.plugin.is_none()}),
        _ => json!({}),
    };
    if !valid_identifier(&server.name)
        || !host.authorized(&server.name, &server.revision, action, &request)
    {
        return Err("MCP approval required".into());
    }
    let result = host
        .execute(&server.name, &server.revision, action, &request)
        .map_err(|_| "MCP action failed")?;
    if action == "tools" {
        return Ok(result);
    }
    host.reload();
    Ok(Value::Null)
}
pub fn persist_tool_selection(
    host: &mut impl PickerHost,
    server: &PickerServer,
    cfg: &Value,
    tools: &[PickerTool],
    chosen: &BTreeSet<usize>,
) -> Result<String, String> {
    if server.blocked || !server.enabled || canonical_digest(cfg) != server.revision {
        return Err("MCP configuration changed".into());
    }
    let (filter, shadowed) = super::tools_config_mcp::apply_mcp_checklist(cfg, tools, chosen)?;
    let request = json!({"include":filter["include"],"exclude":filter["exclude"]});
    if !host.authorized(&server.name, &server.revision, "save_tools", &request) {
        return Err("MCP approval required".into());
    }
    host.execute(&server.name, &server.revision, "save_tools", &request)
        .map_err(|_| "Could not save tools")?;
    host.reload();
    Ok(format!(
        "Saved {}: {}/{} tools enabled{}",
        server.name,
        chosen.len() - shadowed.len(),
        tools.len(),
        if shadowed.is_empty() {
            String::new()
        } else {
            format!(" ({} still excluded by wildcard rules)", shadowed.len())
        }
    ))
}
crate::hermes_cli::config::readers! {
    Cfg {
        url,
        command,
        args,
        auth,
        headers,
        tools,
    }
    ToolsCfg {
        include,
        exclude,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    PickerTool {
        name,
        display_name,
        description,
        enabled => true,
        destructive => false,
    }
}

crate::native::patterns::compiled!(
    ANSI_ESCAPE_PATTERN,
    r#"\x1b(?:\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\)|[@-Z\\-_])"#
);

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        annotations,
        description || "",
        name || "",
    }
    Res {
        ok,
        tools || [],
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Cfg {
        command || "",
    }
    RuntimeRow {
        connected,
        status || "",
    }
}

crate::native::inputs::required! {
    Cfg {
        args,
    }
    Row {
        name,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Raw {
        config ["config"],
        connect ["connect"],
        error ["error"],
        fail ["fail"],
        lazy ["lazy"],
        park ["park"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Cfg {
        url_or_command ["url", "command"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Ann {
        destructive_hint ["destructiveHint"],
    }
    Cfg {
        args,
        url,
    }
    Rt {
        tools || 0,
    }
    ToolsCfg {
        exclude,
        include,
    }
}

crate::native::inputs::checks! {
    Ann {
        has_destructive_hint ["destructiveHint"] truthy,
    }
    Cfg {
        has_url ["url"] truthy,
    }
    Res {
        has_ok ["ok"] truthy,
    }
    RuntimeRow {
        has_connected ["connected"] truthy,
    }
}

crate::native::inputs::normalized! {
    RuntimeRow {
        status_lower ["status"] lower true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sanitized_rows() {
        let cfg = json!({"example":{"url":"https://user:secret@example.org/path?secret=1","auth":"oauth"}});
        let s = load_picker_servers(&cfg, &Value::Null, &[], &BTreeSet::new());
        assert_eq!(s[0].target, "https://example.org");
        assert_eq!(s[0].status, "auth_required");
        assert_eq!(sanitize_display_text("Hi\u{202e}!\nsecret", None), "Hi!");
        assert_eq!(server_actions(&s[0])[0].0, "authenticate");
    }
    #[test]
    fn preserve_glob_and_disable_all() {
        let cfg = json!({"tools":{"exclude":["remove*","old"]}});
        let response = json!({"ok":true,"tools":[{"name":"remove_all"},{"name":"other"}]});
        let tools = load_server_tools(&cfg, &response).unwrap();
        assert!(!tools[0].enabled);
        assert_eq!(
            tool_selection(&cfg, &tools, &BTreeSet::from([0])).unwrap()["exclude"],
            json!(["remove*", "old", "other"])
        );
        assert_eq!(
            tool_selection(&Value::Null, &tools, &BTreeSet::new()).unwrap()["include"],
            json!([])
        );
    }
}
