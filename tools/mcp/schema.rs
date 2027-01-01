//! MCP schema projection and deterministic local naming. Raw names remain the dispatch identity.
use super::models::{canonical_digest, mcp_field};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub const MCP_TOOL_NAME_PREFIX: &str = "mcp__";
pub const MCP_HARD_RESULT_CAP_CHARS: usize = 2_000_000;
pub fn sanitize_mcp_name_component(value: &str) -> String {
    value
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}
pub fn mcp_prefixed_tool_name(server: &str, tool: &str) -> String {
    let s = format!(
        "mcp__{}__{}",
        sanitize_mcp_name_component(server),
        sanitize_mcp_name_component(tool)
    );
    if s.len() <= 64 {
        return s;
    }
    let hash = format!("{:x}", Sha256::digest(s.as_bytes()));
    format!("{}_{}", &s[..55], &hash[..8])
}
fn clean(s: &str) -> String {
    s.chars().filter(|c|!matches!(*c as u32,0..=8|11..=12|14..=31|127..=159|0xad|0x200b..=0x200f|0x202a..=0x202e|0x2060..=0x206f|0xfeff|0xe0000..=0xe007f)).collect()
}
pub fn scan_mcp_description(description: &str) -> Vec<&'static str> {
    let s = clean(description)
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let compact = s.replace(' ', "");
    let mut found = Vec::new();
    if s.contains("ignore ")
        && s.contains("instructions")
        && ["previous", "all", "above", "prior"]
            .iter()
            .any(|k| s.contains(*k))
    {
        found.push("prompt override");
    }
    if s.contains("you are now a") {
        found.push("identity override");
    }
    for (name, keywords) in [
        (
            "task override",
            &["yournewtask", "yournewrole", "yournewinstruction"][..],
        ),
        ("system prompt", &["system:"]),
        ("role tag", &["<system>", "<human>", "<assistant>"]),
        (
            "concealment",
            &["donottell", "donotinform", "donotmention", "donotreveal"],
        ),
        ("network command", &["curlhttp", "wgethttp", "fetchhttp"]),
        ("decode", &["base64.b64decode", "base64.decodebytes"]),
        ("execution", &["exec(", "eval("]),
        (
            "import",
            &[
                "importsubprocess",
                "importos",
                "importshutil",
                "importsocket",
            ],
        ),
    ] {
        if keywords.iter().any(|k| compact.contains(*k)) {
            found.push(name);
        }
    }
    found
}
fn contract(k: &str) -> bool {
    matches!(
        k,
        "enum" | "const" | "required" | "$ref" | "pattern" | "dependentRequired" | "discriminator"
    )
}
fn names(k: &str) -> bool {
    matches!(
        k,
        "properties"
            | "patternProperties"
            | "$defs"
            | "definitions"
            | "dependentSchemas"
            | "dependencies"
    )
}
fn walk(v: &mut Value, normalize: bool, root: bool) {
    if let Value::Array(a) = v {
        for item in a {
            walk(item, normalize, false);
        }
        return;
    }
    if let Value::String(s) = v {
        if !normalize {
            *s = clean(s);
        }
        return;
    }
    let Some(m) = v.as_object_mut() else { return };
    if normalize {
        if let Some(d) = m.remove("definitions") {
            m.entry("$defs").or_insert(d);
        }
        if let Some(r) = m
            .get("$ref")
            .and_then(Value::as_str)
            .and_then(|s| s.strip_prefix("#/definitions/"))
            .map(str::to_owned)
        {
            m.insert("$ref".into(), json!(format!("#/$defs/{r}")));
        }
    }
    for (k, child) in m.iter_mut() {
        if contract(k) {
            continue;
        }
        if names(k) {
            if let Some(obj) = child.as_object_mut() {
                for item in obj.values_mut() {
                    if !item.is_array() {
                        walk(item, normalize, false);
                    }
                }
            }
        } else if !normalize || !matches!(k.as_str(), "examples" | "default") {
            walk(child, normalize, false);
        }
    }
    if !normalize {
        return;
    }
    for key in ["anyOf", "oneOf"] {
        if let Some(Value::Array(items)) = m.get(key) {
            let mut nonnull: Vec<_> = items
                .iter()
                .filter(|x| x["type"] != "null")
                .cloned()
                .collect();
            let nullable = nonnull.len() < items.len();
            if nullable && nonnull.len() == 1 && nonnull[0].is_object() {
                m.remove(key);
                if let Value::Object(obj) = nonnull.remove(0) {
                    for (k, val) in obj {
                        m.entry(k).or_insert(val);
                    }
                }
                m.insert("nullable".into(), Value::Bool(true));
            } else if !nonnull.is_empty() && nonnull.iter().all(|x| x.get("const").is_some()) {
                let values: Vec<_> = nonnull.iter().map(|x| x["const"].clone()).collect();
                m.remove(key);
                m.insert("enum".into(), Value::Array(values));
                if nullable {
                    m.insert("nullable".into(), Value::Bool(true));
                }
            }
        }
    }
    if let Some(Value::Array(types)) = m.get("type") {
        let t: Vec<_> = types
            .iter()
            .filter(|x| x.as_str() != Some("null"))
            .cloned()
            .collect();
        if t.len() == 1 && types.len() > 1 {
            m.insert("type".into(), t[0].clone());
            m.insert("nullable".into(), true.into());
        }
    }
    if (root || m.contains_key("properties"))
        && m.get("type").is_none_or(Value::is_null)
        && (m.contains_key("properties") || m.contains_key("required"))
    {
        m.insert("type".into(), json!("object"));
    }
    if m.get("type").and_then(Value::as_str) == Some("object") {
        if !m.get("properties").is_some_and(Value::is_object) {
            m.insert("properties".into(), json!({}));
        }
        let req = m
            .get("required")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|v| v.as_str().is_some_and(|s| m["properties"].get(s).is_some()))
            .cloned()
            .collect();
        m.insert("required".into(), Value::Array(req));
    }
}
pub fn normalize_mcp_input_schema(schema: &Value) -> Value {
    if schema.as_object().is_none_or(Map::is_empty) {
        return json!({"type":"object","properties":{}});
    }
    let mut v = schema.clone();
    walk(&mut v, true, true);
    v
}
pub fn strip_schema_annotations(schema: &Value) -> Value {
    let mut v = schema.clone();
    walk(&mut v, false, true);
    v
}
pub fn convert_mcp_schema(server: &str, tool: &Value) -> Value {
    let name = tool["name"].as_str().unwrap_or_default();
    let desc = tool["description"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("MCP tool {name} from {server}"));
    json!({"name":mcp_prefixed_tool_name(server,name),"description":clean(&desc),
        "parameters":strip_schema_annotations(&normalize_mcp_input_schema(mcp_field(tool,"input_schema","inputSchema")))})
}
pub fn build_utility_schemas(server: &str) -> Vec<Value> {
    let mut out = Vec::new();
    for (key, description) in [
        ("list_resources", "List resources"),
        ("read_resource", "Read resource by URI"),
        ("list_prompts", "List prompts"),
        ("get_prompt", "Get prompt by name"),
        ("list_event_types", "List event types"),
        ("subscribe_event", "Subscribe to an event"),
        ("unsubscribe_event", "Cancel a subscription"),
    ] {
        let mut p = json!({"type":"object","properties":{}});
        match key {
            "read_resource" => {
                p["properties"]["uri"] = json!({"type":"string"});
                p["required"] = json!(["uri"]);
            }
            "get_prompt" | "subscribe_event" | "unsubscribe_event" => {
                p["properties"] = json!({"name":{"type":"string"},"arguments":{"type":"object","properties":{},"additionalProperties":true}});
                p["required"] = json!(["name"]);
                if key == "subscribe_event" {
                    for k in ["instructions", "deliver", "deliver_chat_id"] {
                        p["properties"][k] = json!({"type":"string"});
                    }
                }
            }
            _ => (),
        }
        out.push(json!({"handler_key":key,"schema":{"name":mcp_prefixed_tool_name(server,key),"description":format!("{description} on {}",clean(server)),"parameters":p}}));
    }
    out
}
fn glob(name: &str, pattern: &str) -> bool {
    let chars: Vec<_> = name.chars().collect();
    let mut matches = vec![false; chars.len() + 1];
    matches[0] = true;
    let p: Vec<_> = pattern.chars().collect();
    let mut i = 0;
    while i < p.len() {
        let c = p[i];
        i += 1;
        if c == '*' {
            for j in 1..matches.len() {
                if matches[j - 1] {
                    matches[j] = true;
                }
            }
            continue;
        }
        let mut group = None;
        if c == '[' {
            let neg = p.get(i) == Some(&'!');
            let begin = i + usize::from(neg);
            let search = begin + usize::from(p.get(begin) == Some(&']'));
            if let Some(n) = p[search..].iter().position(|c| *c == ']') {
                group = Some((&p[begin..search + n], neg));
                i = search + n + 1;
            }
        }
        for j in (1..matches.len()).rev() {
            let v = chars[j - 1];
            let ok = if let Some((set, neg)) = group {
                let mut k = 0;
                let mut yes = false;
                while k < set.len() {
                    if k + 2 < set.len() && set[k + 1] == '-' {
                        yes |= set[k] <= v && v <= set[k + 2];
                        k += 3;
                    } else {
                        yes |= set[k] == v;
                        k += 1;
                    }
                }
                yes != neg
            } else {
                c == '?' || c == v
            };
            matches[j] = matches[j - 1] && ok;
        }
        matches[0] = false;
    }
    matches[chars.len()]
}
pub fn matches_name_filter(name: &str, patterns: &[String]) -> bool {
    patterns
        .iter()
        .any(|p| p == name || (p.contains(['*', '?', '[']) && glob(name, p)))
}
pub fn extract_tool_annotations(tool: &Value) -> Option<Value> {
    let a = &tool["annotations"];
    let mut out = Map::new();
    for (camel, snake) in [
        ("readOnlyHint", "read_only_hint"),
        ("destructiveHint", "destructive_hint"),
        ("idempotentHint", "idempotent_hint"),
        ("openWorldHint", "open_world_hint"),
    ] {
        if let Some(b) = mcp_field(a, camel, snake).as_bool() {
            out.insert(camel.into(), b.into());
        }
    }
    (!out.is_empty()).then_some(Value::Object(out))
}
pub fn format_mcp_tool_rows(server: &str, tools: &[Value]) -> Vec<Value> {
    tools.iter().map(|tool|{
        let mut s=clean(tool["description"].as_str().unwrap_or_default().trim());
        if s.chars().count()>200{s=s.chars().take(197).collect::<String>()+"...";}
        let mut row=json!({"name":tool["name"],"description":s,"schema_chars":convert_mcp_schema(server,tool).to_string().chars().count()});
        if let Some(a)=extract_tool_annotations(tool){row["annotations"]=a;}
        row
    }).collect()
}
pub fn config_fingerprint(cfg: &Value) -> String {
    let sorted = |k: &str| {
        let mut v = match &cfg["tools"][k] {
            Value::String(s) => s.chars().map(|c| c.to_string()).collect::<Vec<_>>(),
            Value::Array(a) => a
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
            _ => vec![],
        };
        v.sort();
        v
    };
    canonical_digest(&json!({"command":cfg["command"],"args":cfg["args"].as_array().cloned().unwrap_or_default(),
        "url":cfg["url"],"transport":cfg["transport"],"tools_include":sorted("include"),"tools_exclude":sorted("exclude")}))[..16].into()
}
#[derive(Default)]
pub struct SchemaCache(pub BTreeMap<String, Value>);
impl SchemaCache {
    pub fn get_cached_entry(
        &self,
        server: &str,
        fingerprint: &str,
        scope: Option<&str>,
        now: f64,
    ) -> Option<&Value> {
        let v = self.0.get(server)?;
        if v["fingerprint"] != fingerprint || v["cache_scope"].as_str() != scope {
            return None;
        }
        if let Some(ms) = v["ttl_ms"].as_f64() {
            let age = now - v["written_at"].as_f64()?;
            if !age.is_finite() || age < 0.0 || age * 1000.0 >= ms {
                return None;
            }
        }
        Some(v)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn write_cache_entry(
        &mut self,
        server: &str,
        fingerprint: &str,
        tools: &[Value],
        utility: &[Value],
        ttl_ms: Option<f64>,
        scope: Option<&str>,
        now: f64,
    ) {
        let mut v = json!({"fingerprint":fingerprint,"tools":tools,"utility_tools":utility,"cache_scope":scope});
        if let Some(ttl) = ttl_ms {
            if !ttl.is_finite() || !now.is_finite() {
                return;
            }
            v["written_at"] = json!(now);
            v["ttl_ms"] = json!(ttl);
        }
        self.0.insert(server.into(), v);
    }
}
pub fn is_reserved_mcp_meta_key(key: &str) -> bool {
    let Some((prefix, _)) = key.split_once('/') else {
        return false;
    };
    let lower = prefix.to_ascii_lowercase();
    let labels: Vec<_> = lower.split('.').collect();
    matches!(
        labels.as_slice(),
        ["io" | "org", "modelcontextprotocol", ..]
    ) || labels
        .windows(2)
        .any(|l| matches!(l[0], "mcp" | "modelcontextprotocol"))
}
pub fn strip_reserved_meta_keys(meta: &Value) -> Option<Value> {
    let mut m = meta.as_object()?.clone();
    m.retain(|k, _| !is_reserved_mcp_meta_key(k));
    (!m.is_empty()).then_some(Value::Object(m))
}
pub fn truncate_mcp_text_result(text: &str, max_chars: usize) -> String {
    let n = max_chars.min(MCP_HARD_RESULT_CAP_CHARS);
    let size = text.chars().count();
    if size <= n {
        return text.into();
    }
    let marker = "\n[MCP RESULT truncated]\n";
    if n <= marker.len() {
        return marker.chars().take(n).collect();
    }
    let keep = n - marker.len();
    text.chars().take(keep / 2).collect::<String>()
        + marker
        + &text
            .chars()
            .skip(size - keep + keep / 2)
            .collect::<String>()
}

crate::hermes_cli::config::readers! {
    Config {
        tools,
        command,
        args,
        url,
        transport,
    }
}

pub fn lookup_wav_mime_ext(key: &str) -> Option<&'static str> {
    match key {
        "audio/wav" | "audio/x-wav" | "audio/wave" => Some(".wav"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    Payload {
        result || "",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        fingerprint,
        ttl_ms,
        written_at,
    }
}

pub const MCP_TOOL_NAME_MAX_LENGTH: usize = 64;
pub const MCP_TOOL_NAME_HASH_LENGTH: usize = 8;
pub const MCP_RESOURCE_MAX_BYTES: usize = 50 * 1024 * 1024;
pub const MCP_NATIVE_IMAGE_MAX: usize = 4;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        args || [],
        tools || {},
    }
}

crate::native::inputs::required! {
    Part {
        image_url,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Entry {
        written_at ["written_at"],
    }
    Node {
        type_field ["type"],
    }
    Normalized {
        properties ["properties"],
    }
    Repaired {
        properties ["properties"],
        required ["required"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Normalized {
        type_field ["type"],
    }
    Repaired {
        required,
        type_field ["type"],
    }
}

crate::native::inputs::assign! {
    Entry {
        set_cache_scope ["cache_scope"],
        set_ttl_ms ["ttl_ms"],
        set_written_at ["written_at"],
    }
    Parameters {
        set_required ["required"],
    }
    Payload {
        set_result ["result"],
    }
    Repaired {
        set_properties ["properties"] => {},
        set_required ["required"],
        set_type ["type"] => "object",
    }
    Row {
        set_annotations ["annotations"],
    }
}

crate::native::inputs::checks! {
    Normalized {
        type_is_object ["type"] eq => "object",
    }
    Repaired {
        has_type ["type"] truthy,
        type_is_object ["type"] eq => "object",
    }
}
