//! import argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "import",
    "aliases": [],
    "help": "Restore a Amateras backup from a zip file",
    "args": [
      {
        "key": "zipfile",
        "flags": []
      },
      {
        "key": "force",
        "flags": [
          "--force",
          "-f"
        ],
        "action": "store_true"
      },
      {
        "key": "keep_host",
        "flags": [
          "--keep-host"
        ],
        "action": "store_true"
      },
      {
        "key": "messaging_off",
        "flags": [
          "--messaging-off"
        ],
        "action": "store_true"
      },
      {
        "key": "routines_paused",
        "flags": [
          "--routines-paused"
        ],
        "action": "store_true"
      }
    ],
    "children": [],
    "defaults": {
      "zipfile": null,
      "force": false,
      "keep_host": false,
      "messaging_off": false,
      "routines_paused": false
    },
    "dest": "",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        serde_json::from_str(SPEC).expect("invalid import_cmd argument schema")
    })
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
