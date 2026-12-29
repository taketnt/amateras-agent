//! insights argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "insights",
    "aliases": [],
    "help": "Show usage insights and analytics",
    "args": [
      {
        "key": "days",
        "flags": [
          "--days"
        ],
        "type": "int"
      },
      {
        "key": "source",
        "flags": [
          "--source"
        ]
      }
    ],
    "children": [],
    "defaults": {
      "days": 30,
      "source": null
    },
    "dest": "",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        serde_json::from_str(SPEC).expect("invalid insights argument schema")
    })
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
