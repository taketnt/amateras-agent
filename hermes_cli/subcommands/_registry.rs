//! Lazily resolve each command to the parser from its own source module.
use super::_shared::{ParseResult, Parsed};
use serde_json::Value;
type Parser = fn(&[&str]) -> ParseResult;

pub const BUILTINS: &[(&str, Parser)] = &[
    ("model", super::model::parse),
    ("moa", super::moa::parse),
    ("fallback", super::fallback::parse),
    ("worktree", super::worktree::parse),
    ("browser", super::browser::parse),
    ("migrate", super::migrate::parse),
    ("codex-runtime", super::codex_runtime::parse),
    ("gateway", super::gateway::parse),
    ("setup", super::setup::parse),
    ("login", super::login::parse),
    ("logout", super::logout::parse),
    ("auth", super::auth::parse),
    ("status", super::status::parse),
    ("pause", super::pause::parse),
    ("resume", super::pause::parse),
    ("checkpoints", super::checkpoints::parse),
    ("cron", super::cron::parse),
    ("webhook", super::webhook::parse),
    ("peer", super::peer::parse),
    ("hooks", super::hooks::parse),
    ("doctor", super::doctor::parse),
    ("verify", super::verify::parse),
    ("security", super::security::parse),
    ("dump", super::dump::parse),
    ("debug", super::debug::parse),
    ("backup", super::backup::parse),
    ("import", super::import_cmd::parse),
    ("config", super::config::parse),
    ("skin", super::skin::parse),
    ("console", super::console::parse),
    ("pairing", super::pairing::parse),
    ("skills", super::skills::parse),
    ("bundles", super::bundles::parse),
    ("plugins", super::plugins::parse),
    ("clipboard", super::clipboard::parse),
    ("memory", super::memory::parse),
    ("tools", super::tools::parse),
    ("computer-use", super::computer_use::parse),
    ("mcp", super::mcp::parse),
    ("connectors", super::connectors::parse),
    ("connector-transfer", super::connectors::parse),
    ("sessions", super::sessions::parse),
    ("insights", super::insights::parse),
    ("usage", super::usage::parse),
    ("monitoring", super::monitoring::parse),
    ("update", super::update::parse),
    ("uninstall", super::uninstall::parse),
    ("acp", super::acp::parse),
    ("profile", super::profile::parse),
    ("completion", super::completion::parse),
    ("logs", super::logs::parse),
    ("prompt-size", super::prompt_size::parse),
];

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
