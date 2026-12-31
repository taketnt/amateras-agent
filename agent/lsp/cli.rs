//! Read-only command dispatch. Mutating commands yield a plan to the host.
use super::{
    install,
    servers::{self, ServerContext, ServerDef, UNTRUSTED_SAFE_SERVERS},
};
use serde_json::{json, Value};

fn status(s: &ServerDef, ctx: &ServerContext) -> &'static str {
    if s.binary(ctx).is_some() {
        "installed"
    } else if s.custom {
        "manual-only"
    } else {
        install::detect_status(&ctx.home, &s.server_id)
    }
}

pub fn run_lsp_command(
    args: &[&str],
    ctx: &ServerContext,
    service: Option<&Value>,
    manager: &str,
) -> Result<Value, &'static str> {
    let mut list = servers::custom_servers(&ctx.config);
    list.extend(servers::servers());
    let find = |id: &str| {
        list.iter()
            .find(|s| s.server_id == id)
            .ok_or("unknown LSP server")
    };
    match args {
        [] | ["status"] | ["status", "--json"] | ["list"] | ["list", "--installed-only"] => {
            let mut registry = Vec::new();
            let mut lines = Vec::new();
            let mut warnings = Vec::new();
            let full = args.first() != Some(&"list");
            let service = service.cloned().unwrap_or_else(|| json!({"enabled":false}));
            if full {
                lines.push(format!("LSP Service\n===========\n{service:#}"));
                if install::existing_binary(&ctx.home, "bash-language-server").is_some()
                    && install::which("shellcheck").is_none()
                {
                    warnings.push("bash-language-server is installed but shellcheck is missing");
                    lines.push(warnings[0].into());
                }
                lines.push("Registered Servers\n==================".into());
            }
            for s in &list {
                let state = status(s, ctx);
                if args.contains(&"--installed-only") && state != "installed" {
                    continue;
                }
                let id = &s.server_id;
                let ext = s.extensions.join(",");
                lines.push(format!("{id:24} [{state:11}] {ext}"));
                if full {
                    let gate = if UNTRUSTED_SAFE_SERVERS.contains(&id.as_str()) {
                        ""
                    } else {
                        " [trusted workspaces only]"
                    };
                    lines.push(format!("      {}{gate}", s.description));
                }
                registry.push(json!({"server_id":id,"description":s.description,"extensions":s.extensions,"binary_status":state}));
            }
            if args.contains(&"--json") {
                Ok(json!({"service":service,"registry":registry}))
            } else {
                Ok(Value::String(lines.join("\n") + "\n"))
            }
        }
        ["which", id] => find(id)?
            .binary(ctx)
            .map(|path| json!(path))
            .ok_or("not installed"),
        ["restart"] => Ok(json!({"action":"shutdown_service","respawn":"next_edit"})),
        ["install", id] => {
            let server = find(id)?;
            if let Some(path) = server.binary(ctx) {
                return Ok(json!({"installed":path}));
            }
            if server.custom {
                return Err("custom server requires manual installation");
            }
            install::install_plan(&ctx.home, id, manager).ok_or("no installation plan")
        }
        ["install-all"] | ["install-all", "--include-manual"] => {
            let mut plans = Vec::new();
            for s in list.iter().filter(|s| !s.custom) {
                let id = &s.server_id;
                let Some(recipe) = install::INSTALL_RECIPES
                    .iter()
                    .find(|r| r.0 == install::recipe_pkg_for(id))
                else {
                    continue;
                };
                if recipe.1 == "manual" && args.len() == 1 {
                    continue;
                }
                let plan = if let Some(path) = s.binary(ctx) {
                    json!({"installed":path})
                } else {
                    install::install_plan(&ctx.home, id, manager).ok_or("no installation plan")?
                };
                plans.push(json!({"server_id":id,"plan":plan}));
            }
            Ok(Value::Array(plans))
        }
        _ => Err("unknown LSP subcommand or invalid arguments"),
    }
}

crate::hermes_cli::config::readers! {
    LspCfg {
        servers,
    }
}

pub fn lookup_status_markers(key: &str) -> Option<&'static str> {
    match key {
        "installed" => Some("✓"),
        "missing" => Some("·"),
        "manual-only" => Some("?"),
        _ => None,
    }
}
