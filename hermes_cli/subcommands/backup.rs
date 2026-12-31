//! backup argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "backup",
    "aliases": [],
    "help": "Back up Amateras home directory to a zip file",
    "args": [
      {
        "key": "output",
        "flags": [
          "-o",
          "--output"
        ],
        "help": "Output path for the zip file (default: ~/amateras-backup-<timestamp>.zip)"
      },
      {
        "key": "quick",
        "flags": [
          "-q",
          "--quick"
        ],
        "action": "store_true",
        "help": "Quick snapshot: only critical state files (config, state.db, .env, auth, cron)"
      },
      {
        "key": "label",
        "flags": [
          "-l",
          "--label"
        ],
        "help": "Label for the snapshot (only used with --quick)"
      },
      {
        "key": "keep",
        "flags": [
          "-k",
          "--keep"
        ],
        "type": "_non_negative_keep",
        "help": "After a full backup, delete older amateras-backup-*.zip files in the output directory beyond the newest N (default 3; 0 keeps everything)"
      },
      {
        "key": "routines_paused",
        "flags": [
          "--routines-paused"
        ],
        "action": "store_true"
      }
    ],
    "children": [],
    "defaults": {
      "output": null,
      "quick": false,
      "label": null,
      "keep": 3,
      "routines_paused": false
    },
    "dest": "",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid backup argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
