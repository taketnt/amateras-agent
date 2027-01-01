//! Inspect portable packages locally. These declarations never spawn a server.
use serde_json::{json, Value};
use std::{
    fs,
    path::{Component, Path, PathBuf},
};

pub const PLUGIN_SCHEMA_V1: &str = "https://agent-plugins.org/schemas/1.0.0/plugin.schema.json";
pub const MCP_SCHEMA_V1: &str = "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json";
type Result<T> = std::result::Result<T, &'static str>;

pub struct Package {
    pub manifest: Value,
    pub servers: Value,
    pub diagnostics: Vec<String>,
}

fn read_object(path: &Path) -> Result<Value> {
    if path.is_symlink() || !path.is_file() {
        return Err("expected a regular package file");
    }
    let raw = fs::read(path).map_err(|_| "unreadable package file")?;
    let v: Value = serde_json::from_slice(raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&raw))
        .map_err(|_| "invalid package JSON")?;
    if !v.is_object() {
        return Err("expected JSON object");
    }
    Ok(v)
}

pub fn validate_manifest(mut doc: Value, diagnostics: &mut Vec<String>) -> Result<Value> {
    let fields = doc.as_object_mut().ok_or("expected manifest object")?;
    fields.retain(|k, _| {
        let known = matches!(
            k.as_str(),
            "$schema"
                | "name"
                | "version"
                | "description"
                | "author"
                | "homepage"
                | "repository"
                | "license"
                | "keywords"
                | "extensions"
        );
        if !known {
            diagnostics.push(format!("ignored field: {k}"));
        }
        known
    });
    if doc["$schema"] != PLUGIN_SCHEMA_V1 {
        return Err("unsupported plugin schema");
    }
    let id = doc["name"].as_str().ok_or("missing plugin name")?;
    if !(1..=64).contains(&id.len())
        || id.contains("--")
        || id.contains("..")
        || id.starts_with(['-', '.'])
        || id.ends_with(['-', '.'])
        || !id
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b".-".contains(&c))
    {
        return Err("invalid plugin name");
    }
    for key in [
        "version",
        "description",
        "homepage",
        "repository",
        "license",
    ] {
        if doc.get(key).is_some_and(|v| !v.is_string()) {
            return Err("expected manifest string");
        }
    }
    if let Some(words) = doc.get("keywords") {
        if !words
            .as_array()
            .is_some_and(|a| a.iter().all(Value::is_string))
        {
            return Err("invalid keywords");
        }
    }
    if let Some(author) = doc.get("author") {
        if !author.as_object().is_some_and(|a| {
            a.iter()
                .all(|(k, v)| matches!(k.as_str(), "name" | "email" | "url") && v.is_string())
        }) {
            return Err("invalid author");
        }
    }
    if let Some(ext) = doc.get("extensions") {
        if let Some(map) = ext.as_object() {
            if !map.values().all(Value::is_object) {
                return Err("invalid extension namespace");
            }
        } else {
            diagnostics.push("ignored invalid extensions".into());
            doc.as_object_mut().unwrap().remove("extensions");
        }
    }
    Ok(doc)
}

fn scoped(value: &str, root: &Path, data: &Path) -> Result<PathBuf> {
    let (base, tail) = if let Some(t) = value.strip_prefix("./") {
        (root, t)
    } else if let Some(t) = value.strip_prefix("${PLUGIN_ROOT}/") {
        (root, t)
    } else if let Some(t) = value.strip_prefix("${PLUGIN_DATA}/") {
        (data, t)
    } else if value == "${PLUGIN_ROOT}" {
        return Ok(root.into());
    } else if value == "${PLUGIN_DATA}" {
        return Ok(data.into());
    } else {
        return Err("path must be scoped to package or data");
    };
    if tail.contains(['\\', '\0']) || tail.starts_with('/') {
        return Err("invalid scoped path");
    }
    let mut path = base.to_owned();
    for c in Path::new(tail).components() {
        match c {
            Component::Normal(s) => path.push(s),
            Component::CurDir => continue,
            _ => return Err("path escapes package"),
        }
        if path.is_symlink() {
            return Err("link in package path");
        }
    }
    Ok(path)
}

fn stdio(config: &Value, root: &Path, data: &Path) -> Result<Value> {
    if config["type"] != "stdio"
        || config
            .as_object()
            .ok_or("invalid server")?
            .keys()
            .any(|k| !matches!(k.as_str(), "type" | "command" | "args" | "env" | "cwd"))
    {
        return Err("only local stdio declarations supported");
    }
    let command = config["command"]
        .as_str()
        .filter(|c| !c.is_empty() && !c.contains('\0'))
        .ok_or("invalid executable")?;
    let exe = if command.starts_with("./") {
        let path = scoped(command, root, data)?;
        if !path.is_file() {
            return Err("missing local executable");
        }
        path.to_str().ok_or("invalid path")?.to_owned()
    } else {
        if command.contains(['/', '\\'])
            || matches!(command, "." | "..")
            || command.contains(char::is_whitespace)
        {
            return Err("expected one executable token");
        }
        command.into()
    };
    let cwd = match config.get("cwd") {
        None | Some(Value::Null) => root.to_owned(),
        Some(v) => scoped(v.as_str().ok_or("invalid working directory")?, root, data)?,
    };
    let root = root.to_str().ok_or("invalid package path")?;
    let data = data.to_str().ok_or("invalid data path")?;
    let expand = |v: &Value| -> Result<String> {
        let s = v
            .as_str()
            .filter(|s| !s.contains('\0'))
            .ok_or("invalid server value")?;
        Ok(s.replace("${PLUGIN_ROOT}", root)
            .replace("${PLUGIN_DATA}", data))
    };
    let mut args = vec![];
    if let Some(list) = config.get("args") {
        for item in list.as_array().ok_or("invalid server arguments")? {
            args.push(expand(item)?);
        }
    }
    let mut env = json!({"PLUGIN_ROOT":root,"PLUGIN_DATA":data});
    if let Some(vars) = config.get("env") {
        for (k, v) in vars.as_object().ok_or("invalid server environment")? {
            if k.is_empty()
                || k.contains(['=', '\0'])
                || matches!(
                    k.to_ascii_uppercase().as_str(),
                    "PLUGIN_ROOT" | "PLUGIN_DATA"
                )
            {
                return Err("invalid or reserved environment key");
            }
            env[k.as_str()] = Value::String(expand(v)?);
        }
    }
    Ok(json!({"command":exe,"cwd":cwd,"args":args,"env":env}))
}

pub fn load_agent_plugin(root: &Path, data: &Path) -> Result<Package> {
    let root = root
        .canonicalize()
        .map_err(|_| "missing package directory")?;
    if !root.is_dir() || !data.is_absolute() {
        return Err("invalid package roots");
    }
    let mut diagnostics = vec![];
    let manifest = validate_manifest(read_object(&root.join("plugin.json"))?, &mut diagnostics)?;
    let mut servers = json!({});
    let path = root.join("mcp.json");
    if path.try_exists().map_err(|_| "cannot inspect mcp.json")? || path.is_symlink() {
        let input = read_object(&path);
        match input
            .as_ref()
            .ok()
            .filter(|doc| {
                doc["$schema"] == MCP_SCHEMA_V1 && doc.as_object().is_some_and(|m| m.len() == 2)
            })
            .and_then(|doc| doc["mcpServers"].as_object())
        {
            Some(rows) => {
                for (name, cfg) in rows {
                    match stdio(cfg, &root, data) {
                        Ok(v) if !name.is_empty() => servers[name.as_str()] = v,
                        _ => diagnostics.push(format!("ignored unsupported server: {name}")),
                    }
                }
            }
            None => diagnostics.push("invalid MCP document".into()),
        }
    }
    Ok(Package {
        manifest,
        servers,
        diagnostics,
    })
}

crate::hermes_cli::config::readers! {
    Config {
        url,
        headers,
        command,
        args => [],
        env => {},
        cwd,
        mcp_servers ["mcpServers"],
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct AgentPluginDiagnostic {
        scope: String,
        message: String,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct AgentPluginSkill {
        name: String,
        description: String,
        root: std::path::PathBuf,
        skill_md: std::path::PathBuf,
        frontmatter: std::collections::BTreeMap<String, serde_json::Value>,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct McpLaunch {
        name: String,
        transport: String,
        target: Vec<String>,
        cwd: String,
        setting_names: Vec<String>,
        untrusted: bool,
    }
}

crate::native::failure::named! {
    AgentPluginError: ["ValueError", "Exception"],
}

crate::native::patterns::compiled!(PLACEHOLDER_PATTERN, r#"\$\{(PLUGIN_ROOT|PLUGIN_DATA)\}"#);

crate::native::patterns::compiled!(
    HEADER_NAME_PATTERN,
    r#"\A(?:^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$)\z"#
);

crate::native::inputs::fields! {
    @module runtime_inputs;
    Manifest {
        description => "",
        name,
        version => "",
    }
    Raw {
        app,
        args => [],
        cwd || "",
        liveness,
        requires,
    }
}

crate::native::inputs::required! {
    Frontmatter {
        allowed_tools ["allowed-tools"],
        compatibility,
        description,
        license,
        metadata,
    }
    Manifest {
        name,
    }
    Raw {
        command,
        timeout,
        trust,
        type_field ["type"],
        url,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Declared {
        costs ["costs"],
    }
    Frontmatter {
        allowed_tools ["allowed-tools"],
        compatibility ["compatibility"],
        license ["license"],
        metadata ["metadata"],
    }
    Raw {
        app ["app"],
        liveness ["liveness"],
        requires ["requires"],
        timeout ["timeout"],
        trust ["trust"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Accepted {
        trust,
    }
    Config {
        args => [],
        command,
        cwd,
        env => {},
        mcp_servers ["mcpServers"],
        url,
    }
    Declared {
        cost_unit,
        costs,
        spend_limit,
    }
    Frontmatter {
        description,
        name,
    }
    Manifest {
        keywords => [],
    }
    Namespace {
        servers => {},
    }
    Server {
        type_field ["type"],
        url,
    }
}

crate::native::inputs::edits! {
    Declared {
        pop_costs remove ["costs"],
    }
    Manifest {
        pop_extensions remove ["extensions"],
    }
}

crate::native::inputs::assign! {
    Declared {
        set_tool_costs ["tool_costs"],
    }
}

crate::native::inputs::checks! {
    Accepted {
        trust_is_untrusted ["trust"] eq => "untrusted",
    }
    Server {
        has_url ["url"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filters_unknown_fields_and_rejects_bad_names() {
        let mut notes = vec![];
        let mut m = json!({"$schema":PLUGIN_SCHEMA_V1,"name":"local-kit","bad":1});
        assert!(validate_manifest(m.clone(), &mut notes)
            .unwrap()
            .get("bad")
            .is_none());
        m["name"] = json!("a--b");
        assert!(validate_manifest(m, &mut notes).is_err());
    }
    #[test]
    fn stdio_refuses_escape_and_environment_spoofing() {
        let p = Path::new("test");
        assert!(stdio(
            &json!({"type":"stdio","command":"run","cwd":"./../out"}),
            p,
            p
        )
        .is_err());
        assert!(stdio(
            &json!({"type":"stdio","command":"run","env":{"PLUGIN_ROOT":"x"}}),
            p,
            p
        )
        .is_err());
    }
}
