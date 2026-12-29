//! usage argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "usage",
    "aliases": [],
    "help": "Show account rate-limit windows (the /usage block) without starting a session",
    "args": [
      {
        "key": "provider",
        "flags": [
          "--provider"
        ]
      },
      {
        "key": "json",
        "flags": [
          "--json"
        ],
        "action": "store_true"
      }
    ],
    "children": [],
    "defaults": {
      "provider": null,
      "json": false
    },
    "dest": "",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        serde_json::from_str(SPEC).expect("invalid usage argument schema")
    })
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
