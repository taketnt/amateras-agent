//! config argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "config",
    "aliases": [],
    "help": "View and edit configuration",
    "args": [],
    "children": [
      {
        "name": "show",
        "aliases": [],
        "help": "Show current configuration",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      },
      {
        "name": "edit",
        "aliases": [],
        "help": "Open config file in editor",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      },
      {
        "name": "get",
        "aliases": [],
        "help": "Print a resolved configuration value",
        "args": [
          {
            "key": "key",
            "flags": [],
            "n": "?",
            "help": "Configuration key (e.g., model)"
          },
          {
            "key": "json",
            "flags": [
              "--json"
            ],
            "action": "store_true"
          },
          {
            "key": "raw",
            "flags": [
              "--raw"
            ],
            "action": "store_true",
            "help": "Read the stored configuration without merging defaults. Sensitive values stay masked."
          }
        ],
        "children": [],
        "defaults": {
          "key": null,
          "json": false,
          "raw": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "set",
        "aliases": [],
        "help": "Set a configuration value",
        "args": [
          {
            "key": "key",
            "flags": [],
            "n": "?",
            "help": "Configuration key (e.g., model, terminal.backend)"
          },
          {
            "key": "value",
            "flags": [],
            "n": "?",
            "help": "Value to set"
          },
          {
            "key": "force",
            "flags": [
              "--force"
            ],
            "action": "store_true",
            "help": "Allow an unknown key or explicitly replace a configuration section."
          }
        ],
        "children": [],
        "defaults": {
          "key": null,
          "value": null,
          "force": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "unset",
        "aliases": [],
        "help": "Remove a configuration value",
        "args": [
          {
            "key": "key",
            "flags": [],
            "n": "?",
            "help": "Configuration key to remove"
          }
        ],
        "children": [],
        "defaults": {
          "key": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "path",
        "aliases": [],
        "help": "Print config file path",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      },
      {
        "name": "env-path",
        "aliases": [],
        "help": "Print .env file path",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      },
      {
        "name": "check",
        "aliases": [],
        "help": "Check for missing/outdated config",
        "args": [
          {"key":"environment","flags":["--environment"],"action":"store_true","help":"Inspect declared environment inputs without displaying values"},
          {"key":"module","flags":["--module"],"help":"Limit --environment to a module or group, such as agent"}
        ],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      },
      {
        "name": "patch",
        "aliases": [],
        "help": "Preview a local YAML patch or commit it with --apply",
        "args": [
          {
            "key": "patch",
            "flags": [],
            "n": "?"
          },
          {
            "key": "apply",
            "flags": [
              "--apply"
            ],
            "action": "store_true"
          },
          {
            "key": "force",
            "flags": [
              "--force"
            ],
            "action": "store_true",
            "help": "Write a key the running version doesn't recognize: an unknown path under a known section is otherwise refused, and an unknown top-level key is written with a notice."
          }
        ],
        "children": [],
        "defaults": {
          "patch": null,
          "apply": false,
          "force": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "migrate",
        "aliases": [],
        "help": "Preview configuration migration or commit reviewed steps with --apply",
        "args": [
          {
            "key": "apply",
            "flags": [
              "--apply"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "apply": false
        },
        "dest": "",
        "groups": []
      }
    ],
    "defaults": {},
    "dest": "config_command",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid config argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
