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
        "action": "store_true",
        "help": "Full uninstall - remove everything including configs and data"
      },
      {
        "key": "gui",
        "flags": [
          "--gui"
        ],
        "action": "store_true",
        "help": "Uninstall only the desktop Chat GUI, leaving the agent intact"
      },
      {
        "key": "data",
        "flags": [
          "--data"
        ],
        "action": "store_true",
        "help": "Remove only the active Amateras home's user data, leaving installed code intact — the one mode that works on Nix / bundled-app / Docker installs"
      },
      {
        "key": "migrate_from_source",
        "flags": [
          "--migrate-from-source"
        ],
        "help": "Bundle-safe cleanup of a managed source install at PATH (keeps all user data)"
      },
      {
        "key": "keep_checkout",
        "flags": [
          "--keep-checkout"
        ],
        "action": "store_true",
        "help": "With --migrate-from-source: stop source gateway and remove shims/services, keep repo directory"
      },
      {
        "key": "force_stop",
        "flags": [
          "--force-stop"
        ],
        "action": "store_true",
        "help": "With --migrate-from-source: stop source gateway even while turns are active"
      },
      {
        "key": "json",
        "flags": [
          "--json"
        ],
        "action": "store_true",
        "help": "Emit machine-readable JSON output (used with --migrate-from-source)"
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
        "action": "store_true",
        "help": "Print a JSON summary of installed GUI/agent artifacts and exit (used by the desktop app to gate uninstall options)"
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
        "action": "store_true",
        "help": "Print what uninstall would remove without changing anything"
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
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid uninstall argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
