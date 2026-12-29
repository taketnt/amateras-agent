//! pairing argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "pairing",
    "aliases": [],
    "help": "Manage DM pairing codes for user authorization",
    "args": [],
    "children": [
      {
        "name": "list",
        "aliases": [],
        "help": "Show pending + approved users",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      },
      {
        "name": "approve",
        "aliases": [],
        "help": "Approve a pairing request",
        "args": [
          {
            "key": "platform",
            "flags": []
          },
          {
            "key": "code",
            "flags": []
          }
        ],
        "children": [],
        "defaults": {
          "platform": null,
          "code": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "revoke",
        "aliases": [],
        "help": "Revoke user access",
        "args": [
          {
            "key": "platform",
            "flags": []
          },
          {
            "key": "user_id",
            "flags": []
          }
        ],
        "children": [],
        "defaults": {
          "platform": null,
          "user_id": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "clear-pending",
        "aliases": [],
        "help": "Clear all pending codes",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      }
    ],
    "defaults": {},
    "dest": "pairing_action",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        serde_json::from_str(SPEC).expect("invalid pairing argument schema")
    })
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
