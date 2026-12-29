//! doctor argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "doctor",
    "aliases": [],
    "help": "Check configuration and dependencies",
    "args": [
      {
        "key": "fix",
        "flags": [
          "--fix"
        ],
        "action": "store_true"
      },
      {
        "key": "live",
        "flags": [
          "--live"
        ],
        "action": "store_true"
      },
      {
        "key": "ack",
        "flags": [
          "--ack"
        ]
      }
    ],
    "children": [],
    "defaults": {
      "fix": false,
      "live": false,
      "ack": null
    },
    "dest": "",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        serde_json::from_str(SPEC).expect("invalid doctor argument schema")
    })
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
