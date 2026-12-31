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
            "flags": [],
            "help": "Provider id (for example: anthropic, openai-codex, openrouter)"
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
            ],
            "help": "Credential type to add"
          },
          {
            "key": "label",
            "flags": [
              "--label"
            ],
            "help": "Optional display label"
          },
          {
            "key": "priority",
            "flags": [
              "--priority"
            ],
            "type": "int",
            "help": "Place the new credential at this priority (0 = tried first under fill_first); appends last when omitted"
          },
          {
            "key": "api_key",
            "flags": [
              "--api-key"
            ],
            "help": "API key value (otherwise prompted securely)"
          },
          {
            "key": "client_id",
            "flags": [
              "--client-id"
            ],
            "help": "OAuth client id"
          },
          {
            "key": "scope",
            "flags": [
              "--scope"
            ],
            "help": "OAuth scope override"
          },
          {
            "key": "no_browser",
            "flags": [
              "--no-browser"
            ],
            "action": "store_true",
            "help": "Do not auto-open a browser for OAuth login"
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
            "action": "store_true",
            "help": "Force the OAuth consent prompt to issue a fresh refresh token"
          },
          {
            "key": "timeout",
            "flags": [
              "--timeout"
            ],
            "type": "float",
            "help": "OAuth/network timeout in seconds"
          },
          {
            "key": "insecure",
            "flags": [
              "--insecure"
            ],
            "action": "store_true",
            "help": "Disable TLS verification for OAuth login"
          },
          {
            "key": "ca_bundle",
            "flags": [
              "--ca-bundle"
            ],
            "help": "Custom CA bundle for OAuth login"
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
            "n": "?",
            "help": "Optional provider filter"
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
            "flags": [],
            "help": "Provider id"
          },
          {
            "key": "target",
            "flags": [],
            "help": "Credential index, entry id, or exact label"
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
            "flags": [],
            "help": "Provider id"
          },
          {
            "key": "target",
            "flags": [],
            "n": "?",
            "help": "Optional credential index, entry id, or exact label; clears every credential when omitted"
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
            "flags": [],
            "help": "Provider id"
          },
          {
            "key": "target",
            "flags": [],
            "help": "Credential index, entry id, or exact label"
          },
          {
            "key": "priority",
            "flags": [],
            "type": "int",
            "help": "New priority; others are renumbered"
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
            "flags": [],
            "help": "Provider id"
          },
          {
            "key": "target",
            "flags": [],
            "n": "?",
            "help": "Credential index, entry id, or exact label (required when the pool holds more than one)"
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
            "flags": [],
            "help": "Provider id"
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
            "flags": [],
            "help": "Provider id"
          },
          {
            "key": "sub",
            "flags": [
              "--sub"
            ],
            "help": "Target account subject ID (for multi-account providers)"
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
            "flags": [],
            "help": "Provider id"
          },
          {
            "key": "sub",
            "flags": [
              "--sub"
            ],
            "help": "Target account subject ID (for multi-account providers)"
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
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid auth argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
