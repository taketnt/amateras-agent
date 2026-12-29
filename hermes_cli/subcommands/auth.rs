//! auth argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "auth",
    "aliases": [],
    "help": "Manage pooled provider credentials",
    "args": [],
    "children": [
      {
        "name": "add",
        "aliases": [],
        "help": "Add a pooled credential",
        "args": [
          {
            "key": "provider",
            "flags": []
          },
          {
            "key": "auth_type",
            "flags": [
              "--type"
            ],
            "choices": [
              "oauth",
              "api-key",
              "api_key"
            ]
          },
          {
            "key": "label",
            "flags": [
              "--label"
            ]
          },
          {
            "key": "priority",
            "flags": [
              "--priority"
            ],
            "type": "int"
          },
          {
            "key": "api_key",
            "flags": [
              "--api-key"
            ]
          },
          {
            "key": "client_id",
            "flags": [
              "--client-id"
            ]
          },
          {
            "key": "scope",
            "flags": [
              "--scope"
            ]
          },
          {
            "key": "no_browser",
            "flags": [
              "--no-browser"
            ],
            "action": "store_true"
          },
          {
            "key": "browser",
            "flags": [
              "--browser"
            ],
            "action": "store_true"
          },
          {
            "key": "force_consent",
            "flags": [
              "--force-consent"
            ],
            "action": "store_true"
          },
          {
            "key": "timeout",
            "flags": [
              "--timeout"
            ],
            "type": "float"
          },
          {
            "key": "insecure",
            "flags": [
              "--insecure"
            ],
            "action": "store_true"
          },
          {
            "key": "ca_bundle",
            "flags": [
              "--ca-bundle"
            ]
          }
        ],
        "children": [],
        "defaults": {
          "provider": null,
          "auth_type": null,
          "label": null,
          "priority": null,
          "api_key": null,
          "client_id": null,
          "scope": null,
          "no_browser": false,
          "browser": false,
          "force_consent": false,
          "timeout": null,
          "insecure": false,
          "ca_bundle": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "list",
        "aliases": [],
        "help": "List pooled credentials",
        "args": [
          {
            "key": "provider",
            "flags": [],
            "n": "?"
          }
        ],
        "children": [],
        "defaults": {
          "provider": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "remove",
        "aliases": [],
        "help": "Remove a pooled credential by index, id, or label",
        "args": [
          {
            "key": "provider",
            "flags": []
          },
          {
            "key": "target",
            "flags": []
          }
        ],
        "children": [],
        "defaults": {
          "provider": null,
          "target": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "reset",
        "aliases": [],
        "help": "Clear exhaustion status for a provider's credentials (all, or one target)",
        "args": [
          {
            "key": "provider",
            "flags": []
          },
          {
            "key": "target",
            "flags": [],
            "n": "?"
          }
        ],
        "children": [],
        "defaults": {
          "provider": null,
          "target": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "priority",
        "aliases": [],
        "help": "Move a pooled credential to a priority (0 = tried first under fill_first)",
        "args": [
          {
            "key": "provider",
            "flags": []
          },
          {
            "key": "target",
            "flags": []
          },
          {
            "key": "priority",
            "flags": [],
            "type": "int"
          }
        ],
        "children": [],
        "defaults": {
          "provider": null,
          "target": null,
          "priority": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "refresh",
        "aliases": [],
        "help": "Refresh a pooled OAuth credential's tokens and clear its cooldown",
        "args": [
          {
            "key": "provider",
            "flags": []
          },
          {
            "key": "target",
            "flags": [],
            "n": "?"
          }
        ],
        "children": [],
        "defaults": {
          "provider": null,
          "target": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "status",
        "aliases": [],
        "help": "Show auth status for a provider",
        "args": [
          {
            "key": "provider",
            "flags": []
          }
        ],
        "children": [],
        "defaults": {
          "provider": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "logout",
        "aliases": [],
        "help": "Log out a provider and clear stored auth state",
        "args": [
          {
            "key": "provider",
            "flags": []
          },
          {
            "key": "sub",
            "flags": [
              "--sub"
            ]
          }
        ],
        "children": [],
        "defaults": {
          "provider": null,
          "sub": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "disconnect",
        "aliases": [],
        "help": "Revoke provider account access and clear local credentials",
        "args": [
          {
            "key": "provider",
            "flags": []
          },
          {
            "key": "sub",
            "flags": [
              "--sub"
            ]
          }
        ],
        "children": [],
        "defaults": {
          "provider": null,
          "sub": null
        },
        "dest": "",
        "groups": []
      }
    ],
    "defaults": {},
    "dest": "auth_action",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        serde_json::from_str(SPEC).expect("invalid auth argument schema")
    })
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
