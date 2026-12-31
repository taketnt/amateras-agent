//! mcp argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "mcp",
    "aliases": [],
    "help": "Manage MCP server connections",
    "args": [],
    "children": [
      {
        "name": "add",
        "aliases": [],
        "help": "Add an MCP server",
        "args": [
          {
            "key": "name",
            "flags": [],
            "help": "Server name (used as config key)"
          },
          {
            "key": "target",
            "flags": [],
            "n": "*",
            "help": "Endpoint URL or `-- <cmd> [args...]`"
          },
          {
            "key": "url",
            "flags": [
              "--url"
            ],
            "help": "HTTP/SSE endpoint URL"
          },
          {
            "key": "mcp_command",
            "flags": [
              "--command"
            ],
            "help": "Stdio command (e.g. npx)"
          },
          {
            "key": "args",
            "flags": [
              "--args"
            ],
            "n": "...",
            "help": "Arguments for stdio command"
          },
          {
            "key": "auth",
            "flags": [
              "--auth"
            ],
            "choices": [
              "oauth",
              "header"
            ],
            "help": "Auth method"
          },
          {
            "key": "preset",
            "flags": [
              "--preset"
            ],
            "help": "Known MCP preset name"
          },
          {
            "key": "env",
            "flags": [
              "--env"
            ],
            "n": "*",
            "help": "Environment variables for stdio servers (KEY=VALUE)"
          }
        ],
        "children": [],
        "defaults": {
          "name": null,
          "target": [],
          "url": null,
          "mcp_command": null,
          "args": [],
          "auth": null,
          "preset": null,
          "env": []
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "remove",
        "aliases": [
          "rm"
        ],
        "help": "Remove an MCP server",
        "args": [
          {
            "key": "name",
            "flags": [],
            "help": "Server name to remove"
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
        "name": "list",
        "aliases": [
          "ls"
        ],
        "help": "List configured MCP servers",
        "args": [
          {
            "key": "as_json",
            "flags": [
              "--json"
            ],
            "action": "store_true",
            "help": "Output machine-readable JSON"
          }
        ],
        "children": [],
        "defaults": {
          "as_json": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "get",
        "aliases": [],
        "help": "Show details for an MCP server",
        "args": [
          {
            "key": "name",
            "flags": [],
            "help": "Server name to inspect"
          },
          {
            "key": "as_json",
            "flags": [
              "--json"
            ],
            "action": "store_true",
            "help": "Output machine-readable JSON"
          },
          {
            "key": "probe",
            "flags": [
              "--probe"
            ],
            "action": "store_true",
            "help": "Connect live and list tools"
          }
        ],
        "children": [],
        "defaults": {
          "name": null,
          "as_json": false,
          "probe": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "test",
        "aliases": [],
        "help": "Probe an MCP server connection (alias for `get --probe`)",
        "args": [
          {
            "key": "name",
            "flags": [],
            "help": "Server name to test"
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
        "name": "configure",
        "aliases": [
          "config"
        ],
        "help": "Toggle tool selection",
        "args": [
          {
            "key": "name",
            "flags": [],
            "help": "Server name to configure"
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
        "name": "login",
        "aliases": [
          "reauth"
        ],
        "help": "Authenticate an OAuth MCP server",
        "args": [
          {
            "key": "name",
            "flags": [],
            "n": "?",
            "help": "Server name to authenticate (omit with --all)"
          },
          {
            "key": "all",
            "flags": [
              "--all"
            ],
            "action": "store_true",
            "help": "Authenticate every OAuth server in config"
          },
          {
            "key": "flow",
            "flags": [
              "--flow"
            ],
            "choices": [
              "browser",
              "device"
            ],
            "help": "OAuth flow: browser PKCE or RFC 8628 device code"
          }
        ],
        "children": [],
        "defaults": {
          "name": null,
          "all": false,
          "flow": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "logout",
        "aliases": [],
        "help": "Clear stored OAuth tokens without removing config",
        "args": [
          {
            "key": "name",
            "flags": [],
            "n": "?",
            "help": "Server name to sign out (omit with --all)"
          },
          {
            "key": "all",
            "flags": [
              "--all"
            ],
            "action": "store_true",
            "help": "Clear stored tokens for every server"
          }
        ],
        "children": [],
        "defaults": {
          "name": null,
          "all": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "enable",
        "aliases": [],
        "help": "Enable a configured or plugin MCP server",
        "args": [
          {
            "key": "name",
            "flags": [],
            "help": "Server name to enable"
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
        "name": "disable",
        "aliases": [],
        "help": "Disable a configured or plugin MCP server",
        "args": [
          {
            "key": "name",
            "flags": [],
            "help": "Server name to disable"
          }
        ],
        "children": [],
        "defaults": {
          "name": null
        },
        "dest": "",
        "groups": []
      }
    ],
    "defaults": {},
    "dest": "mcp_action",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid mcp argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}

pub fn dispatch(
    words: &[&str],
    host: &mut dyn super::super::mcp_config::ConfigHost,
    user: &mut Value,
    portable: &Value,
    owners: &Value,
) -> Result<Value, String> {
    match parse(words)? {
        super::_shared::Parsed::Help(text) => Ok(Value::String(text)),
        super::_shared::Parsed::Args(mut args) => {
            let action = match args["mcp_action"].as_str() {
                Some("rm") => "remove",
                Some("config") => "configure",
                Some("reauth") => "login",
                _ => "",
            };
            if !action.is_empty() {
                args["mcp_action"] = Value::from(action);
            }
            super::super::mcp_config::mcp_command(host, user, portable, owners, &args)
        }
    }
}
