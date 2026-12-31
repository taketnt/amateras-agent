//! dump argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "dump",
    "aliases": [],
    "help": "Dump setup summary for support/debugging",
    "args": [
      {
        "key": "show_keys",
        "flags": [
          "--show-keys"
        ],
        "action": "store_true",
        "help": "Show redacted API key prefixes (first/last 4 chars) instead of just set/not set"
      }
    ],
    "children": [],
    "defaults": {
      "show_keys": false
    },
    "dest": "",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid dump argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
