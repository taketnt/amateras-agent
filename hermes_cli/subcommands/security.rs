//! security argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "security",
    "aliases": [],
    "help": "Supply-chain audit (OSV.dev) for venv, plugins, and MCP servers",
    "args": [],
    "children": [
      {
        "name": "audit",
        "aliases": [],
        "help": "Run a one-shot supply-chain audit",
        "args": [
          {
            "key": "json",
            "flags": [
              "--json"
            ],
            "action": "store_true"
          },
          {
            "key": "fail_on",
            "flags": [
              "--fail-on"
            ],
            "choices": [
              "low",
              "moderate",
              "high",
              "critical"
            ]
          },
          {
            "key": "skip_venv",
            "flags": [
              "--skip-venv"
            ],
            "action": "store_true"
          },
          {
            "key": "skip_plugins",
            "flags": [
              "--skip-plugins"
            ],
            "action": "store_true"
          },
          {
            "key": "skip_mcp",
            "flags": [
              "--skip-mcp"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "json": false,
          "fail_on": "critical",
          "skip_venv": false,
          "skip_plugins": false,
          "skip_mcp": false
        },
        "dest": "",
        "groups": []
      }
    ],
    "defaults": {},
    "dest": "security_command",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        serde_json::from_str(SPEC).expect("invalid security argument schema")
    })
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
