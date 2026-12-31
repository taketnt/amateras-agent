//! peer argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "peer",
    "aliases": [],
    "help": "Bot-to-bot DMs across machines (peer Amateras gateways)",
    "args": [],
    "children": [
      {
        "name": "add",
        "aliases": [
          "set"
        ],
        "help": "Register (or update) a peer gateway",
        "args": [
          {
            "key": "name",
            "flags": [],
            "help": "Peer name (lowercase slug, e.g. spark, homelab)"
          },
          {
            "key": "url",
            "flags": [
              "--url"
            ],
            "required": true
          },
          {
            "key": "key",
            "flags": [
              "--key"
            ],
            "help": "The peer's API_SERVER_KEY (stored in ~/.amateras/.env)"
          },
          {
            "key": "note",
            "flags": [
              "--note"
            ],
            "help": "Optional description"
          }
        ],
        "children": [],
        "defaults": {
          "name": null,
          "url": null,
          "key": "",
          "note": ""
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "list",
        "aliases": [
          "ls"
        ],
        "help": "List registered peers",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      },
      {
        "name": "remove",
        "aliases": [
          "rm"
        ],
        "help": "Remove a peer",
        "args": [
          {
            "key": "name",
            "flags": [],
            "help": "Peer name"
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
        "name": "dm",
        "aliases": [],
        "help": "Message an agent on a peer gateway and print its reply",
        "args": [
          {
            "key": "target",
            "flags": [],
            "help": "<peer> or <peer>/<agent> (named profile on a multiplexed peer)"
          },
          {
            "key": "message",
            "flags": [],
            "n": "?",
            "help": "Message text (or stdin)"
          },
          {
            "key": "json",
            "flags": [
              "--json"
            ],
            "action": "store_true",
            "help": "Emit a JSON result"
          }
        ],
        "children": [],
        "defaults": {
          "target": null,
          "message": null,
          "json": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "run",
        "aliases": [],
        "help": "Start a long peer turn asynchronously and return its run ID",
        "args": [
          {
            "key": "target",
            "flags": [],
            "help": "<peer> or <peer>/<agent> (named profile on a multiplexed peer)"
          },
          {
            "key": "message",
            "flags": [],
            "n": "?",
            "help": "Message text (or stdin)"
          },
          {
            "key": "idempotency_key",
            "flags": [
              "--idempotency-key"
            ],
            "help": "Stable retry key (generated when omitted)"
          },
          {
            "key": "json",
            "flags": [
              "--json"
            ],
            "action": "store_true",
            "help": "Emit a JSON result"
          }
        ],
        "children": [],
        "defaults": {
          "target": null,
          "message": null,
          "idempotency_key": null,
          "json": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "status",
        "aliases": [],
        "help": "Read the status and final output of an asynchronous peer run",
        "args": [
          {
            "key": "target",
            "flags": [],
            "help": "<peer> or <peer>/<agent> (named profile on a multiplexed peer)"
          },
          {
            "key": "run_id",
            "flags": [],
            "help": "Run ID returned by 'amateras peer run'"
          },
          {
            "key": "json",
            "flags": [
              "--json"
            ],
            "action": "store_true",
            "help": "Emit a JSON result"
          }
        ],
        "children": [],
        "defaults": {
          "target": null,
          "run_id": null,
          "json": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "stop",
        "aliases": [],
        "help": "Stop one asynchronous peer run without affecting another turn",
        "args": [
          {
            "key": "target",
            "flags": [],
            "help": "<peer> or <peer>/<agent> (named profile on a multiplexed peer)"
          },
          {
            "key": "run_id",
            "flags": [],
            "help": "Run ID returned by 'amateras peer run'"
          },
          {
            "key": "json",
            "flags": [
              "--json"
            ],
            "action": "store_true",
            "help": "Emit a JSON result"
          }
        ],
        "children": [],
        "defaults": {
          "target": null,
          "run_id": null,
          "json": false
        },
        "dest": "",
        "groups": []
      }
    ],
    "defaults": {},
    "dest": "peer_action",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid peer argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
