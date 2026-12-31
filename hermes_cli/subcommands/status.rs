//! status argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "status",
    "aliases": [],
    "help": "Show status of all components",
    "args": [
      {
        "key": "full",
        "flags": [
          "--full",
          "--all"
        ],
        "action": "store_true",
        "help": "Show every section (keys redacted) instead of the one-screen summary"
      },
      {
        "key": "deep",
        "flags": [
          "--deep"
        ],
        "action": "store_true",
        "help": "Run deep checks (implies --full; may take longer)"
      }
    ],
    "children": [],
    "defaults": {
      "full": false,
      "deep": false
    },
    "dest": "",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid status argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
