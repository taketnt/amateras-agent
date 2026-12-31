//! completion argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "completion",
    "aliases": [],
    "help": "Print shell completion script (bash, zsh, or fish)",
    "args": [
      {
        "key": "shell",
        "flags": [],
        "n": "?",
        "choices": [
          "bash",
          "zsh",
          "fish"
        ],
        "help": "Shell type (default: bash)"
      }
    ],
    "children": [],
    "defaults": {
      "shell": "bash"
    },
    "dest": "",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid completion argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
