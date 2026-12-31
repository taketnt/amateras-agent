//! setup argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "setup",
    "aliases": [],
    "help": "Interactive setup wizard",
    "args": [
      {
        "key": "section",
        "flags": [],
        "n": "?",
        "choices": [
          "model",
          "tts",
          "terminal",
          "gateway",
          "tools",
          "telemetry",
          "agent"
        ],
        "help": "Run a specific setup section instead of the full wizard"
      },
      {
        "key": "non_interactive",
        "flags": [
          "--non-interactive"
        ],
        "action": "store_true",
        "help": "Non-interactive mode (use defaults/env vars)"
      },
      {
        "key": "reset",
        "flags": [
          "--reset"
        ],
        "action": "store_true",
        "help": "Reset configuration to defaults"
      },
      {
        "key": "reconfigure",
        "flags": [
          "--reconfigure"
        ],
        "action": "store_true",
        "help": "(Default on existing installs.) Re-run the full wizard, showing current values as defaults. Kept for backwards compatibility — a bare 'amateras setup' now does this."
      },
      {
        "key": "quick",
        "flags": [
          "--quick"
        ],
        "action": "store_true",
        "help": "On existing installs: only prompt for items that are missing or unset, instead of running the full reconfigure wizard."
      },
      {
        "key": "portal",
        "flags": [
          "--portal"
        ],
        "action": "store_true"
      }
    ],
    "children": [],
    "defaults": {
      "section": null,
      "non_interactive": false,
      "reset": false,
      "reconfigure": false,
      "quick": false,
      "portal": false
    },
    "dest": "",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid setup argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
