//! Lazily resolve each command to the parser from its own source module.
use super::_shared::{ParseResult, Parsed};
use serde_json::Value;
type Parser = fn(&[&str]) -> ParseResult;

macro_rules! register {
    ($($name:literal => $module:ident),+ $(,)?) => {
        pub const BUILTINS: &[(&str, Parser)] = &[$(($name,super::$module::parse)),+];

        pub fn definition(name:&str)->Option<&'static Value>{
            let commands=match name {
                $($name => super::$module::commands(),)+
                _=>return None,
            };
            commands.iter().find(|c|super::_shared::matches_name(c,name))
        }
    };
}
register! {
    "model" => model,
    "moa" => moa,
    "fallback" => fallback,
    "worktree" => worktree,
    "browser" => browser,
    "migrate" => migrate,
    "codex-runtime" => codex_runtime,
    "gateway" => gateway,
    "setup" => setup,
    "login" => login,
    "logout" => logout,
    "auth" => auth,
    "status" => status,
    "pause" => pause,
    "resume" => pause,
    "checkpoints" => checkpoints,
    "cron" => cron,
    "webhook" => webhook,
    "peer" => peer,
    "hooks" => hooks,
    "doctor" => doctor,
    "verify" => verify,
    "security" => security,
    "dump" => dump,
    "debug" => debug,
    "backup" => backup,
    "import" => import_cmd,
    "config" => config,
    "skin" => skin,
    "console" => console,
    "pairing" => pairing,
    "skills" => skills,
    "bundles" => bundles,
    "plugins" => plugins,
    "clipboard" => clipboard,
    "memory" => memory,
    "tools" => tools,
    "computer-use" => computer_use,
    "mcp" => mcp,
    "connectors" => connectors,
    "connector-transfer" => connectors,
    "sessions" => sessions,
    "insights" => insights,
    "usage" => usage,
    "monitoring" => monitoring,
    "update" => update,
    "uninstall" => uninstall,
    "acp" => acp,
    "profile" => profile,
    "completion" => completion,
    "logs" => logs,
    "prompt-size" => prompt_size,
}

pub fn parser(name: &str) -> Option<Parser> {
    BUILTINS
        .iter()
        .find(|(key, _)| *key == name)
        .map(|(_, parse)| *parse)
}

pub fn parse(words: &[&str]) -> ParseResult {
    let name = words.first().ok_or("missing command")?;
    parser(name).ok_or("unregistered command")?(words)
}

/// Resolve help through the registered parser without invoking any host.
/// Only command and action names are accepted here.
pub fn command_help(path: &[&str]) -> Result<String, String> {
    if path.iter().any(|name| {
        name.is_empty() || name.starts_with('-') || name.chars().any(char::is_whitespace)
    }) {
        return Err("expected command names".into());
    }
    let mut words = path.to_vec();
    words.push("--help");
    match parse(&words)? {
        Parsed::Help(text) => Ok(text),
        Parsed::Args(_) => Err("command has no help".into()),
    }
}
/// A parsed command is data. A host must separately authorize the selected handler.
pub trait Handler {
    fn invoke(&mut self, command: &str, args: &Value) -> Result<String, String>;
}
pub fn dispatch(words: &[&str], host: &mut impl Handler) -> Result<String, String> {
    match parse(words)? {
        Parsed::Help(text) => Ok(text),
        Parsed::Args(args) => host.invoke(words[0], &args),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn args(words: &[&str]) -> Value {
        let Parsed::Args(args) = parse(words).unwrap() else {
            panic!()
        };
        args
    }
    #[test]
    fn every_registered_root_loads_and_accepts_help() {
        let mut keys = std::collections::BTreeSet::new();
        for &(name, parse) in BUILTINS {
            assert!(keys.insert(name));
            assert!(matches!(parse(&[name, "--help"]), Ok(Parsed::Help(_))));
        }
        assert!(parser("cloud").is_none());
        assert!(parse(&["gateway", "enroll"]).is_err());
        assert!(parse(&["auth", "upgrade"]).is_err());
    }
    #[test]
    fn positional_lists_remainders_and_aliases() {
        assert_eq!(
            args(&["sessions", "rename", "abc", "a", "b"])["title"],
            json!(["a", "b"])
        );
        assert_eq!(
            args(&["mcp", "add", "s", "--", "worker", "--stdio"])["target"],
            json!(["worker", "--stdio"])
        );
        assert_eq!(
            args(&["mcp", "add", "s", "--args", "--stdio", "-v"])["args"],
            json!(["--stdio", "-v"])
        );
        assert_eq!(args(&["mcp", "ls"])["mcp_action"], "ls");
        assert!(parse(&["sessions", "rename", "s"]).is_err());
        assert!(parse(&["mcp", "add", "s", "--auth", "invalid"]).is_err());
    }
    #[test]
    fn typed_values_defaults_and_groups() {
        assert_eq!(args(&["backup"])["keep"], 3);
        assert!(parse(&["backup", "--keep", "-1"]).is_err());
        assert_eq!(args(&["backup", "--keep=0", "-q"])["keep"], 0);
        let a = args(&[
            "cron",
            "create",
            "daily",
            "--skill",
            "a",
            "--skill",
            "b",
            "--catch-up",
            "off",
        ]);
        assert_eq!(a["skills"], json!(["a", "b"]));
        assert_eq!(a["catch_up"], false);
        assert!(parse(&["gateway", "tickets"]).is_err());
        assert!(parse(&["gateway", "attach", "--start", "--recover"]).is_err());
        assert_eq!(args(&["gateway", "run", "-v", "-v"])["verbose"], 2);
        assert!(parse(&["connectors", "call", "a", "b", "--args", "[]"]).is_err());
        assert!(parse(&["computer-use", "screen", "status", "--json"]).is_ok());
    }
}

#[cfg(test)]
mod argument_help_tests {
    use super::super::_shared::{usage, Parsed};
    use super::*;
    #[test]
    fn reference_config_mask_and_setup() {
        let h = command_help(&["config", "get"]).unwrap();
        assert!(h.contains("Sensitive values stay masked"));
        assert!(!command_help(&["setup"]).unwrap().contains("telemetry"));
    }
    #[test]
    fn reference_nested_options() {
        let h = command_help(&["config", "get"]).unwrap();
        assert!(h.contains("Configuration key"));
        let Parsed::Help(h) = parse(&["moa", "delete", "--help"]).unwrap() else {
            panic!()
        };
        assert!(h.contains("Preset name to delete"));
        assert!(!h.contains("Preset name to create"));
    }
    #[test]
    fn reference_covers_visible_arguments() {
        fn check(spec: &Value, path: &str, count: &mut usize) {
            let rendered = usage(spec, path);
            assert!(!rendered.contains('\u{1b}'));
            for arg in spec["args"].as_array().unwrap() {
                if let Some(h) = arg["help"].as_str() {
                    assert_ne!(arg["hidden"], true);
                    assert!(rendered.contains(h), "{path}");
                    *count += 1;
                }
            }
            for c in spec["children"].as_array().unwrap() {
                check(
                    c,
                    &format!("{} {}", path, c["name"].as_str().unwrap()),
                    count,
                )
            }
        }
        let mut n = 0;
        for group in [
            super::super::acp::commands(),
            super::super::auth::commands(),
            super::super::backup::commands(),
            super::super::browser::commands(),
            super::super::bundles::commands(),
            super::super::clipboard::commands(),
            super::super::codex_runtime::commands(),
            super::super::completion::commands(),
            super::super::computer_use::commands(),
            super::super::computer_use_screen::commands(),
            super::super::config::commands(),
            super::super::connectors::commands(),
            super::super::console::commands(),
            super::super::cron::commands(),
            super::super::debug::commands(),
            super::super::doctor::commands(),
            super::super::dump::commands(),
            super::super::fallback::commands(),
            super::super::gateway::commands(),
            super::super::hooks::commands(),
            super::super::import_cmd::commands(),
            super::super::insights::commands(),
            super::super::login::commands(),
            super::super::logout::commands(),
            super::super::logs::commands(),
            super::super::mcp::commands(),
            super::super::memory::commands(),
            super::super::migrate::commands(),
            super::super::moa::commands(),
            super::super::model::commands(),
            super::super::monitoring::commands(),
            super::super::pairing::commands(),
            super::super::pause::commands(),
            super::super::peer::commands(),
            super::super::plugins::commands(),
            super::super::profile::commands(),
            super::super::prompt_size::commands(),
            super::super::security::commands(),
            super::super::sessions::commands(),
            super::super::setup::commands(),
            super::super::skills::commands(),
            super::super::skin::commands(),
            super::super::status::commands(),
            super::super::tools::commands(),
            super::super::uninstall::commands(),
            super::super::update::commands(),
            super::super::usage::commands(),
            super::super::verify::commands(),
            super::super::webhook::commands(),
            super::super::worktree::commands(),
        ] {
            for spec in group {
                check(spec, spec["name"].as_str().unwrap(), &mut n)
            }
        }
        assert!(n >= 450);
    }
    #[test]
    fn reference_never_leaks_hidden_details() {
        let spec = serde_json::json!({"args":[{"flags":["--internal"],"hidden":true,"help":"secret detail","choices":["private"]},{"flags":["--kind"],"key":"kind","choices":["a","b"],"action":"append"}]});
        let h = usage(&spec, "sample");
        assert!(h.contains("Choices: a, b") && h.contains("Repeatable"));
        assert!(
            !h.contains("private") && !h.contains("secret detail") && !h.contains("--internal")
        );
    }
}
