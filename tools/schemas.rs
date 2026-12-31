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

/// Host opt-in only. No contract is registered merely by building the catalog.
#[derive(Default, Clone, Copy)]
pub struct ContractOptions {
    pub memory: bool,
    pub user: bool,
    pub max_children: usize,
    pub independent_completions: bool,
}
#[derive(Clone)]
pub struct Contract {
    group: String,
    schema: Value,
}
impl Contract {
    pub fn schema(&self) -> &Value {
        &self.schema
    }
    pub fn group(&self) -> &str {
        &self.group
    }
    pub fn accepts(&self, args: &Value) -> bool {
        validate_contract(&self.schema["parameters"], args)
    }
    /// Register at session scope with the same contract used to check dispatch.
    /// The host must enforce resource permissions and implement the tool itself.
    pub fn register(
        &self,
        registry: &mut ToolRegistry,
        session: &str,
        run: impl Fn(&ApprovalContext, &Value) -> String + Send + Sync + 'static,
    ) -> Result<(), &'static str> {
        use super::registry::{Owner, ToolEntry};
        let name = self.schema["name"].as_str().ok_or("missing tool name")?;
        let contract = self.clone();
        let denied = || serde_json::json!({"error":"invalid tool arguments"}).to_string();
        let entry = ToolEntry::new(
            name,
            &self.group,
            self.schema.clone(),
            Owner::Builtin,
            move |_| denied(),
        )
        .with_context_handler(move |ctx, args| {
            if contract.accepts(args) {
                run(ctx, args)
            } else {
                denied()
            }
        });
        registry.register(Some(session), entry, false)
    }
}
/// Strict arguments for the fixed built-in catalog, not a general JSON Schema engine.
fn validate_contract(s: &Value, v: &Value) -> bool {
    if let Some(choices) = s["anyOf"].as_array() {
        return choices.iter().any(|variant| validate_contract(variant, v));
    }
    if s["enum"]
        .as_array()
        .is_some_and(|choices| !choices.contains(v))
    {
        return false;
    }
    let within = |n: usize, min: &str, max: &str| {
        s[min].as_u64().is_none_or(|lo| n as u64 >= lo)
            && s[max].as_u64().is_none_or(|hi| n as u64 <= hi)
    };
    match s["type"].as_str() {
        Some("object") => {
            let Some(map) = v.as_object() else {
                return false;
            };
            if s["required"].as_array().is_some_and(|req| {
                req.iter()
                    .any(|key| key.as_str().is_none_or(|key| !map.contains_key(key)))
            }) {
                return false;
            }
            map.iter().all(|(key, arg)| match s["properties"].get(key) {
                Some(field) => validate_contract(field, arg),
                None => {
                    s["additionalProperties"] == true
                        || (!s["properties"].is_object() && s["additionalProperties"] != false)
                }
            })
        }
        Some("array") => v.as_array().is_some_and(|a| {
            within(a.len(), "minItems", "maxItems")
                && a.iter().all(|item| validate_contract(&s["items"], item))
        }),
        Some("string") => v
            .as_str()
            .is_some_and(|text| within(text.chars().count(), "minLength", "maxLength")),
        Some("boolean") => v.is_boolean(),
        Some(kind @ ("number" | "integer")) => v.as_f64().is_some_and(|n| {
            (kind == "number" || v.is_i64() || v.is_u64())
                && s["minimum"].as_f64().is_none_or(|lo| n >= lo)
                && s["maximum"].as_f64().is_none_or(|hi| n <= hi)
        }),
        _ => false,
    }
}
pub fn contracts(options: ContractOptions) -> BTreeMap<String, Contract> {
    let mut catalog = BTreeMap::new();
    for source in [
        super::annotate_preview_tool::DEFINITIONS,
        super::browser_cdp_tool::DEFINITIONS,
        super::browser_dialog_tool::DEFINITIONS,
        super::browser_use_cli::DEFINITIONS,
        super::browser_vault_tool::DEFINITIONS,
        super::clarify_tool::DEFINITIONS,
        super::close_terminal_tool::DEFINITIONS,
        super::code_execution_tool::DEFINITIONS,
        super::cronjob_tools::DEFINITIONS,
        super::delegate_task_tool::DEFINITIONS,
        super::drive_preview_tool::DEFINITIONS,
        super::focus_pane_tool::DEFINITIONS,
        super::image_generation_tool::DEFINITIONS,
        super::kanban_tools_schemas::DEFINITIONS,
        super::memory_tool::DEFINITIONS,
        super::preview_tool::DEFINITIONS,
        super::process_manage_tool::DEFINITIONS,
        super::project_tools::DEFINITIONS,
        super::react_to_message_tool::DEFINITIONS,
        super::read_terminal_tool::DEFINITIONS,
        super::read_window_tool::DEFINITIONS,
        super::session_search_tool::DEFINITIONS,
        super::set_theme_tool::DEFINITIONS,
        super::setup_beat_tool::DEFINITIONS,
        super::skill_manager_tool::DEFINITIONS,
        super::tip_tool::DEFINITIONS,
        super::tour_tool::DEFINITIONS,
        super::video_generation_tool::DEFINITIONS,
        super::vision_tools::DEFINITIONS,
    ] {
        let definitions: Vec<(String, Value)> =
            serde_json::from_str(source).expect("static tool definitions");
        for (group, mut schema) in definitions {
            let name = schema["name"]
                .as_str()
                .expect("static tool name")
                .to_owned();
            let enabled = match name.as_str() {
                "memory" => super::memory_tool::narrow(&mut schema, options.memory, options.user),
                "delegate_task" => super::delegate_task_tool::narrow(
                    &mut schema,
                    options.max_children,
                    options.independent_completions,
                ),
                _ => true,
            };
            if enabled {
                assert!(catalog.insert(name, Contract { group, schema }).is_none());
            }
        }
    }
    catalog
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_KANBAN_TASK", InputType::Text, None)]
};
