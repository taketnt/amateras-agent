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
            "n": "?",
            "help": "Only show accounts of this app"
          },
          {
            "key": "all",
            "flags": [
              "--all"
            ],
            "action": "store_true",
            "help": "Also show retired accounts"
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
            "flags": [],
            "help": "App to connect, for example gmail"
          },
          {
            "key": "alias",
            "flags": [
              "--alias"
            ],
            "help": "Name for a new account (for example work); with --reconnect, the name or label to repair"
          },
          {
            "key": "reconnect",
            "flags": [
              "--reconnect"
            ],
            "action": "store_true",
            "help": "Repair an account that stopped working"
          },
          {
            "key": "force",
            "flags": [
              "--force"
            ],
            "action": "store_true",
            "help": "With --reconnect, sign in again even if the account is connected"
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
            "flags": [],
            "help": "App the account belongs to"
          },
          {
            "key": "name",
            "flags": [],
            "help": "Current name or label of the account"
          },
          {
            "key": "to",
            "flags": [
              "--to"
            ],
            "required": true,
            "help": "New name for the account"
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
            "flags": [],
            "help": "App the account belongs to"
          },
          {
            "key": "alias",
            "flags": [
              "--alias"
            ],
            "help": "Name or label of the account to remove"
          },
          {
            "key": "yes",
            "flags": [
              "--yes",
              "-y"
            ],
            "action": "store_true",
            "help": "Skip the confirmation prompt"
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
            "flags": [],
            "help": "App, for example gmail, or mcp:<server> for a configured MCP server"
          },
          {
            "key": "tool",
            "flags": [],
            "help": "Tool to run, for example GMAIL_FETCH_EMAILS"
          },
          {
            "key": "call_args",
            "flags": [
              "--args"
            ],
            "type": "_json_object",
            "help": "The tool's arguments as a JSON object"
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
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid connectors argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
