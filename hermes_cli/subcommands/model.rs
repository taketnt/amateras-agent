//! model argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "model",
    "aliases": [],
    "help": "Select default model and provider",
    "args": [
      {
        "key": "refresh",
        "flags": [
          "--refresh"
        ],
        "action": "store_true",
        "help": "Wipe the model picker disk cache and re-fetch every provider's live /v1/models list."
      },
      {
        "key": "client_id",
        "flags": [
          "--client-id"
        ]
      },
      {
        "key": "scope",
        "flags": [
          "--scope"
        ]
      },
      {
        "key": "no_browser",
        "flags": [
          "--no-browser"
        ],
        "action": "store_true"
      },
      {
        "key": "timeout",
        "flags": [
          "--timeout"
        ],
        "type": "float"
      },
      {
        "key": "ca_bundle",
        "flags": [
          "--ca-bundle"
        ]
      },
      {
        "key": "insecure",
        "flags": [
          "--insecure"
        ],
        "action": "store_true"
      }
    ],
    "children": [],
    "defaults": {
      "refresh": false,
      "client_id": null,
      "scope": null,
      "no_browser": false,
      "timeout": 15,
      "ca_bundle": null,
      "insecure": false
    },
    "dest": "",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid model argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
