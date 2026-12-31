//! tools argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "tools",
    "aliases": [],
    "help": "Configure which tools are enabled per platform",
    "args": [
      {
        "key": "summary",
        "flags": [
          "--summary"
        ],
        "action": "store_true",
        "help": "Print a summary of enabled tools per platform and exit"
      }
    ],
    "children": [
      {
        "name": "list",
        "aliases": [],
        "help": "Show all tools and their enabled/disabled status",
        "args": [
          {
            "key": "platform",
            "flags": [
              "--platform"
            ],
            "help": "Platform to show (default: cli)"
          }
        ],
        "children": [],
        "defaults": {
          "platform": "cli"
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "disable",
        "aliases": [],
        "help": "Disable toolsets or MCP tools",
        "args": [
          {
            "key": "names",
            "flags": [],
            "n": "+",
            "help": "Toolset name (e.g. web) or MCP tool in server:tool form"
          },
          {
            "key": "platform",
            "flags": [
              "--platform"
            ],
            "help": "Platform to apply to (default: cli)"
          }
        ],
        "children": [],
        "defaults": {
          "names": null,
          "platform": "cli"
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "enable",
        "aliases": [],
        "help": "Enable toolsets or MCP tools",
        "args": [
          {
            "key": "names",
            "flags": [],
            "n": "+",
            "help": "Toolset name or MCP tool in server:tool form"
          },
          {
            "key": "platform",
            "flags": [
              "--platform"
            ],
            "help": "Platform to apply to (default: cli)"
          }
        ],
        "children": [],
        "defaults": {
          "names": null,
          "platform": "cli"
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "post-setup",
        "aliases": [],
        "help": "Run a provider's post-setup install hook (npm/pip/binary)",
        "args": [
          {
            "key": "post_setup_key",
            "flags": [],
            "help": "Post-setup hook key (e.g. chromium, cua_driver, kittentts)"
          }
        ],
        "children": [],
        "defaults": {
          "post_setup_key": null
        },
        "dest": "",
        "groups": []
      }
    ],
    "defaults": {
      "summary": false
    },
    "dest": "tools_action",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid tools argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
