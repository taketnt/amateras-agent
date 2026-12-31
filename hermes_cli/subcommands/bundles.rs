//! bundles argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "bundles",
    "aliases": [],
    "help": "Create, list, and manage skill bundles (aliases for multiple skills)",
    "args": [],
    "children": [
      {
        "name": "list",
        "aliases": [],
        "help": "List installed skill bundles",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      },
      {
        "name": "show",
        "aliases": [],
        "help": "Show one bundle's contents",
        "args": [
          {
            "key": "name",
            "flags": [],
            "help": "Bundle name"
          }
        ],
        "children": [],
        "defaults": {
          "name": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "create",
        "aliases": [],
        "help": "Create a new skill bundle",
        "args": [
          {
            "key": "name",
            "flags": [],
            "help": "Bundle name (becomes the /slash command)"
          },
          {
            "key": "skill",
            "flags": [
              "--skill",
              "-s"
            ],
            "action": "append",
            "help": "Skill name to include (repeat for multiple)"
          },
          {
            "key": "description",
            "flags": [
              "--description",
              "-d"
            ],
            "help": "Human-readable description shown in /help and `amateras bundles list`"
          },
          {
            "key": "instruction",
            "flags": [
              "--instruction",
              "-i"
            ],
            "help": "Extra guidance prepended to the loaded skill content"
          },
          {
            "key": "force",
            "flags": [
              "--force",
              "-f"
            ],
            "action": "store_true",
            "help": "Overwrite an existing bundle with the same name"
          }
        ],
        "children": [],
        "defaults": {
          "name": null,
          "skill": [],
          "description": "",
          "instruction": "",
          "force": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "delete",
        "aliases": [],
        "help": "Delete a skill bundle",
        "args": [
          {
            "key": "name",
            "flags": [],
            "help": "Bundle name"
          }
        ],
        "children": [],
        "defaults": {
          "name": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "reload",
        "aliases": [],
        "help": "Re-scan the bundles directory and report changes",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      }
    ],
    "defaults": {},
    "dest": "bundles_action",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid bundles argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
