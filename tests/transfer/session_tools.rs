use super::fixture::{json, root, Value};
pub use amateras_agent::{
    approval::context::ApprovalContext,
    gateway::session_ancillary::{policy_tool_selection, show_tools, SessionTools, ToolScope},
    tools::{
        registry::{Names, Owner, Selection, ToolEntry, ToolRegistry},
        schemas::{get_tool_definitions, BuildOptions, SchemaHost},
    },
};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
pub fn context() -> ApprovalContext {
    ApprovalContext {
        session_key: "route".into(),
        session_id: root(),
        platform: "cli".into(),
        ..Default::default()
    }
}
pub fn scope() -> ToolScope {
    ToolScope {
        registry_key: "route".into(),
        session: root(),
        platform: "cli".into(),
        generation: 3,
        profile: "work".into(),
        subject: "owner".into(),
    }
}
pub fn params() -> Value {
    json!({"session_id":root()})
}
pub fn entry(name: &str, group: &str, description: &str) -> ToolEntry {
    ToolEntry::new(
        name,
        group,
        json!({"description":description,"parameters":{"type":"object","properties":{"credential":{"type":"string"}}}}),
        Owner::Builtin,
        |_| panic!("listing executed a tool"),
    )
}
pub fn registry() -> ToolRegistry {
    let mut r = ToolRegistry::default();
    for (name, set, description) in [
        ("zulu", "alpha", "Last. Hidden sentence."),
        ("beta", "second", "日本語の説明\nprivate data"),
        ("first", "alpha", "v1.2. Summary"),
        ("ask_user", "clarify", "Clarification"),
        ("project_view", "project", "For TUI and desktop"),
        ("catalog_entry", "catalog", "For desktop"),
        ("extension", "extras", "From a plugin"),
        ("mcp__docs__find", "mcp-docs", "From MCP"),
        ("needs_key", "private_group", "Requires environment"),
        ("missing_dep", "private_group", "Unavailable"),
    ] {
        let mut e = entry(name, set, description);
        match name {
            "extension" => e.owner = Owner::Plugin("sample".into()),
            "mcp__docs__find" => {
                e.owner = Owner::Mcp {
                    server: "docs".into(),
                    tool: "find".into(),
                }
            }
            "needs_key" => {
                e.requires_env.insert("ACCESS_KEY".into());
            }
            "missing_dep" => e.check_fn = Some(Arc::new(|| false)),
            _ => (),
        }
        r.register(Some("route"), e, false).unwrap()
    }
    r.register(
        Some("other"),
        entry("not_yours", "alpha", "other session"),
        false,
    )
    .unwrap();
    r.register_toolset_alias("alias", "alpha").unwrap();
    r
}
pub fn policy(groups: Value, config: Value) -> Value {
    json!({"source":"cli","platform":"cli","cwd":"/work","toolsets":groups,
        "config_json":config.to_string(),"terminal_json":"{}","request_json":"{}"})
}
pub struct Bridge;
impl SchemaHost for Bridge {
    fn assemble(&self, _: Vec<Value>) -> Vec<Value> {
        vec![json!({"type":"function","function":{"name":"tool_search"}})]
    }
}
pub fn options() -> BuildOptions {
    let mut b = BuildOptions::default();
    b.selection.enabled = Some(Names::from([
        "alpha".into(),
        "second".into(),
        "extras".into(),
        "mcp-docs".into(),
    ]));
    b
}
pub struct Prepared {
    pub registry: ToolRegistry,
    pub ctx: ApprovalContext,
    pub selection: Selection,
    pub scope: ToolScope,
    pub probes: Arc<AtomicUsize>,
}
impl Prepared {
    pub fn new() -> Self {
        let mut registry = registry();
        let probes = Arc::new(AtomicUsize::new(0));
        let mut e = entry("runtime", "second", "Before");
        let calls = probes.clone();
        e.cache_probe = false;
        e.check_fn = Some(Arc::new(move || {
            calls.fetch_add(1, Ordering::Relaxed);
            true
        }));
        let calls = probes.clone();
        e.dynamic_schema_overrides = Some(Arc::new(move || {
            calls.fetch_add(1, Ordering::Relaxed);
            json!({"description":"Published. Private."})
        }));
        registry.register(Some("route"), e, false).unwrap();
        let ctx = context();
        let defs = get_tool_definitions(&mut registry, &ctx, &options(), &Bridge).unwrap();
        assert_eq!(defs.tools.len(), 1);
        assert_eq!(defs.tools[0]["function"]["name"], "tool_search");
        assert_eq!(probes.load(Ordering::Relaxed), 2);
        Self {
            registry,
            ctx,
            selection: defs.selection,
            scope: scope(),
            probes,
        }
    }
    pub fn view<'a>(&'a self, current: &'a dyn Fn(&ToolScope) -> bool) -> SessionTools<'a> {
        SessionTools {
            scope: &self.scope,
            registry: &self.registry,
            context: &self.ctx,
            selection: &self.selection,
            current,
        }
    }
}
impl Default for Prepared {
    fn default() -> Self {
        Self::new()
    }
}
