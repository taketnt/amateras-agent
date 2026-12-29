//! logs argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "logs",
    "aliases": [],
    "help": "View and filter Amateras log files",
    "args": [
      {
        "key": "log_name",
        "flags": [],
        "n": "?"
      },
      {
        "key": "lines",
        "flags": [
          "-n",
          "--lines"
        ],
        "type": "int"
      },
      {
        "key": "follow",
        "flags": [
          "-f",
          "--follow"
        ],
        "action": "store_true"
      },
      {
        "key": "level",
        "flags": [
          "--level"
        ]
      },
      {
        "key": "session",
        "flags": [
          "--session"
        ]
      },
      {
        "key": "since",
        "flags": [
          "--since"
        ]
      },
      {
        "key": "component",
        "flags": [
          "--component"
        ]
      }
    ],
    "children": [],
    "defaults": {
      "log_name": "agent",
      "lines": 50,
      "follow": false,
      "level": null,
      "session": null,
      "since": null,
      "component": null
    },
    "dest": "",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        serde_json::from_str(SPEC).expect("invalid logs argument schema")
    })
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
