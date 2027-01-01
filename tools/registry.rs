//! Per-profile tool registry. Only a current, session-specific selection can dispatch.
use super::arg_validation::{check_tool_args, flag_unknown_args, ToolEntry as ArgumentEntry};
use crate::{
    approval::context::{ApprovalContext, ScopedGate},
    session_rules::tool_call_entries::canonical_name,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::{Duration, Instant},
};

pub type Names = BTreeSet<String>;
type Handler = Arc<dyn Fn(&ApprovalContext, &Value) -> String + Send + Sync>;
pub type Probe = Arc<dyn Fn() -> bool + Send + Sync>;
pub type SchemaOverride = Arc<dyn Fn() -> Value + Send + Sync>;
pub type DeadlineFloor = Arc<dyn Fn(&Value) -> Duration + Send + Sync>;
pub const CHECK_FN_TTL: Duration = Duration::from_secs(30);
pub const CHECK_FN_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_ERROR_CHARS: usize = 2048;

#[derive(Clone, PartialEq, Eq)]
pub enum Owner {
    Builtin,
    Plugin(String),
    Mcp { server: String, tool: String },
}
#[derive(Clone)]
pub struct ToolEntry {
    pub name: String,
    pub toolset: String,
    pub schema: Value,
    pub owner: Owner,
    pub requires_env: Names,
    pub default_platforms: Names,
    pub emoji: String,
    pub registration: Option<&'static super::schemas::Registration>,
    pub search_hint: String,
    pub max_result_size_chars: Option<usize>,
    pub execution_timeout: Option<Duration>,
    pub check_fn: Option<Probe>,
    pub cache_probe: bool,
    pub dynamic_schema_overrides: Option<SchemaOverride>,
    pub deadline_floor: Option<DeadlineFloor>,
    registration_order: u64,
    handler: Handler,
}
impl ToolEntry {
    pub fn new(
        name: &str,
        toolset: &str,
        schema: Value,
        owner: Owner,
        handler: impl Fn(&Value) -> String + Send + Sync + 'static,
    ) -> Self {
        Self {
            name: name.into(),
            toolset: toolset.into(),
            schema,
            owner,
            requires_env: Names::new(),
            default_platforms: Names::new(),
            emoji: "⚡".into(),
            registration: None,
            search_hint: String::new(),
            max_result_size_chars: None,
            execution_timeout: None,
            check_fn: None,
            cache_probe: true,
            dynamic_schema_overrides: None,
            deadline_floor: None,
            registration_order: 0,
            handler: Arc::new(move |_, args| handler(args)),
        }
    }
    /// Supply the same authenticated turn context that passed dispatch approval.
    pub(super) fn apply_registration(&mut self, meta: &'static super::schemas::Registration) {
        assert_eq!(self.name, meta.name);
        self.emoji = meta.icon.to_owned();
        self.max_result_size_chars = meta.result_limit;
        self.registration = Some(meta);
        if meta.name == "process_manage" {
            self.deadline_floor = Some(Arc::new(|args| {
                crate::terminal_backends::process_registry_wait::process_deadline_floor(args)
                    .and_then(|s| Duration::try_from_secs_f64(s).ok())
                    .unwrap_or_default()
            }))
        }
    }
    pub fn with_context_handler(
        mut self,
        handler: impl Fn(&ApprovalContext, &Value) -> String + Send + Sync + 'static,
    ) -> Self {
        self.handler = Arc::new(handler);
        self
    }
    pub fn definition(&self) -> Value {
        let mut schema = self.schema.clone();
        if let Some(f) = &self.dynamic_schema_overrides {
            if let (Some(fields), Value::Object(changes)) = (schema.as_object_mut(), f()) {
                fields.extend(changes);
            }
        }
        schema["name"] = json!(self.name);
        json!({"type":"function","function":schema})
    }
    pub fn is_builtin(&self) -> bool {
        self.owner == Owner::Builtin
    }
}
fn valid(s: &str) -> bool {
    !s.is_empty() && s.trim() == s && !s.chars().any(char::is_control)
}
type Entries = BTreeMap<String, ToolEntry>;
pub(crate) enum DispatchArgs<'a> {
    Raw(&'a Value),
    Normalized(&'a Value),
}
#[derive(Default)]
pub struct ToolRegistry {
    next_registration: u64,
    global: Entries,
    scoped: BTreeMap<String, Entries>,
    aliases: BTreeMap<String, String>,
    override_policy: Names,
    generation: u64,
    stamp: Arc<()>,
    checks: BTreeMap<(String, String), (Instant, bool)>,
}
#[derive(Clone)]
pub struct Selection {
    /// The groups that produced this selection, before search assembly.
    pub(crate) toolsets: super::toolsets::ToolSelectionKey,
    pub(crate) session: String,
    pub(crate) platform: String,
    pub(crate) board_task: super::kanban_tools::TaskScope,
    pub(crate) stamp: Arc<()>,
    pub(crate) definitions: BTreeMap<String, Value>,
    pub(crate) deadline: Instant,
}
impl Selection {
    pub fn names(&self) -> Names {
        self.definitions.keys().cloned().collect()
    }
    pub fn current(&self, r: &ToolRegistry, ctx: &ApprovalContext) -> bool {
        self.session == ctx.session_key
            && self.platform == ctx.platform
            && Arc::ptr_eq(&self.stamp, &r.stamp)
    }
}
fn error(message: &str) -> String {
    json!({"error":message.chars().take(MAX_ERROR_CHARS).collect::<String>()}).to_string()
}
fn bound_error(raw: String) -> String {
    if raw.len() <= MAX_ERROR_CHARS || !raw.contains("\"error\"") {
        return raw;
    }
    let Ok(mut obj) = serde_json::from_str::<Value>(&raw) else {
        return raw;
    };
    if let Some(s) = obj["error"]
        .as_str()
        .filter(|s| s.chars().count() > MAX_ERROR_CHARS)
    {
        obj["error"] = json!(s.chars().take(MAX_ERROR_CHARS - 1).collect::<String>() + "…");
        return obj.to_string();
    }
    raw
}
impl ToolRegistry {
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn invalidate_check_fn_cache(&mut self) {
        self.checks.clear();
        self.stamp = Arc::new(());
        self.generation = self.generation.saturating_add(1);
    }
    pub fn set_plugin_override_policy(&mut self, owner: &str, allowed: bool) {
        if allowed {
            self.override_policy.insert(owner.into());
        } else {
            self.override_policy.remove(owner);
        }
        self.invalidate_check_fn_cache();
    }
    pub fn get_entry(&self, name: &str, session: &str) -> Option<&ToolEntry> {
        self.scoped
            .get(session)
            .and_then(|s| s.get(name))
            .or_else(|| self.global.get(name))
    }
    pub fn get_all_entries(&self, session: &str) -> BTreeMap<String, &ToolEntry> {
        self.global
            .iter()
            .chain(self.scoped.get(session).into_iter().flatten())
            .map(|(k, v)| (k.clone(), v))
            .collect()
    }
    /// Overlay replacements keep their original global position. New local
    /// entries follow the global entries in their own registration order.
    pub(super) fn ordered_entries(&self, session: &str) -> Vec<&ToolEntry> {
        let mut entries: Vec<_> = self.get_all_entries(session).into_values().collect();
        entries.sort_by_key(|e| match self.global.get(&e.name) {
            Some(global) => (false, global.registration_order),
            None => (true, e.registration_order),
        });
        entries
    }
    pub fn get_all_tool_names(&self, session: &str) -> Names {
        self.get_all_entries(session).into_keys().collect()
    }
    pub fn get_toolset_for_tool(&self, name: &str, session: &str) -> Option<&str> {
        self.get_entry(name, session).map(|e| e.toolset.as_str())
    }
    pub fn register(
        &mut self,
        session: Option<&str>,
        mut entry: ToolEntry,
        replace: bool,
    ) -> Result<(), &'static str> {
        if !valid(&entry.name)
            || !valid(&entry.toolset)
            || session.is_some_and(|s| !valid(s))
            || canonical_name(&entry.name) != entry.name.as_str()
        {
            return Err("invalid or noncanonical registration");
        }
        if !entry.schema.is_object()
            || entry
                .schema
                .get("parameters")
                .is_some_and(|v| !v.is_null() && !v.is_object())
        {
            return Err("invalid tool schema");
        }
        match &entry.owner {
            Owner::Mcp { server, tool } => {
                if !valid(server)
                    || !valid(tool)
                    || super::mcp::schema::mcp_prefixed_tool_name(server, tool) != entry.name
                {
                    return Err("invalid MCP identity");
                }
            }
            Owner::Plugin(owner) if !valid(owner) => return Err("missing plugin identity"),
            _ if entry.name.starts_with("mcp__") => return Err("reserved MCP namespace"),
            _ => (),
        }
        let allowed = match &entry.owner {
            Owner::Builtin => true,
            Owner::Plugin(o) => self.override_policy.contains(o),
            Owner::Mcp { .. } => false,
        };
        let local = self.get_entry(&entry.name, session.unwrap_or(""));
        if let Some(old) = local {
            if !replace || (old.owner != entry.owner && !allowed) {
                return Err("tool owner collision");
            }
        }
        if session.is_none()
            && self.scoped.values().any(|scope| {
                scope
                    .get(&entry.name)
                    .is_some_and(|e| e.owner != entry.owner)
            })
        {
            return Err("conflicting session registration");
        }
        let map = match session {
            Some(s) => self.scoped.entry(s.into()).or_default(),
            None => &mut self.global,
        };
        entry.registration_order = if let Some(old) = map.get(&entry.name) {
            old.registration_order
        } else {
            self.next_registration += 1;
            self.next_registration
        };
        map.insert(entry.name.clone(), entry);
        self.invalidate_check_fn_cache();
        Ok(())
    }
    pub fn deregister(&mut self, session: Option<&str>, name: &str) -> Option<ToolEntry> {
        let entry = match session {
            Some(s) => self.scoped.get_mut(s)?.remove(name)?,
            None => self.global.remove(name)?,
        };
        if !self
            .global
            .values()
            .chain(self.scoped.values().flat_map(|m| m.values()))
            .any(|e| e.toolset == entry.toolset)
        {
            self.aliases
                .retain(|_, v| v.as_str() != entry.toolset.as_str());
        }
        self.invalidate_check_fn_cache();
        Some(entry)
    }
    pub fn clear_session(&mut self, session: &str) {
        if let Some(removed) = self.scoped.remove(session) {
            let mut dropped: Names = removed.into_values().map(|e| e.toolset).collect();
            for entry in self
                .global
                .values()
                .chain(self.scoped.values().flat_map(|scope| scope.values()))
            {
                dropped.remove(&entry.toolset);
            }
            self.aliases.retain(|_, target| !dropped.contains(target));
            self.invalidate_check_fn_cache();
        }
    }
    pub fn move_to_scope(&mut self, names: &Names, session: &str) -> Result<(), &'static str> {
        if !valid(session)
            || names.iter().any(|n| {
                !self.global.contains_key(n)
                    || self.scoped.get(session).is_some_and(|s| s.contains_key(n))
            })
        {
            return Err("invalid scope move");
        }
        let slot = self.scoped.entry(session.into()).or_default();
        for name in names {
            if let Some(mut e) = self.global.remove(name) {
                self.next_registration += 1;
                e.registration_order = self.next_registration;
                slot.insert(name.clone(), e);
            }
        }
        self.invalidate_check_fn_cache();
        Ok(())
    }
    pub fn register_toolset_alias(
        &mut self,
        alias: &str,
        target: &str,
    ) -> Result<(), &'static str> {
        if !valid(alias)
            || !valid(target)
            || alias == target
            || matches!(alias, "*" | "all")
            || self.aliases.get(alias).is_some_and(|v| v != target)
        {
            return Err("invalid toolset alias");
        }
        self.aliases.insert(alias.into(), target.into());
        self.invalidate_check_fn_cache();
        Ok(())
    }
    pub fn aliases(&self) -> &BTreeMap<String, String> {
        &self.aliases
    }
    pub fn definition_for(&self, name: &str, session: &str) -> Option<Value> {
        self.get_entry(name, session).map(ToolEntry::definition)
    }
    pub fn get_deadline_floor(&self, name: &str, session: &str, args: &Value) -> Option<Duration> {
        self.get_entry(name, session)?
            .deadline_floor
            .as_ref()
            .and_then(|f| {
                let empty = json!({});
                let args = if args.is_object() { args } else { &empty };
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(args))).ok()
            })
            .filter(|v| !v.is_zero())
    }
    /// Availability probes are host-supplied, side-effect-free checks. The host bounds probe execution.
    pub fn available(&mut self, name: &str, session: &str) -> bool {
        let Some(entry) = self.get_entry(name, session) else {
            return false;
        };
        let Some(probe) = entry.check_fn.clone() else {
            return true;
        };
        let cache = entry.cache_probe;
        let key = (session.to_owned(), name.to_owned());
        let now = Instant::now();
        if let Some((_, value)) = self.checks.get(&key).filter(|(end, _)| *end > now) {
            return *value;
        }
        let value = probe() && now.elapsed() < CHECK_FN_TIMEOUT;
        if cache {
            self.checks.retain(|_, (end, _)| *end > now);
            if self.checks.len() >= 512 {
                self.checks.pop_first();
            }
            self.checks.insert(key, (now + CHECK_FN_TTL, value));
        }
        value
    }
    pub fn get_definitions(&mut self, names: &Names, session: &str) -> Vec<Value> {
        names
            .iter()
            .filter_map(|n| {
                if self.available(n, session) {
                    self.definition_for(n, session)
                } else {
                    None
                }
            })
            .collect()
    }
    pub(crate) fn select(&self, ctx: &ApprovalContext, defs: BTreeMap<String, Value>) -> Selection {
        let mut deadline = Instant::now() + CHECK_FN_TTL;
        for n in defs.keys() {
            if let Some((until, _)) = self.checks.get(&(ctx.session_key.clone(), n.clone())) {
                deadline = deadline.min(*until);
            }
            if self
                .get_entry(n, &ctx.session_key)
                .is_some_and(|e| !e.cache_probe)
            {
                deadline = Instant::now();
            }
        }
        Selection {
            toolsets: super::toolsets::ToolSelectionKey {
                enabled: Some(Names::new()),
                disabled: Names::new(),
            },
            session: ctx.session_key.clone(),
            platform: ctx.platform.clone(),
            board_task: Default::default(),
            stamp: self.stamp.clone(),
            definitions: defs,
            deadline,
        }
    }
    pub fn dispatch(
        &self,
        ctx: &ApprovalContext,
        gate: Option<&mut ScopedGate>,
        selection: &Selection,
        name: &str,
        args: &Value,
    ) -> String {
        let Some(gate) = gate else {
            return error("approval unavailable");
        };
        match self.prepare_dispatch(ctx, gate, selection, name, DispatchArgs::Raw(args), |_| {
            Ok(())
        }) {
            Ok(work) => work(),
            Err(refusal) => refusal,
        }
    }

    /// Only a checked, approved invocation may leave the coordinator thread.
    pub(crate) fn prepare_dispatch(
        &self,
        ctx: &ApprovalContext,
        gate: &mut ScopedGate,
        selection: &Selection,
        name: &str,
        input: DispatchArgs<'_>,
        additional: impl FnOnce(&Value) -> Result<(), &'static str>,
    ) -> Result<Box<dyn FnOnce() -> String + Send>, String> {
        let name = canonical_name(name);
        let (args, raw) = match input {
            DispatchArgs::Raw(args) => (args, true),
            DispatchArgs::Normalized(args) => (args, false),
        };
        if !selection.current(self, ctx) || !args.is_object() {
            return Err(error("invalid tool invocation or stale selection"));
        }
        let Some(schema) = selection.definitions.get(name) else {
            return Err(error("tool not selected"));
        };
        let Some(e) = self.get_entry(name, &ctx.session_key) else {
            return Err(error("unknown tool"));
        };
        if let Some(check) = &e.check_fn {
            let started = Instant::now();
            if !check() || started.elapsed() >= CHECK_FN_TIMEOUT {
                return Err(error("tool unavailable"));
            }
        }
        if matches!(&e.owner, Owner::Mcp { .. }) {
            return Err(error("MCP dispatch requires server-specific authorization"));
        }
        let mut normalized = args.clone();
        if e.toolset == "kanban" {
            selection
                .board_task
                .resolve_target(name, &mut normalized)
                .map_err(error)?;
        }
        if raw {
            super::arg_coercion::coerce_tool_args(
                &schema["parameters"],
                &mut normalized,
                schema["strict"] == true,
            );
        }
        let entry = ArgumentEntry::new(name, schema, e.is_builtin());
        let (refused, unknown, valid) = check_tool_args(Some(&entry), &normalized);
        if let Some(reason) = refused {
            return Err(reason);
        }
        additional(&normalized).map_err(error)?;
        gate.authorize(ctx, name, &normalized).map_err(error)?;
        let handler = e.handler.clone();
        let context = ctx.clone();
        let name = name.to_owned();
        Ok(Box::new(move || {
            bound_error(flag_unknown_args(
                handler(&context, &normalized),
                &name,
                &unknown,
                &valid,
            ))
        }))
    }
}

crate::native::failure::named! {
    CheckFnTimeout: ["Exception"],
}

crate::native::inputs::fields! {
    Payload {
        error,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        content,
        multimodal ["_multimodal"],
    }
}

pub const MAX_TOOL_ERROR_CHARS: usize = 2048;
pub const MAX_LOGGED_ERROR_CHARS: usize = 8192;
pub const CHECK_FN_TTL_SECONDS: f64 = 30.0;
pub const CHECK_FN_FAILURE_GRACE_SECONDS: f64 = 60.0;
pub const CHECK_FN_GRACE_REUSE_SECONDS: f64 = 5.0;
pub const CHECK_FN_CACHE_MAX: usize = 512;
pub const CHECK_FN_PROBE_TIMEOUT_SECONDS: f64 = 10.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Schema {
        description => "",
        parameters,
    }
}

crate::native::inputs::required! {
    Schema {
        parameters,
    }
}

crate::native::inputs::assign! {
    Payload {
        set_error ["error"],
    }
}

crate::native::inputs::checks! {
    Result {
        multimodal_is_true ["_multimodal"] eq => true,
    }
}
