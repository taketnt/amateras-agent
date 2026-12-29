//! uninstall argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "uninstall",
    "aliases": [],
    "help": "Uninstall Amateras Agent",
    "args": [
      {
        "key": "full",
        "flags": [
          "--full"
        ],
        "action": "store_true"
      },
      {
        "key": "gui",
        "flags": [
          "--gui"
        ],
        "action": "store_true"
      },
      {
        "key": "data",
        "flags": [
          "--data"
        ],
        "action": "store_true"
      },
      {
        "key": "migrate_from_source",
        "flags": [
          "--migrate-from-source"
        ]
      },
      {
        "key": "keep_checkout",
        "flags": [
          "--keep-checkout"
        ],
        "action": "store_true"
      },
      {
        "key": "force_stop",
        "flags": [
          "--force-stop"
        ],
        "action": "store_true"
      },
      {
        "key": "json",
        "flags": [
          "--json"
        ],
        "action": "store_true"
      },
      {
        "key": "inspect_source_migration",
        "flags": [
          "--inspect-source-migration"
        ],
        "action": "store_true",
        "hidden": true
      },
      {
        "key": "running_app_path",
        "flags": [
          "--running-app-path"
        ],
        "hidden": true
      },
      {
        "key": "bundle_version",
        "flags": [
          "--bundle-version"
        ],
        "hidden": true
      },
      {
        "key": "bundle_commit",
        "flags": [
          "--bundle-commit"
        ],
        "hidden": true
      },
      {
        "key": "bundle_commit_date",
        "flags": [
          "--bundle-commit-date"
        ],
        "type": "int",
        "hidden": true
      },
      {
        "key": "no_reregister_service",
        "flags": [
          "--no-reregister-service"
        ],
        "action": "store_true",
        "hidden": true
      },
      {
        "key": "gui_summary",
        "flags": [
          "--gui-summary"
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
        "key": "dry_run",
        "flags": [
          "--dry-run"
        ],
        "action": "store_true"
      },
      {
        "key": "desktop_userdata",
        "flags": [
          "--desktop-userdata"
        ],
        "hidden": true
      }
    ],
    "children": [],
    "defaults": {
      "full": false,
      "gui": false,
      "data": false,
      "migrate_from_source": null,
      "keep_checkout": false,
      "force_stop": false,
      "json": false,
      "inspect_source_migration": false,
      "running_app_path": null,
      "bundle_version": null,
      "bundle_commit": null,
      "bundle_commit_date": null,
      "no_reregister_service": false,
      "gui_summary": false,
      "yes": false,
      "dry_run": false,
      "desktop_userdata": null
    },
    "dest": "",
    "groups": [
      {
        "required": false,
        "members": [
          0,
          1,
          2,
          3
        ]
      }
    ]
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        serde_json::from_str(SPEC).expect("invalid uninstall argument schema")
    })
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
