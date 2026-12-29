//! verify argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "verify",
    "aliases": [],
    "help": "Detect a project's run recipe and smoke-test it",
    "args": [
      {
        "key": "path",
        "flags": [],
        "n": "?"
      },
      {
        "key": "detect_only",
        "flags": [
          "--detect-only"
        ],
        "action": "store_true"
      },
      {
        "key": "save",
        "flags": [
          "--save"
        ],
        "action": "store_true"
      },
      {
        "key": "skip_start",
        "flags": [
          "--skip-start"
        ],
        "action": "store_true"
      },
      {
        "key": "phase",
        "flags": [
          "--phase"
        ],
        "action": "append",
        "choices": [
          "bootstrap",
          "build",
          "test",
          "start"
        ]
      },
      {
        "key": "port",
        "flags": [
          "--port"
        ],
        "type": "int"
      },
      {
        "key": "timeout",
        "flags": [
          "--timeout"
        ],
        "type": "float"
      },
      {
        "key": "ready_timeout",
        "flags": [
          "--ready-timeout"
        ],
        "type": "float"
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
      "path": null,
      "detect_only": false,
      "save": false,
      "skip_start": false,
      "phase": null,
      "port": null,
      "timeout": 600,
      "ready_timeout": 60,
      "json": false
    },
    "dest": "",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        serde_json::from_str(SPEC).expect("invalid verify argument schema")
    })
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
