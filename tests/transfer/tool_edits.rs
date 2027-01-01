pub use amateras_agent::{
    hermes_cli::tools_config::{Catalog, EditError, ToolEdit},
    tools::{registry::Names, toolsets::Toolsets},
};
use serde_json::{json, Value};
pub fn catalog(groups: &Toolsets) -> Catalog<'_> {
    Catalog {
        groups,
        builtin: names(&[
            "web",
            "terminal",
            "file",
            "search",
            "memory",
            "project",
            "context_engine",
            "catalog",
        ]),
        plugins: names(&["extras"]),
    }
}
pub fn names(values: &[&str]) -> Names {
    strings(values).into_iter().collect()
}
pub fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|s| s.to_string()).collect()
}
pub fn config() -> Value {
    json!({
        "platform_toolsets":{"cli":["terminal","later","web"],"tui":["file"]},
        "known_builtin_toolsets":{"tui":["file"]},"known_plugin_toolsets":{"tui":["external"]},
        "agent":{"disabled_toolsets":["file","memory"],"max_turns":8},
        "mcp_servers":{
            "docs":{"url":"https://example.invalid","headers":{"X":"PRIVATE"},"tools":{"exclude":["find","write"],"other":"keep"}},
            "db.v2":{"command":"private-command"},"other":{"tools":{"exclude":["find"]}}
        },
        "unrelated":{"custom":[true,1,"stored"]}
    })
}
pub fn plugins() -> Names {
    names(&["managed", "installed"])
}
