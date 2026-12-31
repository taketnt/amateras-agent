//! monitoring argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "monitoring",
    "aliases": [],
    "help": "Inspect gateway monitoring (health & diagnostics export)",
    "args": [],
    "children": [
      {
        "name": "status",
        "aliases": [],
        "help": "Show monitoring settings, export state, and redaction posture",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      }
    ],
    "defaults": {},
    "dest": "monitoring_action",
    "groups": [],
    "description": "Inspect the monitoring configuration and diagnostic redaction settings."
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid monitoring argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
