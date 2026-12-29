//! Session-scoped bridge. Resolution is not authorization: dispatch remains in the registry / MCP policy.
use super::{
    registry::Owner,
    tool_labels::BRIDGE_TOOL_NAMES,
    tool_search_catalog::{
        build_catalog, build_catalog_listing_with_form, resolve_search, CatalogEntry, Scope,
    },
    toolsets::CLIENT_SURFACE_TOOLSETS,
};
use crate::session_rules::tool_call_entries::{normalize_tool_call_entries, Entry};
use serde_json::{json, Value};
use std::collections::BTreeSet;
type Checked<T> = Result<T, &'static str>;

fn tri(v: &Value) -> &'static str {
    let s = v
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| v.to_string());
    match s.trim().to_ascii_lowercase().as_str() {
        "true" | "on" | "1" | "yes" => "on",
        "false" | "off" | "0" | "no" => "off",
        _ => "auto",
    }
}
fn number(v: &Value, default: f64) -> f64 {
    v.as_f64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .filter(|n| n.is_finite())
        .unwrap_or(default)
}
pub struct ToolSearchConfig {
    pub enabled: &'static str,
    pub threshold_pct: f64,
    pub search_default_limit: usize,
    pub max_search_limit: usize,
    pub listing: &'static str,
    pub listing_max_tokens: usize,
    pub defer_tools: Option<BTreeSet<String>>,
}
impl ToolSearchConfig {
    pub fn from_raw(raw: &Value) -> Self {
        let max = number(&raw["max_search_limit"], 25.).clamp(1., 50.) as usize;
        Self {
            enabled: if raw == false {
                "off"
            } else {
                tri(&raw["enabled"])
            },
            threshold_pct: number(&raw["threshold_pct"], 5.).clamp(0., 100.),
            max_search_limit: max,
            search_default_limit: number(&raw["search_default_limit"], 5.).clamp(1., max as f64)
                as usize,
            listing: tri(&raw["listing"]),
            listing_max_tokens: number(&raw["listing_max_tokens"], 4000.).clamp(200., 60000.)
                as usize,
            defer_tools: raw["defer"].as_array().map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect()
            }),
        }
    }
}
pub fn should_activate(c: &ToolSearchConfig, tokens: usize, connections_granted: bool) -> bool {
    c.enabled != "off" && (tokens > 0 || connections_granted)
}
pub fn listing_token_budget(c: &ToolSearchConfig, context: usize) -> usize {
    c.listing_max_tokens.min(if context == 0 {
        10_000
    } else {
        (context as f64 * (c.threshold_pct / 100.)) as usize
    })
}
pub fn is_bridge_tool(name: &str) -> bool {
    BRIDGE_TOOL_NAMES.contains(&name)
}
pub fn is_deferrable_tool_name(scope: &Scope<'_>, cfg: &ToolSearchConfig, name: &str) -> bool {
    if is_bridge_tool(name) || cfg.enabled == "off" {
        return false;
    }
    let Some((entry, _)) = scope.lookup(name) else {
        return false;
    };
    if cfg
        .defer_tools
        .as_ref()
        .is_some_and(|set| set.contains(name))
    {
        return true;
    }
    !matches!(entry.owner, Owner::Builtin)
        && !CLIENT_SURFACE_TOOLSETS.contains(&entry.toolset.as_str())
        && entry.toolset != "onboarding"
}
pub fn classify_tools(
    scope: &Scope<'_>,
    cfg: &ToolSearchConfig,
) -> (Vec<CatalogEntry>, Vec<CatalogEntry>) {
    build_catalog(scope)
        .into_iter()
        .partition(|e| !is_deferrable_tool_name(scope, cfg, &e.name))
}
pub fn estimate_tokens_from_schemas(defs: &[Value]) -> usize {
    defs.iter()
        .map(|v| v.to_string().chars().count())
        .sum::<usize>()
        .div_ceil(4)
}
pub fn bridge_tool_schemas(listing: Option<&str>) -> Vec<Value> {
    let specs = [
        (
            "tool_search",
            format!(
                "Search tools available in this session. {}",
                listing.unwrap_or_default()
            ),
            "queries",
            json!({"queries":{"type":"array","items":{"type":"string"},"maxItems":7},"limit":{"type":"integer","minimum":1,"maximum":50}}),
        ),
        (
            "tool_describe",
            "Read the schemas of selected tools.".into(),
            "names",
            json!({"names":{"type":"array","items":{"type":"string"},"maxItems":10}}),
        ),
        (
            "tool_call",
            "Request a deferred tool operation. Each operation requires authorization.".into(),
            "calls",
            json!({"calls":{"type":"array","minItems":1,"items":{"type":"object","required":["name","arguments"],"properties":{"name":{"type":"string"},"arguments":{"type":"object"}}}}}),
        ),
    ];
    specs.into_iter().map(|(name,desc,key,props)|json!({"type":"function","function":{"name":name,"description":desc,
        "parameters":{"type":"object","properties":props,"required":[key],"additionalProperties":false}}})).collect()
}
pub fn assemble_tool_defs(
    scope: &Scope<'_>,
    cfg: &ToolSearchConfig,
    context: usize,
) -> Checked<Vec<Value>> {
    if !scope.current() {
        return Err("stale selection");
    }
    let (eager, deferred) = classify_tools(scope, cfg);
    let bridge = !deferred.is_empty() && BRIDGE_TOOL_NAMES.iter().all(|n| scope.bridge_allowed(n));
    let mut out = vec![];
    for entry in eager.iter().chain(deferred.iter().filter(|_| !bridge)) {
        let (_, schema) = scope.lookup(&entry.name).ok_or("tool unavailable")?;
        out.push(json!({"type":"function","function":schema}));
    }
    if bridge {
        let listing = if cfg.listing == "off" {
            None
        } else {
            build_catalog_listing_with_form(&deferred, listing_token_budget(cfg, context)).0
        };
        out.extend(bridge_tool_schemas(listing.as_deref()));
    }
    if !scope.current() {
        return Err("stale selection");
    }
    Ok(out)
}
fn strings(v: &Value, dedupe: bool, max: usize) -> Checked<Vec<String>> {
    let items = if v.is_string() {
        std::slice::from_ref(v)
    } else {
        v.as_array().ok_or("expected string array")?.as_slice()
    };
    let mut out = Vec::new();
    for item in items {
        let s = item.as_str().ok_or("expected string")?.trim();
        if s.len() > 4096 {
            return Err("input too long");
        }
        if !s.is_empty() && (!dedupe || !out.iter().any(|v| v == s)) {
            out.push(s.to_owned())
        }
        if out.len() > max {
            return Err("too many entries");
        }
    }
    if out.is_empty() {
        return Err("nonempty list required");
    }
    Ok(out)
}
#[derive(Default)]
pub struct SearchLedger {
    shown: BTreeSet<String>,
    misses: usize,
    turn: Option<(String, String, String)>,
}
impl SearchLedger {
    pub fn refused(&self) -> bool {
        self.misses >= 6
    }
    fn observe(&mut self, names: &[String]) -> bool {
        let fresh = names.iter().any(|s| !self.shown.contains(s));
        self.shown.extend(names.iter().cloned());
        self.misses = if fresh {
            0
        } else {
            self.misses.saturating_add(1)
        };
        self.misses >= 3
    }
}
pub fn dispatch_tool_search(
    scope: &Scope<'_>,
    cfg: &ToolSearchConfig,
    args: &Value,
    ledger: &mut SearchLedger,
) -> Checked<Value> {
    if !scope.bridge_allowed("tool_search") || cfg.enabled == "off" {
        return Err("search unavailable");
    }
    let turn = (
        scope.ctx.session_key.clone(),
        scope.ctx.turn_id.clone(),
        scope.ctx.requester_id.clone(),
    );
    if scope.ctx.turn_id.is_empty() || ledger.turn.as_ref() != Some(&turn) {
        *ledger = SearchLedger {
            turn: Some(turn),
            ..Default::default()
        }
    }
    let queries = strings(&args["queries"], false, 7)?;
    let limit = number(&args["limit"], cfg.search_default_limit as f64)
        .clamp(1., cfg.max_search_limit.max(1) as f64) as usize;
    let (loaded, deferred) = classify_tools(scope, cfg);
    let mut tools = json!({});
    let mut results = vec![];
    let refused = ledger.refused();
    for query in &queries {
        let safe = (scope.preview)(query).unwrap_or_default();
        if refused {
            results.push(json!({"query":safe,"outcome":"none","matches":[],"refused":true}));
            continue;
        }
        let hits = resolve_search(&deferred, query, limit);
        let mut names = Vec::new();
        let mut direct = Vec::new();
        let mut outcome = if hits.iter().any(|h| h.strong) {
            "found"
        } else if hits.is_empty() {
            "none"
        } else {
            "partial"
        };
        if outcome != "found" {
            for hit in resolve_search(&loaded, query, 2)
                .into_iter()
                .filter(|h| h.strong)
            {
                scope.lookup(&hit.entry.name).ok_or("tool unavailable")?;
                direct.push(hit.entry.name.clone());
            }
            if !direct.is_empty() {
                outcome = "loaded"
            }
        }
        if direct.is_empty() {
            for hit in hits {
                let entry = hit.entry;
                let (_, schema) = scope.lookup(&entry.name).ok_or("tool unavailable")?;
                names.push(entry.name.clone());
                let required = schema["parameters"]["required"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                tools[entry.name.as_str()] = json!({"source":entry.source,"source_name":entry.source_name,
                    "description":entry.description.chars().take(500).collect::<String>(),"required":required});
            }
        }
        let mut group = json!({"query":safe,"outcome":outcome,"matches":names});
        if !direct.is_empty() {
            group["loaded"] = json!(direct);
            names.extend(direct)
        }
        if ledger.observe(&names) {
            group["notice"] =
                json!("No new tools. Stop rephrasing this request and use another approach.")
        }
        results.push(group);
    }
    if !scope.current() {
        return Err("stale selection");
    }
    Ok(
        json!({"queries":results.iter().map(|v|&v["query"]).collect::<Vec<_>>(),"total_available":deferred.len(),"tools":tools,"results":results}),
    )
}
pub fn dispatch_tool_describe(
    scope: &Scope<'_>,
    cfg: &ToolSearchConfig,
    args: &Value,
) -> Checked<Value> {
    if !scope.bridge_allowed("tool_describe") || cfg.enabled == "off" {
        return Err("description unavailable");
    }
    let mut tools = json!({});
    let mut unavailable = false;
    for name in strings(&args["names"], true, 10)? {
        if !is_deferrable_tool_name(scope, cfg, &name) {
            unavailable = true;
            continue;
        }
        let (_, schema) = scope.lookup(&name).ok_or("tool unavailable")?;
        let description =
            (scope.preview)(schema["description"].as_str().unwrap_or_default()).unwrap_or_default();
        tools[name.as_str()] = json!({"description":description,"parameters":schema["parameters"]});
    }
    if !scope.current() {
        return Err("stale selection");
    }
    Ok(json!({"tools":tools,"unavailable":unavailable}))
}
fn validate(schema: &Value, v: &Value, depth: usize) -> Checked<()> {
    if depth > 64 || schema == false || schema.get("$ref").is_some() {
        return Err("unsupported schema");
    }
    if let Some(kind) = schema["type"].as_str() {
        let ok = match kind {
            "object" => v.is_object(),
            "array" => v.is_array(),
            "integer" => v.is_i64() || v.is_u64(),
            "number" => v.is_number(),
            "string" => v.is_string(),
            "boolean" => v.is_boolean(),
            "null" => v.is_null(),
            _ => false,
        };
        if !ok {
            return Err("invalid argument type");
        }
    }
    if schema.get("const").is_some_and(|c| c != v)
        || schema["enum"].as_array().is_some_and(|a| !a.contains(v))
    {
        return Err("invalid argument choice");
    }
    if let Some(obj) = v.as_object() {
        if schema["required"].as_array().is_some_and(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .any(|k| !obj.contains_key(k))
        }) {
            return Err("required argument missing");
        }
        for (k, item) in obj {
            if let Some(child) = schema["properties"].get(k) {
                validate(child, item, depth + 1)?
            } else if let Some(extra) = schema.get("additionalProperties") {
                validate(extra, item, depth + 1)?
            }
        }
    }
    if let Some(items) = v.as_array() {
        if let Some(child) = schema.get("items") {
            for item in items {
                validate(child, item, depth + 1)?
            }
        }
        if schema["minItems"]
            .as_u64()
            .is_some_and(|n| n > items.len() as u64)
            || schema["maxItems"]
                .as_u64()
                .is_some_and(|n| n < items.len() as u64)
        {
            return Err("invalid item count");
        }
    }
    if let Some(n) = v.as_f64() {
        if schema["minimum"].as_f64().is_some_and(|x| n < x)
            || schema["maximum"].as_f64().is_some_and(|x| n > x)
            || schema["exclusiveMinimum"].as_f64().is_some_and(|x| n <= x)
            || schema["exclusiveMaximum"].as_f64().is_some_and(|x| n >= x)
        {
            return Err("number out of range");
        }
    }
    Ok(())
}
pub fn validate_deferred_call_args(
    scope: &Scope<'_>,
    cfg: &ToolSearchConfig,
    name: &str,
    args: &Value,
) -> Checked<()> {
    if !args.is_object() || !is_deferrable_tool_name(scope, cfg, name) {
        return Err("unavailable deferred call");
    }
    let (entry, schema) = scope.lookup(name).ok_or("tool unavailable")?;
    let target = super::arg_validation::ToolEntry::new(name, schema, entry.is_builtin());
    if super::arg_validation::check_tool_args(Some(&target), args)
        .0
        .is_some()
    {
        return Err("invalid arguments");
    }
    validate(&schema["parameters"], args, 0)
}
pub fn resolve_underlying_call(
    scope: &Scope<'_>,
    cfg: &ToolSearchConfig,
    args: &Value,
) -> Checked<Vec<Entry>> {
    if !scope.bridge_allowed("tool_call") {
        return Err("call unavailable");
    }
    let entries = normalize_tool_call_entries(args).map_err(|_| "invalid tool call")?;
    if entries.len() > 1 && entries.iter().any(|e| !e.name.starts_with("connectors__")) {
        return Err("local batches unavailable");
    }
    for e in &entries {
        validate_deferred_call_args(scope, cfg, &e.name, &e.arguments)?
    }
    Ok(entries)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ranges() {
        let cfg = ToolSearchConfig::from_raw(&json!({"threshold_pct":5,"max_search_limit":3}));
        assert_eq!(listing_token_budget(&cfg, 10000), 500);
        assert_eq!(cfg.search_default_limit, 3);
        assert!(validate(&json!({"type":"object","required":["key"]}), &json!({}), 0).is_err());
    }
    #[test]
    fn never_expose_denied_entries() {
        use crate::approval::context::ApprovalContext;
        use crate::tools::registry::{ToolEntry, ToolRegistry};
        let ctx = ApprovalContext {
            session_key: "session".into(),
            ..Default::default()
        };
        let mut registry = ToolRegistry::default();
        let mut defs = std::collections::BTreeMap::new();
        for name in ["visible_item", "hidden_item"] {
            let schema = json!({"name":name,"description":"item","parameters":{"type":"object"}});
            registry
                .register(
                    None,
                    ToolEntry::new(
                        name,
                        "inventory",
                        schema.clone(),
                        Owner::Plugin("inventory".into()),
                        |_| String::new(),
                    ),
                    false,
                )
                .unwrap();
            defs.insert(name.into(), schema);
        }
        let selection = registry.select(&ctx, defs);
        let scope = Scope {
            registry: &registry,
            ctx: &ctx,
            selection: &selection,
            visible: &|_, name| name != "hidden_item",
            preview: &|s| Some(s.into()),
        };
        let config = ToolSearchConfig::from_raw(&Value::Null);
        let defs = assemble_tool_defs(&scope, &config, 10000).unwrap();
        assert!(!json!(defs).to_string().contains("hidden_item"));
        let args = json!({"names":["visible_item","hidden_item"]});
        let result = dispatch_tool_describe(&scope, &config, &args)
            .unwrap()
            .to_string();
        assert!(!result.contains("hidden_item"));
        assert!(result.contains("visible_item"));
    }
}
