//! Session-scoped bridge. Resolution is not authorization: dispatch remains in the registry / MCP policy.
use super::{
    registry::Owner,
    tool_labels::BRIDGE_TOOL_NAMES,
    tool_search_catalog::{
        build_catalog, build_catalog_listing_with_form, resolve_with_loaded, CatalogEntry, Scope,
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
const DEFAULT_DEFER: &[&str] = &[
    "computer_use",
    "session_search",
    "image_generate",
    "todo_list",
    "process_manage",
    "cronjob_manage",
    "browser_vault",
    "text_to_speech",
    "drive_preview",
    "gui_tour",
    "desktop_preview",
    "annotate_preview",
    "manage_catalog",
    "show_tip",
    "desktop_project",
    "close_terminal",
    "set_theme",
    "read_terminal",
    "read_window_below",
    "focus_pane",
];
#[derive(Clone, Debug)]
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
        .map_or_else(|| DEFAULT_DEFER.contains(&name), |set| set.contains(name))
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
                "Search for available tools with up to seven distinct queries. Call loaded tools directly. Inspect other matches with tool_describe and invoke them with tool_call. {}",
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
            "Request one deferred operation by exact name. Supply its arguments as an object. Each operation requires authorization.".into(),
            "calls",
            json!({"calls":{"type":"array","minItems":1,"items":{"type":"object","required":["name","arguments"],"properties":{"name":{"type":"string"},"arguments":{"type":"object"}}}}}),
        ),
    ];
    specs.into_iter().map(|(name,desc,key,props)|json!({"type":"function","function":{"name":name,"description":desc,
        "parameters":{"type":"object","properties":props,"required":[key],"additionalProperties":false}}})).collect()
}
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AssemblyStats {
    pub activated: bool,
    pub deferred_count: usize,
    pub deferred_tokens: usize,
    pub threshold_tokens: usize,
    pub tier: u8,
    pub listing_form: &'static str,
}
pub struct AssemblyResult {
    pub tool_defs: Vec<Value>,
    pub stats: AssemblyStats,
}
pub fn assemble_tool_defs(
    scope: &Scope<'_>,
    cfg: &ToolSearchConfig,
    context: usize,
) -> Checked<Vec<Value>> {
    Ok(assemble(scope, cfg, context)?.tool_defs)
}
pub fn assemble(
    scope: &Scope<'_>,
    cfg: &ToolSearchConfig,
    context: usize,
) -> Checked<AssemblyResult> {
    if !scope.current() {
        return Err("stale selection");
    }
    let (eager, deferred) = classify_tools(scope, cfg);
    let definition = |e: &CatalogEntry| -> Checked<Value> {
        let (_, schema) = scope.lookup(&e.name).ok_or("tool unavailable")?;
        Ok(json!({"type":"function","function":schema}))
    };
    let mut out = eager.iter().map(definition).collect::<Checked<Vec<_>>>()?;
    let delayed = deferred
        .iter()
        .map(definition)
        .collect::<Checked<Vec<_>>>()?;
    let tokens = estimate_tokens_from_schemas(&delayed);
    let active = should_activate(cfg, tokens, false)
        && BRIDGE_TOOL_NAMES.iter().all(|n| scope.bridge_allowed(n));
    let mut stats = AssemblyStats {
        activated: active,
        deferred_count: delayed.len(),
        deferred_tokens: tokens,
        threshold_tokens: listing_token_budget(cfg, context),
        tier: 0,
        listing_form: "none",
    };
    if active {
        let (listing, form) = if cfg.listing == "off" {
            (None, "none")
        } else {
            build_catalog_listing_with_form(&deferred, stats.threshold_tokens)
        };
        stats.listing_form = form;
        stats.tier = if matches!(form, "full" | "names" | "mixed") {
            1
        } else {
            2
        };
        let mut bridge = bridge_tool_schemas(listing.as_deref());
        bridge[0]["function"]["parameters"]["properties"]["limit"]["maximum"] =
            cfg.max_search_limit.into();
        bridge[2]["function"]["parameters"]["properties"]["calls"]["maxItems"] = 1.into();
        out.extend(bridge);
    } else {
        out.extend(delayed)
    }
    if !scope.current() {
        return Err("stale selection");
    }
    Ok(AssemblyResult {
        tool_defs: out,
        stats,
    })
}

pub fn session_tool_names(defs: &[Value]) -> BTreeSet<String> {
    defs.iter()
        .filter_map(|d| d["function"]["name"].as_str())
        .filter(|n| !n.is_empty() && !is_bridge_tool(n))
        .map(str::to_owned)
        .collect()
}
pub fn scoped_deferrable_names(scope: &Scope<'_>, cfg: &ToolSearchConfig) -> BTreeSet<String> {
    scope
        .selection
        .definitions
        .keys()
        .filter(|name| is_deferrable_tool_name(scope, cfg, name))
        .cloned()
        .collect()
}
/// Resolve a single local entry without mutating history, invoking the
/// handler, or consulting any registry outside this selection.
pub fn prepare_local_call(
    scope: &Scope<'_>,
    cfg: &ToolSearchConfig,
    envelope: &Value,
) -> Result<Entry, Value> {
    prepare_rewritten_call(scope, cfg, envelope, |_, args| Ok(args.clone()))
}
pub(crate) fn prepare_rewritten_call(
    scope: &Scope<'_>,
    cfg: &ToolSearchConfig,
    envelope: &Value,
    rewrite: impl FnOnce(&str, &Value) -> Result<Value, Value>,
) -> Result<Entry, Value> {
    let reject = |message: &str| json!({"error":message,"executed":false});
    if cfg.enabled == "off" || !scope.bridge_allowed("tool_call") {
        return Err(reject("call unavailable"));
    }
    if envelope.get("calls").is_some()
        && (envelope.get("name").is_some() || envelope.get("arguments").is_some())
    {
        return Err(reject("ambiguous tool call"));
    }
    let mut entries =
        normalize_tool_call_entries(envelope).map_err(|_| reject("invalid tool call envelope"))?;
    if entries.len() != 1 {
        return Err(reject("Use one local tool per tool_call."));
    }
    let mut entry = entries.pop().ok_or_else(|| reject("missing call"))?;
    if entry.name.starts_with("connectors__") || is_bridge_tool(&entry.name) {
        return Err(reject("tool unavailable"));
    }
    let (target, schema) = scope
        .lookup(&entry.name)
        .ok_or_else(|| reject("tool unavailable"))?;
    if !is_deferrable_tool_name(scope, cfg, &entry.name) {
        return Err(reject("Already loaded. Call the tool directly."));
    }
    entry.arguments = checked_arguments(
        schema,
        target.is_builtin().then_some(&target.schema),
        &rewrite(&entry.name, &entry.arguments)?,
    )
    .map_err(|e| e.response())?;
    if !scope.current() {
        return Err(reject("stale selection"));
    }
    Ok(entry)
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
/// Turn-local counters. No queries, tool names, arguments or requester identifiers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SearchUsage {
    pub calls: usize,
    pub queries: usize,
    pub hits: usize,
    pub no_hits: usize,
    pub loaded: usize,
    pub partial: usize,
    pub refused: usize,
}
impl SearchUsage {
    fn record(&mut self, results: &[Value], hits: usize, refused: bool) {
        self.calls = self.calls.saturating_add(1);
        self.queries = self.queries.saturating_add(results.len());
        self.hits = self.hits.saturating_add(hits);
        self.no_hits = self.no_hits.saturating_add(usize::from(hits == 0));
        self.refused = self.refused.saturating_add(usize::from(refused));
        for row in results {
            match row["outcome"].as_str() {
                Some("loaded") => self.loaded = self.loaded.saturating_add(1),
                Some("partial") => self.partial = self.partial.saturating_add(1),
                _ => (),
            }
        }
    }
}
#[derive(Clone, Default)]
pub struct SearchLedger {
    usage: SearchUsage,
    shown: BTreeSet<String>,
    misses: usize,
    turn: Option<(String, String, String)>,
}
impl SearchLedger {
    pub fn usage(&self) -> SearchUsage {
        self.usage
    }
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
    let queries = strings(&args["queries"], false, 7)?;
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
    let limit = number(&args["limit"], cfg.search_default_limit as f64)
        .clamp(1., cfg.max_search_limit.max(1) as f64) as usize;
    let (loaded, deferred) = classify_tools(scope, cfg);
    let sources = super::tool_search_catalog::source_summary(&deferred);
    let mut tools = json!({});
    let mut results = vec![];
    let refused = ledger.refused();
    for query in &queries {
        let safe = (scope.preview)(query).unwrap_or_default();
        if refused {
            results.push(json!({"query":safe,"outcome":"none","matches":[],"refused":true,"notice":"Search stopped for this turn. Use another approach."}));
            continue;
        }
        let resolution = resolve_with_loaded(&deferred, &loaded, query, limit);
        let hits = resolution.hits;
        let mut names = Vec::new();
        let mut tiers = json!({});
        let mut partial = false;
        let direct = resolution.loaded;
        let outcome = resolution.outcome;
        for name in &direct {
            scope.lookup(name).ok_or("tool unavailable")?;
        }
        if direct.is_empty() {
            for hit in hits {
                let entry = hit.entry;
                partial |= !hit.strong;
                tiers[entry.name.as_str()] = json!({"tier":if hit.strong{"strong"}else{"partial"},"missing":hit.missing.iter().filter_map(|s|(scope.preview)(s)).collect::<Vec<_>>()});
                let (_, schema) = scope.lookup(&entry.name).ok_or("tool unavailable")?;
                names.push(entry.name.clone());
                let required: Vec<String> = schema["parameters"]["required"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .take(32)
                    .map(|s| s.chars().take(64).collect())
                    .collect();
                tools[entry.name.as_str()] = json!({"source":entry.source,"source_name":entry.source_name,
                    "description":entry.description.chars().take(500).collect::<String>(),"required":required});
            }
        }
        let mut group = json!({"query":safe,"outcome":outcome,"matches":names});
        if !direct.is_empty() {
            group["hint"] = json!("Already loaded. Call the tool directly.");
            group["loaded"] = json!(direct);
            names.extend(direct)
        }
        if !resolution.unmatched.is_empty() {
            // A masked query must not be recoverable from individual terms.
            if safe == *query {
                group["unmatched"] = json!(resolution.unmatched)
            }
        }
        if partial && safe == *query {
            group["match"] = tiers;
        }
        if matches!(outcome, "partial" | "none") {
            let mut hint = if outcome == "none" {
                if !sources.is_empty() {
                    group["available_sources"] = json!(sources);
                }
                "No match. Try another approach.".to_owned()
            } else {
                "Check the closest matches before use.".to_owned()
            };
            if super::tool_search_catalog::asks_to_publish(query) {
                hint.push_str(
                    " Do not publish files to a public service without explicit permission.",
                )
            }
            group["hint"] = hint.into();
        }
        if !scope.ctx.turn_id.is_empty() && ledger.observe(&names) {
            group["notice"] =
                json!("No new tools. Stop rephrasing this request and use another approach.")
        }
        results.push(group);
    }
    if !scope.current() {
        return Err("stale selection");
    }
    ledger
        .usage
        .record(&results, tools.as_object().map_or(0, |m| m.len()), refused);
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
    let mut not_found = 0;
    let mut errors = json!({});
    for name in strings(&args["names"], true, 10)? {
        if !is_deferrable_tool_name(scope, cfg, &name) {
            let safe = (scope.preview)(&name).unwrap_or_default();
            if scope.lookup(&name).is_some() {
                errors[safe] = json!("Already loaded. Call the tool directly.")
            } else {
                not_found += 1
            }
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
    let mut response = json!({"tools":tools,"unavailable":not_found>0||errors!=json!({})});
    if not_found > 0 {
        response["not_found_count"] = json!(not_found);
        response["hint"] = json!("Refresh the list with tool_search.")
    }
    if errors != json!({}) {
        response["errors"] = errors
    }
    Ok(response)
}
/// A repair hint contains schema paths, never values supplied by the caller.
#[derive(Debug, PartialEq, Eq)]
pub struct ArgumentProblem {
    pub path: String,
    pub constraint: &'static str,
    pub message: &'static str,
}
impl ArgumentProblem {
    fn at(path: &str, constraint: &'static str, message: &'static str) -> Self {
        Self {
            path: path.into(),
            constraint,
            message,
        }
    }
    pub fn response(&self) -> Value {
        json!({"error":self.message,"path":self.path,"constraint":self.constraint,"executed":false,
        "hint":"Check the parameters with tool_describe and retry tool_call with corrected arguments."})
    }
}
type Validation = Result<(), ArgumentProblem>;
fn property_path(base: &str, key: &str) -> String {
    let mut bytes = key.bytes();
    if bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        format!("{base}.{key}")
    } else {
        format!("{base}[{}]", json!(key))
    }
}
fn type_matches(kind: &Value, v: &Value) -> bool {
    match kind.as_str() {
        Some("object") => v.is_object(),
        Some("array") => v.is_array(),
        Some("integer") => v.is_i64() || v.is_u64() || v.as_f64().is_some_and(|n| n.fract() == 0.),
        Some("number") => v.is_number(),
        Some("boolean") => v.is_boolean(),
        Some("string") => v.is_string(),
        Some("null") => v.is_null(),
        _ => false,
    }
}
fn compare_numbers(a: &Value, b: &Value) -> Option<std::cmp::Ordering> {
    let integer = |x: &Value| {
        x.as_i64()
            .map(i128::from)
            .or_else(|| x.as_u64().map(i128::from))
    };
    if let (Some(x), Some(y)) = (integer(a), integer(b)) {
        return Some(x.cmp(&y));
    }
    a.as_f64()?.partial_cmp(&b.as_f64()?)
}
fn check_length(
    schema: &Value,
    path: &str,
    n: usize,
    min: &'static str,
    max: &'static str,
    skip_max: bool,
) -> Validation {
    if schema[min].as_u64().is_some_and(|m| (n as u64) < m) {
        return Err(ArgumentProblem::at(
            path,
            min,
            "too few elements or characters",
        ));
    }
    if !skip_max && schema[max].as_u64().is_some_and(|m| n as u64 > m) {
        return Err(ArgumentProblem::at(
            path,
            max,
            "too many elements or characters",
        ));
    }
    Ok(())
}

/// Bound both recursion and branching. A schema may contain local pointers
/// but can never cause a file read or a network request.
struct SchemaCheck<'a> {
    root: &'a Value,
    own: &'a Value,
    remaining: usize,
}
impl SchemaCheck<'_> {
    fn visit(&mut self, s: &Value, own: &Value, v: &Value, path: &str, depth: usize) -> Validation {
        let fail = |key, message| ArgumentProblem::at(path, key, message);
        if depth > 64 || self.remaining == 0 || path.len() > 8192 {
            return Err(fail("budget", "schema validation limit exceeded"));
        }
        self.remaining -= 1;
        if s == true {
            return Ok(());
        }
        if s == false {
            return Err(fail("false", "value not allowed"));
        }
        if !s.is_object() {
            return Err(fail("schema", "invalid parameter schema"));
        }
        if let Some(reference) = s.get("$ref") {
            let pointer = reference
                .as_str()
                .and_then(super::schema_sanitizer::pointer)
                .filter(|r| r.is_empty() || r.starts_with('/'))
                .ok_or_else(|| fail("$ref", "non-local reference unavailable"))?;
            let target = self
                .root
                .pointer(&pointer)
                .ok_or_else(|| fail("$ref", "unresolved local schema"))?;
            self.visit(
                target,
                self.own.pointer(&pointer).unwrap_or(&Value::Null),
                v,
                path,
                depth + 1,
            )?;
        }
        let nullable = v.is_null() && s["nullable"] == true;
        if let Some(kind) = s.get("type") {
            if !nullable
                && !type_matches(kind, v)
                && !kind
                    .as_array()
                    .is_some_and(|a| a.iter().any(|k| type_matches(k, v)))
            {
                return Err(fail("type", "invalid argument type"));
            }
        } else if nullable {
            return Ok(());
        }
        if s.get("const").is_some_and(|c| c != v) {
            return Err(fail("const", "invalid argument choice"));
        }
        if s["enum"].as_array().is_some_and(|a| !a.contains(v)) {
            return Err(fail("enum", "invalid argument choice"));
        }
        for key in ["allOf", "oneOf", "anyOf"] {
            if let Some(list) = s[key].as_array() {
                let mut hits = 0;
                for (i, branch) in list.iter().enumerate() {
                    let check = self.visit(branch, &own[key][i], v, path, depth + 1);
                    if key == "allOf" {
                        check?;
                        continue;
                    }
                    if Self::matched(check)? {
                        hits += 1
                    }
                }
                if key == "anyOf" && hits == 0 || key == "oneOf" && hits != 1 {
                    return Err(fail(key, "no unique matching parameter shape"));
                }
            }
        }
        if let Some(not) = s.get("not") {
            if Self::matched(self.visit(not, &own["not"], v, path, depth + 1))? {
                return Err(fail("not", "excluded parameter shape"));
            }
        }
        if let Some(cond) = s.get("if") {
            let key = if Self::matched(self.visit(cond, &own["if"], v, path, depth + 1))? {
                "then"
            } else {
                "else"
            };
            if let Some(branch) = s.get(key) {
                self.visit(branch, &own[key], v, path, depth + 1)?
            }
        }
        if let Some(obj) = v.as_object() {
            check_length(s, path, obj.len(), "minProperties", "maxProperties", false)?;
            if let Some(required) = s["required"].as_array() {
                for key in required.iter().filter_map(Value::as_str) {
                    if !obj.contains_key(key) {
                        return Err(ArgumentProblem::at(
                            &property_path(path, key),
                            "required",
                            "required argument missing",
                        ));
                    }
                }
            }
            if let Some(deps) = s["dependentRequired"].as_object() {
                for (k, required) in deps {
                    if obj.contains_key(k)
                        && required.as_array().is_some_and(|a| {
                            a.iter()
                                .filter_map(Value::as_str)
                                .any(|key| !obj.contains_key(key))
                        })
                    {
                        return Err(fail("dependentRequired", "related argument missing"));
                    }
                }
            }
            // Draft-07 uses "dependencies" for both property lists and
            // conditional schemas. Later drafts split the two forms.
            for keyword in ["dependencies", "dependentSchemas"] {
                if let Some(rules) = s[keyword].as_object() {
                    for (trigger, rule) in rules {
                        if !obj.contains_key(trigger) {
                            continue;
                        }
                        if keyword == "dependencies" && rule.is_array() {
                            if rule
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(Value::as_str)
                                .any(|key| !obj.contains_key(key))
                            {
                                return Err(fail(keyword, "related argument missing"));
                            }
                        } else {
                            self.visit(rule, &own[keyword][trigger], v, path, depth + 1)?
                        }
                    }
                }
            }
            for (key, item) in obj {
                let child_path = property_path(path, key);
                if let Some(rule) = s.get("propertyNames") {
                    self.visit(
                        rule,
                        &own["propertyNames"],
                        &json!(key),
                        &child_path,
                        depth + 1,
                    )?
                }
                let mut found = false;
                if let Some(rule) = s["properties"].get(key) {
                    self.visit(rule, &own["properties"][key], item, &child_path, depth + 1)?;
                    found = true;
                }
                if let Some(patterns) = s["patternProperties"].as_object() {
                    for (pattern, rule) in patterns {
                        if self.pattern(pattern, key, path)? {
                            self.visit(
                                rule,
                                &own["patternProperties"][pattern],
                                item,
                                &child_path,
                                depth + 1,
                            )?;
                            found = true;
                        }
                    }
                }
                if !found {
                    if let Some(rule) = s.get("additionalProperties") {
                        if rule == false {
                            return Err(ArgumentProblem::at(
                                &child_path,
                                "additionalProperties",
                                "unexpected argument",
                            ));
                        }
                        self.visit(
                            rule,
                            &own["additionalProperties"],
                            item,
                            &child_path,
                            depth + 1,
                        )?
                    }
                }
            }
        }
        if let Some(items) = v.as_array() {
            let handler_limit = s["minItems"] != s["maxItems"] && own["maxItems"] == s["maxItems"];
            check_length(s, path, items.len(), "minItems", "maxItems", handler_limit)?;
            if s["uniqueItems"] == true {
                let mut seen = BTreeSet::new();
                for item in items {
                    if !seen.insert(item.to_string()) {
                        return Err(fail("uniqueItems", "duplicate array item"));
                    }
                }
            }
            let mut contains = 0;
            for (i, item) in items.iter().enumerate() {
                let sub = format!("{path}[{i}]");
                if let Some(rule) = s["prefixItems"].get(i) {
                    self.visit(rule, &own["prefixItems"][i], item, &sub, depth + 1)?
                } else if s["items"].is_array() {
                    if let Some(rule) = s["items"].get(i) {
                        self.visit(rule, &own["items"][i], item, &sub, depth + 1)?
                    } else if let Some(rule) = s.get("additionalItems") {
                        if rule == false {
                            return Err(fail("additionalItems", "extra tuple item"));
                        }
                        self.visit(rule, &own["additionalItems"], item, &sub, depth + 1)?
                    }
                } else if let Some(rule) = s.get("items") {
                    self.visit(rule, &own["items"], item, &sub, depth + 1)?
                }
                if let Some(rule) = s.get("contains") {
                    if Self::matched(self.visit(rule, &own["contains"], item, &sub, depth + 1))? {
                        contains += 1u64
                    }
                }
            }
            if s.get("contains").is_some()
                && (contains < s["minContains"].as_u64().unwrap_or(1)
                    || contains > s["maxContains"].as_u64().unwrap_or(u64::MAX))
            {
                return Err(fail("contains", "invalid count of matching items"));
            }
        }
        if let Some(text) = v.as_str() {
            check_length(
                s,
                path,
                text.chars().count(),
                "minLength",
                "maxLength",
                false,
            )?;
            if let Some(pattern) = s["pattern"].as_str() {
                if !self.pattern(pattern, text, path)? {
                    return Err(fail("pattern", "invalid string format"));
                }
            }
        }
        if v.is_number() {
            for key in ["minimum", "exclusiveMinimum", "maximum", "exclusiveMaximum"] {
                let Some(ord) = compare_numbers(v, &s[key]) else {
                    continue;
                };
                let bad = match key {
                    "minimum" => ord.is_lt(),
                    "exclusiveMinimum" => !ord.is_gt(),
                    "maximum" => ord.is_gt() && own[key] != s[key],
                    _ => !ord.is_lt() && own[key] != s[key],
                };
                if bad {
                    return Err(fail(key, "number out of range"));
                }
            }
            if let Some(m) = s["multipleOf"].as_f64() {
                let ratio = v.as_f64().unwrap_or(f64::NAN) / m;
                if m <= 0.
                    || !ratio.is_finite()
                    || (ratio - ratio.round()).abs() > f64::EPSILON * ratio.abs() * 2.
                {
                    return Err(fail("multipleOf", "invalid numeric increment"));
                }
            }
        }
        Ok(())
    }
    fn matched(result: Validation) -> Result<bool, ArgumentProblem> {
        match result {
            Ok(()) => Ok(true),
            Err(e) if matches!(e.constraint, "budget" | "schema" | "$ref") => Err(e),
            Err(_) => Ok(false),
        }
    }
    fn pattern(&mut self, pattern: &str, text: &str, path: &str) -> Result<bool, ArgumentProblem> {
        let cost = pattern
            .len()
            .saturating_add(1)
            .saturating_mul(text.len() / 256 + 1);
        self.remaining = self.remaining.checked_sub(cost).ok_or_else(|| {
            ArgumentProblem::at(path, "budget", "pattern validation limit exceeded")
        })?;
        regex_lite::RegexBuilder::new(pattern)
            .size_limit(256 * 1024)
            .build()
            .map(|re| re.is_match(text))
            .map_err(|_| ArgumentProblem::at(path, "schema", "unsupported regular expression"))
    }
}

/// Apply the same coercion as direct dispatch on a private copy. Only a
/// built-in handler's own upper limits may be enforced by that handler.
pub fn checked_arguments(
    schema: &Value,
    own: Option<&Value>,
    args: &Value,
) -> Result<Value, ArgumentProblem> {
    if !args.is_object() {
        return Err(ArgumentProblem::at("arguments", "type", "expected object"));
    }
    let mut candidate = args.clone();
    let Some(params) = schema.get("parameters").filter(|s| !s.is_null()) else {
        return Ok(candidate);
    };
    super::arg_coercion::coerce_tool_args(params, &mut candidate, schema["strict"] == true);
    let own = own
        .and_then(|s| s.get("parameters"))
        .unwrap_or(&Value::Null);
    SchemaCheck {
        root: params,
        own,
        remaining: 32768,
    }
    .visit(params, own, &candidate, "arguments", 0)?;
    Ok(candidate)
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
    checked_arguments(schema, entry.is_builtin().then_some(&entry.schema), args)
        .map(|_| ())
        .map_err(|e| e.message)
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
crate::hermes_cli::config::readers! {
    ToolsCfg {
        tool_search,
    }
    Cfg {
        model,
    }
    ModelCfg {
        model,
        default,
        context_length,
        provider,
        base_url,
    }
}

pub fn matches_schema_literal_keys(value: &str) -> bool {
    matches!(value, "const" | "default" | "enum" | "example" | "examples")
}

crate::native::inputs::fields! {
    Args {
        limit,
    }
    Params {
        required,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Node {
        nullable,
    }
}

pub const ECHO_ARGS_MAX_CHARS: usize = 1500;
pub const MAX_QUERIES_PER_CALL: usize = 7;
pub const MAX_DESCRIBE_NAMES_PER_CALL: usize = 10;
pub const MAX_TRACKED_TURNS: usize = 256;

crate::native::inputs::fields! {
    @module runtime_inputs;
    ModelCfg {
        base_url || "",
        default_field ["default"] || "",
        provider || "",
    }
    Raw {
        defer,
        enabled => "auto",
        listing => "auto",
        max_search_limit,
        search_default_limit,
        threshold_pct,
    }
    Schema {
        function,
        type_field ["type"],
    }
}

crate::native::inputs::required! {
    First {
        name,
    }
    Group {
        matches,
    }
    Row {
        name,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    SchemaType {
        null ["null"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    ModelCfg {
        model_or_default ["model", "default"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        model,
    }
    First {
        arguments => {},
    }
    Fn {
        description => "",
        parameters,
    }
    Group {
        degraded,
    }
    ModelCfg {
        context_length,
        model,
    }
    Normalized {
        type_field ["type"],
    }
    Raw {
        listing_max_tokens,
    }
    RemoteFn {
        description => "",
    }
    Rt {
        base_url,
    }
    ToolsCfg {
        tool_search,
    }
}

crate::native::inputs::assign! {
    Group {
        set_available_sources ["available_sources"],
        set_degraded ["degraded"],
        set_hint ["hint"],
        set_match ["match"],
        set_notice ["notice"],
        set_unmatched ["unmatched"],
    }
    Normalized {
        set_type ["type"],
    }
    Payload {
        set_connectors ["connectors"],
    }
    Result {
        set_connectors ["connectors"],
        set_errors ["errors"],
        set_hint ["hint"],
        set_not_found ["not_found"],
    }
}

crate::native::inputs::checks! {
    Group {
        has_degraded ["degraded"] truthy,
    }
    Node {
        nullable_is_not_true ["nullable"] ne => true,
    }
}

crate::native::inputs::normalized! {
    ModelCfg {
        base_url_strip ["base_url"] trim true true => "",
        provider_strip ["provider"] trim true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ranges() {
        let cfg = ToolSearchConfig::from_raw(&json!({"threshold_pct":5,"max_search_limit":3}));
        assert_eq!(listing_token_budget(&cfg, 10000), 500);
        assert_eq!(cfg.search_default_limit, 3);
        assert!(checked_arguments(
            &json!({"parameters":{"type":"object","required":["key"]}}),
            None,
            &json!({})
        )
        .is_err());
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
