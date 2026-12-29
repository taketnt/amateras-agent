//! acp argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "acp",
    "aliases": [],
    "help": "Run Amateras Agent as an ACP (Agent Client Protocol) server",
    "args": [
      {
        "key": "accept_hooks",
        "flags": [
          "--accept-hooks"
        ],
        "action": "store_true"
      },
      {
        "key": "acp_version",
        "flags": [
          "--version"
        ],
        "action": "store_true"
      },
      {
        "key": "check",
        "flags": [
          "--check"
        ],
        "action": "store_true"
      },
      {
        "key": "setup",
        "flags": [
          "--setup"
        ],
        "action": "store_true"
      },
      {
        "key": "setup_browser",
        "flags": [
          "--setup-browser"
        ],
        "action": "store_true"
      },
      {
        "key": "assume_yes",
        "flags": [
          "--yes",
          "-y"
        ],
        "action": "store_true"
      }
    ],
    "children": [],
    "defaults": {
      "acp_version": false,
      "check": false,
      "setup": false,
      "setup_browser": false,
      "assume_yes": false
    },
    "dest": "",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        serde_json::from_str(SPEC).expect("invalid acp argument schema")
    })
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
