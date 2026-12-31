//! login argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "login",
    "aliases": [],
    "help": "",
    "args": [
      {
        "key": "provider",
        "flags": [
          "--provider"
        ],
        "help": "(deprecated) Provider name; ignored — see `amateras model`"
      },
      {
        "key": "client_id",
        "flags": [
          "--client-id"
        ],
        "help": "OAuth client id to use (default: amateras-cli)"
      },
      {
        "key": "scope",
        "flags": [
          "--scope"
        ],
        "help": "OAuth scope to request"
      },
      {
        "key": "no_browser",
        "flags": [
          "--no-browser"
        ],
        "action": "store_true",
        "help": "Do not attempt to open the browser automatically"
      },
      {
        "key": "timeout",
        "flags": [
          "--timeout"
        ],
        "type": "float",
        "help": "HTTP request timeout in seconds (default: 15)"
      },
      {
        "key": "ca_bundle",
        "flags": [
          "--ca-bundle"
        ],
        "help": "Path to CA bundle PEM file for TLS verification"
      },
      {
        "key": "insecure",
        "flags": [
          "--insecure"
        ],
        "action": "store_true",
        "help": "Disable TLS verification (testing only)"
      }
    ],
    "children": [],
    "defaults": {
      "provider": null,
      "client_id": null,
      "scope": null,
      "no_browser": false,
      "timeout": 15,
      "ca_bundle": null,
      "insecure": false
    },
    "dest": "",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid login argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
