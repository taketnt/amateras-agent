//! webhook argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "webhook",
    "aliases": [],
    "help": "Manage dynamic webhook subscriptions",
    "args": [],
    "children": [
      {
        "name": "subscribe",
        "aliases": [
          "add"
        ],
        "help": "Create a webhook subscription",
        "args": [
          {
            "key": "name",
            "flags": []
          },
          {
            "key": "prompt",
            "flags": [
              "--prompt"
            ]
          },
          {
            "key": "events",
            "flags": [
              "--events"
            ]
          },
          {
            "key": "description",
            "flags": [
              "--description"
            ]
          },
          {
            "key": "skills",
            "flags": [
              "--skills"
            ]
          },
          {
            "key": "deliver",
            "flags": [
              "--deliver"
            ]
          },
          {
            "key": "deliver_chat_id",
            "flags": [
              "--deliver-chat-id"
            ]
          },
          {
            "key": "secret",
            "flags": [
              "--secret"
            ]
          },
          {
            "key": "signature",
            "flags": [
              "--signature"
            ],
            "choices": [
              "generic",
              "github",
              "gitlab",
              "linear"
            ]
          },
          {
            "key": "route_profile",
            "flags": [
              "--route-profile"
            ]
          },
          {
            "key": "deliver_only",
            "flags": [
              "--deliver-only"
            ],
            "action": "store_true"
          },
          {
            "key": "mirror_to_session",
            "flags": [
              "--mirror-to-session"
            ],
            "action": "store_true"
          },
          {
            "key": "script",
            "flags": [
              "--script"
            ]
          },
          {
            "key": "cron_job",
            "flags": [
              "--cron-job"
            ]
          },
          {
            "key": "batch_window",
            "flags": [
              "--batch-window"
            ],
            "type": "float"
          },
          {
            "key": "batch_max",
            "flags": [
              "--batch-max"
            ],
            "type": "int"
          }
        ],
        "children": [],
        "defaults": {
          "name": null,
          "prompt": "",
          "events": "",
          "description": "",
          "skills": "",
          "deliver": "log",
          "deliver_chat_id": "",
          "secret": "",
          "signature": null,
          "route_profile": null,
          "deliver_only": false,
          "mirror_to_session": false,
          "script": "",
          "cron_job": "",
          "batch_window": null,
          "batch_max": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "list",
        "aliases": [
          "ls"
        ],
        "help": "List all dynamic subscriptions",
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
        "help": "Remove a subscription",
        "args": [
          {
            "key": "name",
            "flags": []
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
        "name": "test",
        "aliases": [],
        "help": "Send a test POST to a webhook route",
        "args": [
          {
            "key": "name",
            "flags": []
          },
          {
            "key": "payload",
            "flags": [
              "--payload"
            ]
          }
        ],
        "children": [],
        "defaults": {
          "name": null,
          "payload": ""
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "pending",
        "aliases": [],
        "help": "Show events queued for a batched cron route",
        "args": [
          {
            "key": "name",
            "flags": []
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
        "name": "flush",
        "aliases": [],
        "help": "Run a batched cron route's queued events now",
        "args": [
          {
            "key": "name",
            "flags": []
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
    "dest": "webhook_action",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        serde_json::from_str(SPEC).expect("invalid webhook argument schema")
    })
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
