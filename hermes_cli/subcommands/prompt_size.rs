//! prompt-size argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "prompt-size",
    "aliases": [],
    "help": "Show a byte breakdown of the system prompt + tool schemas",
    "args": [
      {
        "key": "platform",
        "flags": [
          "--platform"
        ],
        "help": "Platform to simulate (cli, telegram, discord, ...). Default: cli"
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
      "platform": "cli",
      "json": false
    },
    "dest": "",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid prompt_size argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
