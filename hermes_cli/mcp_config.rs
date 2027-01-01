//! Profile-local MCP configuration. Secrets remain in the host credential store.
//! No discovery, transport launch, OAuth browser or telemetry starts on import.
use super::mcp_security::validate_mcp_server_entry;
use crate::tools::mcp::{
    errors::validate_remote_mcp_url,
    models::{canonical_digest, mcp_server_enabled, write_mcp_server_enabled, ToolFilterPolicy},
    schema::matches_name_filter,
    transport::{sensitive_arguments, valid_name},
};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashSet};
pub const PROBE_GRACE_SECONDS: u64 = 10;
pub type ConfigResult<T> = Result<T, String>;

fn identifier(s: &str) -> bool {
    s.as_bytes()
        .first()
        .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}
pub fn env_key_for_server(name: &str) -> String {
    let suffix = name
        .to_uppercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect::<String>();
    format!("MCP_{}_API_KEY", suffix.trim_matches('_'))
}
pub fn parse_env_assignments(values: &[String]) -> ConfigResult<Value> {
    let mut parsed = json!({});
    for value in values {
        let line = value.trim();
        if line.is_empty() {
            continue;
        }
        let (key, val) = line.split_once('=').ok_or("expected KEY=VALUE")?;
        let key = key.trim();
        if !identifier(key) {
            return Err("invalid environment variable name".into());
        }
        parsed[key] = json!(val);
    }
    Ok(parsed)
}
fn refs_only(value: &str) -> bool {
    if value.chars().any(char::is_control) {
        return false;
    }
    let mut rest = value.trim();
    if let Some((scheme, tail)) = rest.split_once(' ') {
        if ["Bearer", "Basic", "Token", "Digest"]
            .iter()
            .any(|s| scheme.eq_ignore_ascii_case(s))
        {
            rest = tail;
        }
    }
    let mut found = false;
    loop {
        rest = rest.trim_start_matches([' ', ',', ';']);
        if rest.is_empty() {
            return found;
        }
        let Some((key, tail)) = rest.strip_prefix("$\x7b").and_then(|s| s.split_once('}')) else {
            return false;
        };
        if !identifier(key) {
            return false;
        }
        found = true;
        rest = tail;
    }
}
pub fn redact_mcp_header_display(_name: &str, value: &str) -> String {
    if refs_only(value) {
        value.into()
    } else {
        "***".into()
    }
}
pub fn redact_mcp_probe_text(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    // Do not echo raw transport errors, including unlabelled credential material.
    match text {
        "config_invalid"
        | "auth_required"
        | "server_start_failed"
        | "connect_failed"
        | "timeout" => text.into(),
        _ => "***".into(),
    }
}
pub fn probe_connect_timeout(config: &Value) -> f64 {
    let n = &config["connect_timeout"];
    n.as_f64()
        .or_else(|| n.as_str()?.trim().parse().ok())
        .filter(|x| x.is_finite())
        .unwrap_or(30.0)
        .max(1.0)
}
pub fn normalize_mcp_tools_filter(raw: &Value) -> ConfigResult<Option<Value>> {
    if raw.is_null() {
        return Ok(None);
    }
    if !raw.is_object() {
        return Err(
            "tools filter must be an object with optional 'include' or 'exclude' lists".into(),
        );
    }
    let mut out = json!({});
    for key in ["include", "exclude"] {
        if raw[key].is_null() {
            continue;
        }
        let values = raw[key]
            .as_array()
            .ok_or_else(|| format!("tools.{key} must be a list of tool names"))?;
        let mut seen = HashSet::new();
        let mut clean = vec![];
        for value in values {
            let name = value
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| format!("tools.{key} entries must be non-empty strings"))?;
            if seen.insert(name) {
                clean.push(name);
            }
        }
        if key == "include" || (!clean.is_empty() && out.get("include").is_none()) {
            out[key] = json!(clean);
        }
    }
    Ok((out != json!({})).then_some(out))
}
pub fn get_mcp_tools_override(config: &Value, name: &str) -> Option<Value> {
    normalize_mcp_tools_filter(&config["plugins"]["mcp_tools"][name])
        .ok()
        .flatten()
}
pub fn get_mcp_enabled_override(config: &Value, name: &str) -> Option<bool> {
    config["plugins"]["mcp_tools"][name]["enabled"].as_bool()
}
pub fn apply_portable_server_overrides(
    name: &str,
    cfg: &Value,
    user: &Value,
    oauth_saved: bool,
) -> Value {
    if !cfg.is_object() {
        return Value::Null;
    }
    let mut item = cfg.clone();
    if let Some(tools) = get_mcp_tools_override(user, name) {
        item["tools"] = tools;
    }
    if let Some(on) = get_mcp_enabled_override(user, name) {
        item["enabled"] = json!(on);
    }
    if oauth_saved
        && item["url"].as_str().is_some_and(|s| !s.is_empty())
        && item["auth"].as_str().unwrap_or_default().is_empty()
        && (item["headers"].is_null() || item["headers"] == json!({}))
    {
        item["auth"] = json!("oauth");
    }
    item
}
pub fn changed_mcp_servers(saved: &Value, proposed: &Value) -> Value {
    let mut out = json!({});
    for (name, item) in proposed.as_object().into_iter().flatten() {
        if saved.get(name) != Some(item) {
            out[name.as_str()] = item.clone();
        }
    }
    out
}
pub fn rebuild_exclude_list(
    exclude: &[String],
    names: &[String],
    chosen: &HashSet<usize>,
) -> (Vec<String>, Vec<String>) {
    let mut globs = Vec::new();
    let mut literals = BTreeSet::new();
    let mut shadowed = BTreeSet::new();
    for p in exclude {
        if p.contains(['*', '?', '[']) {
            globs.push(p.clone());
        } else {
            literals.insert(p.clone());
        }
    }
    for (i, name) in names.iter().enumerate() {
        if chosen.contains(&i) {
            literals.remove(name);
            if matches_name_filter(name, &globs) {
                shadowed.insert(name.clone());
            }
        } else if !matches_name_filter(name, exclude) {
            literals.insert(name.clone());
        }
    }
    globs.extend(literals);
    (globs, shadowed.into_iter().collect())
}
fn words(raw: &Value) -> ConfigResult<Vec<String>> {
    if raw.is_null() {
        return Ok(vec![]);
    }
    raw.as_array()
        .ok_or("expected string list")?
        .iter()
        .map(|w| {
            w.as_str()
                .map(str::to_owned)
                .ok_or_else(|| "invalid argument".into())
        })
        .collect()
}
pub fn resolve_add_target(
    args: &Value,
) -> ConfigResult<(Option<String>, Option<String>, Vec<String>)> {
    let mut url = args["url"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let mut command = args["mcp_command"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let mut tail = words(&args["args"])?;
    let mut target = words(&args["target"])?;
    for list in [&mut tail, &mut target] {
        if list.first().is_some_and(|s| s == "--") {
            list.remove(0);
        }
    }
    if command.is_none() && url.is_none() && !target.is_empty() {
        let first = target.remove(0);
        if target.is_empty() && (first.starts_with("https://") || first.starts_with("http://")) {
            url = Some(first);
        } else {
            command = Some(first);
            target.extend(tail);
            tail = target;
        }
    }
    Ok((url, command, tail))
}
fn validate(name: &str, cfg: &Value) -> ConfigResult<()> {
    if !valid_name(name) || !cfg.is_object() || !validate_mcp_server_entry(name, cfg).is_empty() {
        return Err("config_invalid".into());
    }
    match (cfg["url"].as_str(), cfg["command"].as_str()) {
        (Some(url), None) => {
            validate_remote_mcp_url(name, url).map_err(|_| "config_invalid")?;
        }
        (None, Some(cmd)) if !cmd.trim().is_empty() && !sensitive_arguments(&cfg["args"]) => {}
        _ => return Err("invalid or ambiguous transport".into()),
    }
    normalize_mcp_tools_filter(&cfg["tools"])?;
    Ok(())
}
/// Only predefined references are accepted for credentials; the CLI never
/// reads, resolves or saves a bearer token.
pub fn build_server_config(name: &str, args: &Value) -> ConfigResult<Value> {
    let (url, cmd, argv) = resolve_add_target(args)?;
    let env = parse_env_assignments(&words(&args["env"])?)?;
    let mut cfg = json!({"enabled":false});
    if let Some(url) = url {
        if cmd.is_some() || env != json!({}) {
            return Err("HTTP and stdio configuration cannot be combined".into());
        }
        cfg["url"] = json!(url);
        match args["auth"].as_str() {
            Some("oauth") => cfg["auth"] = json!("oauth"),
            Some("bearer") => {
                cfg["headers"] =
                    json!({"Authorization":format!("Bearer ${{{}}}",env_key_for_server(name))})
            }
            None | Some("none") => {}
            _ => return Err("unsupported authentication mode".into()),
        }
    } else {
        cfg["command"] = json!(cmd.ok_or("explicit server target required")?);
        if !argv.is_empty() {
            cfg["args"] = json!(argv);
        }
        if env != json!({}) {
            if env
                .as_object()
                .unwrap()
                .values()
                .any(|v| !v.as_str().is_some_and(refs_only))
            {
                return Err("only environment references are supported".into());
            }
            cfg["env"] = env;
        }
    }
    if let Some(filter) = normalize_mcp_tools_filter(&args["tools"])? {
        cfg["tools"] = filter;
    }
    validate(name, &cfg)?;
    Ok(cfg)
}

/// Host is bound to one authorized profile. Only the local config backend sees
/// config contents. Runtime operations use the exact registered config digest.
pub trait ConfigHost {
    fn authorized(&self, action: &str, name: &str, fingerprint: &str) -> bool;
    fn managed(&self, key: &str) -> bool;
    fn atomic_replace(&mut self, expected_digest: &str, new_config: &Value) -> bool;
    fn oauth_saved(&self, _name: &str, _url: &str) -> bool {
        false
    }
    fn cached_tools(&self, _name: &str, _fingerprint: &str) -> Option<Value> {
        None
    }
    fn tool_visible(&self, _name: &str, _tool: &str) -> bool {
        false
    }
    fn probe(
        &mut self,
        _name: &str,
        _fingerprint: &str,
        _timeout: f64,
    ) -> Result<Value, ProbeFailure> {
        Err(ProbeFailure::Connect)
    }
    fn sign_in(&mut self, _name: &str, _fingerprint: &str, _refresh: bool) -> bool {
        false
    }
    fn sign_out(&mut self, _name: &str, _fingerprint: &str) -> bool {
        false
    }
}
#[derive(Debug, Clone, Copy)]
pub enum ProbeFailure {
    Config,
    Auth,
    Start,
    Timeout,
    Connect,
}
pub fn probe_failure_class(failure: ProbeFailure) -> &'static str {
    match failure {
        ProbeFailure::Config => "config_invalid",
        ProbeFailure::Auth => "auth_required",
        ProbeFailure::Start => "server_start_failed",
        ProbeFailure::Timeout | ProbeFailure::Connect => "connect_failed",
    }
}
/// Portable entries are supplied by an already-consented plugin host.
pub fn server_configs_with_sources(
    user: &Value,
    portable: &Value,
    owners: &Value,
    h: &dyn ConfigHost,
) -> (Value, Value) {
    let mut servers = json!({});
    let mut sources = json!({});
    for (name, item) in user["mcp_servers"].as_object().into_iter().flatten() {
        if valid_name(name) && item.is_object() {
            servers[name.as_str()] = item.clone();
            sources[name.as_str()] = Value::Null;
        }
    }
    for (name, item) in portable.as_object().into_iter().flatten() {
        let key = name.as_str();
        if servers.get(key).is_some()
            || validate(key, item).is_err()
            || owners[key].as_str().is_none_or(|o| o.is_empty())
        {
            continue;
        }
        let saved = item["url"]
            .as_str()
            .is_some_and(|url| h.oauth_saved(key, url));
        let mut cfg = apply_portable_server_overrides(name, item, user, saved);
        if normalize_mcp_tools_filter(&user["plugins"]["mcp_tools"][key]).is_err() {
            cfg["enabled"] = json!(false);
        }
        servers[key] = cfg;
        sources[key] = owners[key].clone();
    }
    (servers, sources)
}
fn remove_key(v: &mut Value, key: &str) {
    if let Some(o) = v.as_object_mut() {
        o.remove(key);
    }
}
fn ensure_map(v: &mut Value) -> ConfigResult<()> {
    if v.is_null() {
        *v = json!({});
    }
    if v.is_object() {
        Ok(())
    } else {
        Err("invalid configuration section".into())
    }
}
fn edit_override(
    user: &mut Value,
    name: &str,
    plugin: bool,
    enabled: Option<bool>,
    filter: Option<Value>,
) -> ConfigResult<()> {
    ensure_map(user)?;
    if plugin {
        ensure_map(&mut user["plugins"])?;
        ensure_map(&mut user["plugins"]["mcp_tools"])?;
        let map = &mut user["plugins"]["mcp_tools"];
        let mut entry = map[name].clone();
        ensure_map(&mut entry)?;
        if let Some(on) = enabled {
            if on {
                remove_key(&mut entry, "enabled");
            } else {
                entry["enabled"] = json!(false);
            }
        } else {
            let disabled = entry["enabled"] == false;
            entry = filter.unwrap_or_else(|| json!({}));
            if disabled {
                entry["enabled"] = json!(false);
            }
        }
        if entry == json!({}) {
            remove_key(map, name);
        } else {
            map[name] = entry;
        }
        if *map == json!({}) {
            remove_key(&mut user["plugins"], "mcp_tools");
        }
        if user["plugins"] == json!({}) {
            remove_key(user, "plugins");
        }
    } else {
        if !user["mcp_servers"][name].is_object() {
            return Err("server not found".into());
        }
        let cfg = &mut user["mcp_servers"][name];
        if let Some(on) = enabled {
            write_mcp_server_enabled(cfg, on);
        } else {
            let mut tools = cfg["tools"].as_object().cloned().unwrap_or_default();
            tools.remove("include");
            tools.remove("exclude");
            if let Some(Value::Object(values)) = filter {
                tools.extend(values);
            }
            if tools.is_empty() {
                remove_key(cfg, "tools");
            } else {
                cfg["tools"] = Value::Object(tools);
            }
        }
        validate(name, cfg)?;
    }
    Ok(())
}
fn commit(
    h: &mut dyn ConfigHost,
    user: &mut Value,
    next: Value,
    action: &str,
    name: &str,
    key: &str,
) -> ConfigResult<()> {
    if h.managed("") || h.managed(key) {
        return Err("administrator-managed MCP configuration".into());
    }
    if !h.authorized(action, name, &canonical_digest(&next)) {
        return Err("MCP configuration change denied".into());
    }
    if !h.atomic_replace(&canonical_digest(user), &next) {
        return Err("MCP configuration changed or could not be saved".into());
    }
    *user = next;
    Ok(())
}
pub fn probe_or_live_mcp_server(
    h: &mut dyn ConfigHost,
    name: &str,
    cfg: &Value,
    refresh: bool,
) -> ConfigResult<Value> {
    validate(name, cfg)?;
    let fingerprint = canonical_digest(cfg);
    if !h.authorized("list_tools", name, &fingerprint) {
        return Err("MCP discovery denied".into());
    }
    let oauth = cfg["auth"] == "oauth";
    if oauth
        && !cfg["url"]
            .as_str()
            .is_some_and(|url| h.oauth_saved(name, url))
    {
        return Ok(
            json!({"ok":false,"error":"OAuth authentication required — no token found.","tools":[],"oauth_needed":true,"oauth_tokens_present":false}),
        );
    }
    let cached = if refresh {
        None
    } else {
        h.cached_tools(name, &fingerprint)
    };
    let data = if let Some(data) = cached {
        data
    } else {
        if !h.authorized("connect", name, &fingerprint) {
            return Err("MCP connection denied".into());
        }
        h.probe(name, &fingerprint, probe_connect_timeout(cfg))
            .map_err(|e| probe_failure_class(e).to_owned())?
    };
    if oauth
        && !cfg["url"]
            .as_str()
            .is_some_and(|url| h.oauth_saved(name, url))
    {
        return Err("auth_required".into());
    }
    let policy = ToolFilterPolicy::from_raw(&cfg["tools"]);
    let mut tools = Vec::new();
    for item in data["tools"]
        .as_array()
        .ok_or("invalid discovery response")?
    {
        let Some(tool) = item["name"].as_str() else {
            continue;
        };
        if valid_name(tool) && policy.allows(tool) && h.tool_visible(name, tool) {
            let mut safe = json!({"name":tool});
            if item["schema_chars"].is_u64() {
                safe["schema_chars"] = item["schema_chars"].clone();
            }
            tools.push(safe);
        }
    }
    Ok(
        json!({"ok":true,"tools":tools,"prompts":data["prompts"].as_u64().unwrap_or(0),
        "resources":data["resources"].as_u64().unwrap_or(0),"oauth_needed":oauth,"oauth_tokens_present":oauth.then_some(true)}),
    )
}
fn summary(name: &str, item: &Value, source: &Value) -> Value {
    let mut headers = json!({});
    for (k, v) in item["headers"].as_object().into_iter().flatten() {
        if valid_name(k) {
            headers[k.as_str()] =
                json!(redact_mcp_header_display(k, v.as_str().unwrap_or_default()));
        }
    }
    json!({"name":name,"enabled":mcp_server_enabled(item),"plugin":source,"headers":headers,
        "transport":if item["url"].is_string(){"http"}else{"stdio"},"oauth":item["auth"]=="oauth",
        "tools":normalize_mcp_tools_filter(&item["tools"]).ok().flatten()})
}
pub fn mcp_command(
    h: &mut dyn ConfigHost,
    user: &mut Value,
    portable: &Value,
    owners: &Value,
    args: &Value,
) -> ConfigResult<Value> {
    if !user.is_object() {
        return Err("invalid MCP configuration".into());
    }
    let op = args["mcp_action"].as_str().unwrap_or("list");
    let (servers, sources) = server_configs_with_sources(user, portable, owners, h);
    if matches!(op, "list" | "ls") {
        return Ok(Value::Array(
            servers
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(name, item)| h.authorized("get", name, &canonical_digest(item)))
                .map(|(name, item)| summary(name, item, &sources[name.as_str()]))
                .collect(),
        ));
    }
    let name = args["name"]
        .as_str()
        .filter(|s| valid_name(s))
        .ok_or("invalid server name")?;
    let plugin = sources[name].is_string();
    let base = format!("mcp_servers.{name}");
    let mut next = user.clone();
    if op == "add" {
        if plugin || servers.get(name).is_some() && args["overwrite"] != true {
            return Err("explicit overwrite required for existing server".into());
        }
        let item = build_server_config(name, args)?;
        ensure_map(&mut next["mcp_servers"])?;
        next["mcp_servers"][name] = item;
        commit(h, user, next, "add", name, &base)?;
        return Ok(json!({"ok":true,"name":name,"enabled":false}));
    }
    let item = servers.get(name).ok_or("server not found")?;
    let fp = canonical_digest(item);
    if !h.authorized("get", name, &fp) {
        return Err("MCP settings access denied".into());
    }
    match op {
        "get" => return Ok(summary(name, item, &sources[name])),
        "remove" | "rm" => {
            if plugin {
                return Err("cannot remove a plugin-owned server".into());
            }
            remove_key(&mut next["mcp_servers"], name);
            commit(h, user, next, "remove", name, &base)?;
        }
        "enable" | "disable" | "configure" | "config" => {
            let enabled = match op {
                "enable" => Some(true),
                "disable" => Some(false),
                _ => None,
            };
            let filter = if enabled.is_none() {
                if args.get("tools").is_none() {
                    return Err("explicit MCP tools selection required".into());
                }
                normalize_mcp_tools_filter(&args["tools"])?
            } else {
                None
            };
            if enabled == Some(true) {
                validate(name, item)?;
            }
            let key = if plugin {
                format!("plugins.mcp_tools.{name}")
            } else if enabled.is_some() {
                format!("{base}.enabled")
            } else {
                format!("{base}.tools")
            };
            edit_override(&mut next, name, plugin, enabled, filter)?;
            commit(h, user, next, op, name, &key)?;
        }
        "test" => return probe_or_live_mcp_server(h, name, item, args["refresh"] == true),
        "login" | "reauth" | "logout" => {
            validate(name, item)?;
            if item["auth"] != "oauth" || !item["url"].is_string() || !h.authorized(op, name, &fp) {
                return Err("OAuth operation unavailable or denied".into());
            }
            let ok = if op == "logout" {
                h.sign_out(name, &fp)
            } else {
                h.sign_in(name, &fp, op == "reauth")
            };
            if !ok {
                return Err("OAuth operation unsuccessful".into());
            }
        }
        _ => return Err("unsupported MCP action".into()),
    }
    Ok(json!({"ok":true,"name":name}))
}

crate::hermes_cli::config::readers! {
    Config {
        mcp_servers,
        connect_timeout => 30,
        tools,
        plugins,
        url,
        oauth,
    }
    ToolsCfg {
        include,
        exclude,
    }
    PluginsCfg {
        mcp_tools,
    }
    RawCfg {
        plugins,
        mcp_servers,
    }
    ServerConfig {
        oauth,
        auth,
        url,
        headers,
    }
    Cfg {
        command,
        headers => {},
        url,
    }
    OauthCfg {
        flow => "browser",
    }
}

crate::native::patterns::compiled!(ENV_VAR_NAME_PATTERN, r#"^[A-Za-z_][A-Za-z0-9_]*$"#);

crate::native::inputs::fields! {
    @module result_inputs;
    Details {
        annotations || {},
        initialized,
        prompts => 0,
        resources => 0,
        schema_chars || {},
    }
    Entry {
        tools,
        url,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        tools || {},
    }
    ExistingEntry {
        enabled,
    }
    Raw {
        enabled,
    }
}

crate::native::inputs::required! {
    Cfg {
        command,
        url,
    }
    Entry {
        url,
    }
    ExistingEntry {
        enabled,
    }
    Payload {
        command,
        enabled,
        transport,
        url,
    }
    Raw {
        enabled,
    }
    ServerEntry {
        tools,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Cfg {
        command ["command"],
        url ["url"],
    }
    Out {
        include ["include"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        tools => {},
        url,
    }
    Config {
        connect_timeout => 30,
        plugins,
        url,
    }
    PluginsCfg {
        mcp_tools,
    }
    Preset {
        args || [],
        command,
        url,
    }
    RawCfg {
        mcp_servers,
        plugins,
    }
    ServerConfig {
        url,
    }
    ToolsCfg {
        exclude,
        include,
    }
}

crate::native::inputs::edits! {
    Config {
        pop_mcp_servers remove ["mcp_servers"] => null,
        setdefault_mcp_servers insert ["mcp_servers"] => {},
    }
    Entry {
        pop_enabled remove ["enabled"] => null,
        pop_tools remove ["tools"] => null,
    }
    Out {
        pop_exclude remove ["exclude"] => null,
    }
    PluginsCfg {
        pop_mcp_tools remove ["mcp_tools"] => null,
    }
    RawCfg {
        pop_plugins remove ["plugins"] => null,
    }
    ServerConfig {
        setdefault_tools insert ["tools"] => {},
    }
    ServerEntry {
        pop_tools remove ["tools"] => null,
        setdefault_tools insert ["tools"] => {},
    }
}

crate::native::inputs::assign! {
    Config {
        set_connect_timeout ["connect_timeout"],
        set_mcp_servers ["mcp_servers"],
    }
    Details {
        set_annotations ["annotations"],
        set_initialized ["initialized"],
        set_prompts ["prompts"],
        set_resources ["resources"],
        set_schema_chars ["schema_chars"],
    }
    Entry {
        set_enabled ["enabled"],
        set_tools ["tools"],
    }
    MergedEntry {
        set_enabled ["enabled"] => false,
    }
    Payload {
        set_probe ["probe"],
    }
    PluginsCfg {
        set_mcp_tools ["mcp_tools"],
    }
    RawCfg {
        set_plugins ["plugins"],
    }
    RawFilter {
        set_exclude ["exclude"],
        set_include ["include"],
    }
    ServerConfig {
        set_args ["args"],
        set_command ["command"],
        set_enabled ["enabled"],
        set_env ["env"],
        set_url ["url"],
    }
}

crate::native::inputs::checks! {
    Entry {
        has_url ["url"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normalize_and_retain_block_all() {
        assert_eq!(
            normalize_mcp_tools_filter(&json!({"include":[],"exclude":["x"]})).unwrap(),
            Some(json!({"include":[]}))
        );
        assert_eq!(
            normalize_mcp_tools_filter(&json!({"exclude":[]})).unwrap(),
            None
        );
        assert_eq!(
            normalize_mcp_tools_filter(&json!({"include":[" y ","x","y"]})).unwrap(),
            Some(json!({"include":["y","x"]}))
        );
        assert!(normalize_mcp_tools_filter(&json!({"include":[" "]})).is_err());
        assert!(normalize_mcp_tools_filter(&json!({"exclude":"x"})).is_err());
    }
    #[test]
    fn portable_settings_are_independent() {
        let mut user = json!({});
        edit_override(&mut user, "test", true, None, Some(json!({"include":[]}))).unwrap();
        edit_override(&mut user, "test", true, Some(false), None).unwrap();
        assert_eq!(get_mcp_enabled_override(&user, "test"), Some(false));
        assert_eq!(
            get_mcp_tools_override(&user, "test"),
            Some(json!({"include":[]}))
        );
        edit_override(&mut user, "test", true, None, None).unwrap();
        assert_eq!(
            user,
            json!({"plugins":{"mcp_tools":{"test":{"enabled":false}}}})
        );
        edit_override(&mut user, "test", true, Some(true), None).unwrap();
        assert_eq!(user, json!({}));
    }
    #[test]
    fn strict_header_display() {
        let reference = "Bearer $\x7bMCP_A_API_KEY}";
        assert_eq!(
            redact_mcp_header_display("Authorization", reference),
            reference
        );
        assert_eq!(
            redact_mcp_header_display("Authorization", &format!("{reference} literal")),
            "***"
        );
        assert_eq!(redact_mcp_header_display("X-Key", "opaque"), "***");
        assert_eq!(env_key_for_server(" a-x!"), "MCP_A_X_API_KEY");
        assert!(parse_env_assignments(&["9X=value".into()]).is_err());
    }
    #[test]
    fn preserve_dynamic_globs() {
        let (out, shadowed) = rebuild_exclude_list(
            &["test_*".into(), "old".into()],
            &["test_a".into(), "old".into(), "new".into()],
            &HashSet::from([0, 1]),
        );
        assert_eq!(out, vec!["test_*", "new"]);
        assert_eq!(shadowed, vec!["test_a"]);
    }
    #[test]
    fn target_and_timeout() {
        let (_, cmd, args) =
            resolve_add_target(&json!({"target":["--","bin","run"],"args":["--","-a"]})).unwrap();
        assert_eq!(cmd.as_deref(), Some("bin"));
        assert_eq!(args, vec!["run", "-a"]);
        assert_eq!(probe_connect_timeout(&json!({"connect_timeout":"0"})), 1.0);
        assert_eq!(
            probe_connect_timeout(&json!({"connect_timeout":"bad"})),
            30.0
        );
    }
}
