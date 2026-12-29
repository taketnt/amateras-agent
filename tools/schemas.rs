//! Build a deterministic model-facing tool list and matching dispatch selection.
use super::{
    registry::{Names, Selection, ToolRegistry},
    toolsets::{ToolSelectionKey, Toolsets},
};
use crate::approval::context::ApprovalContext;
use serde_json::Value;
use std::{
    collections::{BTreeMap, VecDeque},
    time::Instant,
};

#[derive(Clone, Default, PartialEq, Eq)]
pub struct BuildOptions {
    pub selection: ToolSelectionKey,
    pub dropped: Names,
    pub hosted: bool,
    /// None is a refusal in hosted mode.
    pub hosted_allowed: Option<Names>,
    pub environment_keys: Names,
    pub config_version: Option<String>,
    pub dispatcher_worker: bool,
    pub delegated_child: bool,
    pub skip_tool_search_assembly: bool,
}
/// Hooks run on the host's schema data only and cannot add tools to the dispatch selection.
pub trait SchemaHost {
    fn rewrite(&self, definition: Value, _available: &Names) -> Option<Value> {
        Some(definition)
    }
    fn sanitize(&self, definition: Value) -> Option<Value> {
        Some(definition)
    }
    fn assemble(&self, definitions: Vec<Value>) -> Vec<Value> {
        definitions
    }
}
impl SchemaHost for () {}
#[derive(Clone)]
pub struct Definitions {
    pub tools: Vec<Value>,
    pub selection: Selection,
}
#[derive(Default)]
pub struct SchemaCache {
    items: VecDeque<(BuildOptions, Definitions)>,
}
impl SchemaCache {
    pub fn clear_tool_defs_cache(&mut self) {
        self.items.clear();
    }
    pub fn get_tool_definitions(
        &mut self,
        registry: &mut ToolRegistry,
        ctx: &ApprovalContext,
        options: &BuildOptions,
        host: &dyn SchemaHost,
    ) -> Result<Definitions, &'static str> {
        if ctx.session_key.trim().is_empty() {
            return Err("missing tool scope");
        }
        let cacheable = options
            .config_version
            .as_ref()
            .is_some_and(|v| !v.is_empty());
        self.items
            .retain(|(_, v)| v.selection.deadline > Instant::now());
        if cacheable {
            if let Some((_, hit)) = self
                .items
                .iter()
                .find(|(opts, v)| opts == options && v.selection.current(registry, ctx))
            {
                return Ok(hit.clone());
            }
        }
        let result = get_tool_definitions(registry, ctx, options, host)?;
        if cacheable && result.selection.deadline > Instant::now() {
            if self.items.len() >= 8 {
                self.items.pop_front();
            }
            self.items.push_back((options.clone(), result.clone()));
        }
        Ok(result)
    }
}
fn name(v: &Value) -> Result<&str, &'static str> {
    if v["type"] != "function"
        || v["function"]
            .get("parameters")
            .is_some_and(|p| !p.is_object() && !p.is_null())
    {
        return Err("invalid function schema");
    }
    v["function"]["name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("missing function name")
}
pub fn get_tool_definitions(
    registry: &mut ToolRegistry,
    ctx: &ApprovalContext,
    options: &BuildOptions,
    host: &dyn SchemaHost,
) -> Result<Definitions, &'static str> {
    if ctx.session_key.trim().is_empty() {
        return Err("missing session key");
    }
    let session = &ctx.session_key;
    let catalog = Toolsets::for_session(registry, session);
    let mut key = options.selection.clone();
    if options.dispatcher_worker && !options.delegated_child {
        if let Some(enabled) = &mut key.enabled {
            enabled.insert("kanban".into());
        }
    }
    let mut selected = catalog.select_tool_names(&key, &ctx.platform);
    selected.retain(|n| {
        if options.dropped.contains(n)
            || (options.hosted
                && options
                    .hosted_allowed
                    .as_ref()
                    .is_none_or(|v| !v.contains(n)))
        {
            return false;
        }
        registry
            .get_entry(n, session)
            .is_some_and(|entry| entry.requires_env.is_subset(&options.environment_keys))
    });
    let defs = registry.get_definitions(&selected, session);
    let available = defs
        .iter()
        .map(|v| name(v).map(str::to_owned))
        .collect::<Result<Names, _>>()?;
    let mut by_name = BTreeMap::new();
    let mut tools = Vec::new();
    for original in defs {
        let original_name = name(&original)?.to_owned();
        let Some(d) = host
            .rewrite(original, &available)
            .and_then(|d| host.sanitize(d))
        else {
            continue;
        };
        let n = name(&d)?;
        if original_name != n
            || !selected.contains(n)
            || by_name
                .insert(n.to_owned(), d["function"].clone())
                .is_some()
        {
            return Err("tool schema identity changed");
        }
        tools.push(d);
    }
    if !options.skip_tool_search_assembly {
        tools = host.assemble(tools);
        let mut shown = Names::new();
        for td in &tools {
            let n = name(td)?;
            if !shown.insert(n.into()) {
                return Err("duplicate tool schema");
            }
            if !by_name.contains_key(n)
                && !matches!(n, "tool_search" | "tool_describe" | "tool_call")
            {
                return Err("unselected tool schema");
            }
            if options.dropped.contains(n)
                || (options.hosted
                    && options
                        .hosted_allowed
                        .as_ref()
                        .is_none_or(|v| !v.contains(n)))
            {
                return Err("blocked tool schema");
            }
        }
    }
    Ok(Definitions {
        tools,
        selection: registry.select(ctx, by_name),
    })
}
pub fn check_toolset_requirements(
    registry: &mut ToolRegistry,
    session: &str,
    environment: &Names,
) -> BTreeMap<String, bool> {
    let mut groups = BTreeMap::new();
    for n in registry.get_all_tool_names(session) {
        let Some(e) = registry.get_entry(&n, session) else {
            continue;
        };
        let group = e.toolset.clone();
        let ok = e.requires_env.is_subset(environment) && registry.available(&n, session);
        *groups.entry(group).or_insert(false) |= ok;
    }
    groups
}
pub fn check_tool_availability(
    registry: &mut ToolRegistry,
    session: &str,
    environment: &Names,
) -> (Names, Names) {
    let mut ready = Names::new();
    let mut missing = Names::new();
    for (name, ok) in check_toolset_requirements(registry, session, environment) {
        if ok {
            ready.insert(name);
        } else {
            missing.insert(name);
        }
    }
    (ready, missing)
}
