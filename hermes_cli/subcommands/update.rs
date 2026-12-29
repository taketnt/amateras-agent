//! update argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "update",
    "aliases": [],
    "help": "Update Amateras Agent to the latest version",
    "args": [
      {
        "key": "gateway",
        "flags": [
          "--gateway"
        ],
        "action": "store_true"
      },
      {
        "key": "check",
        "flags": [
          "--check"
        ],
        "action": "store_true"
      },
      {
        "key": "plan",
        "flags": [
          "--plan"
        ],
        "action": "store_true"
      },
      {
        "key": "list_venv_holders",
        "flags": [
          "--list-venv-holders"
        ],
        "action": "store_true"
      },
      {
        "key": "check_state_compat",
        "flags": [
          "--check-state-compat"
        ],
        "action": "store_true"
      },
      {
        "key": "no_backup",
        "flags": [
          "--no-backup"
        ],
        "action": "store_true"
      },
      {
        "key": "backup",
        "flags": [
          "--backup"
        ],
        "action": "store_true"
      },
      {
        "key": "yes",
        "flags": [
          "--yes",
          "-y"
        ],
        "action": "store_true"
      },
      {
        "key": "keep_stash",
        "flags": [
          "--keep-stash"
        ],
        "action": "store_true"
      },
      {
        "key": "branch",
        "flags": [
          "--branch"
        ]
      },
      {
        "key": "switch_branch",
        "flags": [
          "--switch-branch"
        ],
        "action": "store_true"
      },
      {
        "key": "force",
        "flags": [
          "--force"
        ],
        "action": "store_true"
      },
      {
        "key": "force_venv",
        "flags": [
          "--force-venv"
        ],
        "action": "store_true"
      },
      {
        "key": "set_channel",
        "flags": [
          "--set-channel"
        ],
        "type": "validate_name"
      },
      {
        "key": "install_id",
        "flags": [
          "--install-id"
        ],
        "action": "store_true"
      },
      {
        "key": "channel",
        "flags": [
          "--channel"
        ],
        "type": "validate_name"
      },
      {
        "key": "no_gateway_restart",
        "flags": [
          "--no-gateway-restart"
        ],
        "action": "store_true"
      }
    ],
    "children": [],
    "defaults": {
      "gateway": false,
      "check": false,
      "plan": false,
      "list_venv_holders": false,
      "check_state_compat": false,
      "no_backup": false,
      "backup": false,
      "yes": false,
      "keep_stash": false,
      "branch": null,
      "switch_branch": false,
      "force": false,
      "force_venv": false,
      "set_channel": null,
      "install_id": false,
      "channel": null,
      "no_gateway_restart": false
    },
    "dest": "",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        serde_json::from_str(SPEC).expect("invalid update argument schema")
    })
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
