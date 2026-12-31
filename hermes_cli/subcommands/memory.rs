//! memory argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "memory",
    "aliases": [],
    "help": "Configure external memory provider",
    "args": [],
    "children": [
      {
        "name": "setup",
        "aliases": [],
        "help": "Interactive provider selection and configuration",
        "args": [
          {
            "key": "provider",
            "flags": [],
            "n": "?",
            "help": "Provider to configure directly (e.g. honcho), skipping the picker"
          }
        ],
        "children": [],
        "defaults": {
          "provider": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "status",
        "aliases": [],
        "help": "Show current memory provider config",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      },
      {
        "name": "off",
        "aliases": [],
        "help": "Disable external provider (built-in only)",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      },
      {
        "name": "reset",
        "aliases": [],
        "help": "Erase all built-in memory (MEMORY.md and USER.md)",
        "args": [
          {
            "key": "yes",
            "flags": [
              "--yes",
              "-y"
            ],
            "action": "store_true"
          },
          {
            "key": "target",
            "flags": [
              "--target"
            ],
            "choices": [
              "all",
              "memory",
              "user"
            ],
            "help": "Which store to reset: 'all' (default), 'memory', or 'user'"
          }
        ],
        "children": [],
        "defaults": {
          "yes": false,
          "target": "all"
        },
        "dest": "",
        "groups": []
      }
    ],
    "defaults": {},
    "dest": "memory_command",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid memory argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
