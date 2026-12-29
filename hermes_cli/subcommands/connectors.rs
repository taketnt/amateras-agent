//! connectors, connector-transfer argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "connectors",
    "aliases": [],
    "help": "Manage hosted app connectors and their accounts",
    "args": [],
    "children": [
      {
        "name": "list",
        "aliases": [
          "ls"
        ],
        "help": "Show every connector and whether it is connected",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      },
      {
        "name": "accounts",
        "aliases": [],
        "help": "Show connected accounts",
        "args": [
          {
            "key": "app",
            "flags": [],
            "n": "?"
          },
          {
            "key": "all",
            "flags": [
              "--all"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "app": null,
          "all": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "connect",
        "aliases": [],
        "help": "Connect an app account in your browser",
        "args": [
          {
            "key": "app",
            "flags": []
          },
          {
            "key": "alias",
            "flags": [
              "--alias"
            ]
          },
          {
            "key": "reconnect",
            "flags": [
              "--reconnect"
            ],
            "action": "store_true"
          },
          {
            "key": "force",
            "flags": [
              "--force"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "app": null,
          "alias": null,
          "reconnect": false,
          "force": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "rename",
        "aliases": [],
        "help": "Rename an account",
        "args": [
          {
            "key": "app",
            "flags": []
          },
          {
            "key": "name",
            "flags": []
          },
          {
            "key": "to",
            "flags": [
              "--to"
            ],
            "required": true
          }
        ],
        "children": [],
        "defaults": {
          "app": null,
          "name": null,
          "to": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "disconnect",
        "aliases": [],
        "help": "Remove an account",
        "args": [
          {
            "key": "app",
            "flags": []
          },
          {
            "key": "alias",
            "flags": [
              "--alias"
            ]
          },
          {
            "key": "yes",
            "flags": [
              "--yes",
              "-y"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "app": null,
          "alias": null,
          "yes": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "enable",
        "aliases": [],
        "help": "Let this agent (profile) use an app",
        "args": [
          {
            "key": "app",
            "flags": []
          }
        ],
        "children": [],
        "defaults": {
          "app": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "disable",
        "aliases": [],
        "help": "Hide an app from this agent (profile); other agents keep it",
        "args": [
          {
            "key": "app",
            "flags": []
          }
        ],
        "children": [],
        "defaults": {
          "app": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "call",
        "aliases": [],
        "help": "Run one read-only app call and print its result as JSON",
        "args": [
          {
            "key": "connector",
            "flags": []
          },
          {
            "key": "tool",
            "flags": []
          },
          {
            "key": "call_args",
            "flags": [
              "--args"
            ],
            "type": "_json_object"
          }
        ],
        "children": [],
        "defaults": {
          "connector": null,
          "tool": null,
          "call_args": {}
        },
        "dest": "",
        "groups": []
      }
    ],
    "defaults": {},
    "dest": "connectors_action",
    "groups": []
  },
  {
    "name": "connector-transfer",
    "aliases": [],
    "help": "Process a Desktop file transfer from standard input",
    "args": [],
    "children": [],
    "defaults": {},
    "dest": "",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        serde_json::from_str(SPEC).expect("invalid connectors argument schema")
    })
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
