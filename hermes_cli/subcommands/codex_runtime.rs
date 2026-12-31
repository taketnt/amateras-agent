//! codex-runtime argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "codex-runtime",
    "aliases": [],
    "help": "Manage the optional codex app-server runtime (migrate MCP config)",
    "args": [],
    "children": [
      {
        "name": "migrate",
        "aliases": [],
        "help": "Regenerate the amateras-managed block in codex's config.toml",
        "args": [
          {
            "key": "dry_run",
            "flags": [
              "--dry-run"
            ],
            "action": "store_true",
            "help": "Report what would be written without touching config.toml"
          },
          {
            "key": "json",
            "flags": [
              "--json"
            ],
            "action": "store_true",
            "help": "Print the migration report as JSON (for automation)"
          }
        ],
        "children": [],
        "defaults": {
          "dry_run": false,
          "json": false
        },
        "dest": "",
        "groups": []
      }
    ],
    "defaults": {},
    "dest": "codex_runtime_action",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA
        .get_or_init(|| serde_json::from_str(SPEC).expect("invalid codex_runtime argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
