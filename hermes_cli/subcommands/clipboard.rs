//! clipboard argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "clipboard",
    "aliases": [],
    "help": "Read this machine's clipboard (device-local)",
    "args": [],
    "children": [
      {
        "name": "image",
        "aliases": [],
        "help": "Write the clipboard image to a file as PNG",
        "args": [
          {
            "key": "out",
            "flags": [
              "--out"
            ],
            "required": true,
            "help": "File to write"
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
          "out": null,
          "json": false
        },
        "dest": "",
        "groups": []
      }
    ],
    "defaults": {},
    "dest": "clipboard_action",
    "groups": [],
    "required": true
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid clipboard argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
