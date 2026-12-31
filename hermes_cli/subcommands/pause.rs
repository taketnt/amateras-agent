//! pause, resume argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "pause",
    "aliases": [],
    "help": "Emergency stop: pause cron/kanban dispatch and new gateway turns",
    "args": [
      {
        "key": "reason",
        "flags": [
          "--reason"
        ],
        "help": "Optional reason stored in the sentinel and shown to users"
      }
    ],
    "children": [],
    "defaults": {
      "reason": null
    },
    "dest": "",
    "groups": []
  },
  {
    "name": "resume",
    "aliases": [],
    "help": "Lift the emergency stop set by `amateras pause`",
    "args": [],
    "children": [],
    "defaults": {},
    "dest": "",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid pause argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
