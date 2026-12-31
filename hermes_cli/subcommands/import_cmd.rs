//! import argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "import",
    "aliases": [],
    "help": "Restore a Amateras backup from a zip file",
    "args": [
      {
        "key": "zipfile",
        "flags": [],
        "help": "Path to the backup zip file"
      },
      {
        "key": "force",
        "flags": [
          "--force",
          "-f"
        ],
        "action": "store_true",
        "help": "Overwrite existing files without confirmation"
      },
      {
        "key": "keep_host",
        "flags": [
          "--keep-host"
        ],
        "action": "store_true"
      },
      {
        "key": "messaging_off",
        "flags": [
          "--messaging-off"
        ],
        "action": "store_true",
        "help": "With --keep-host: every messaging bot the backup runs (Telegram, Discord, ...) arrives switched off, token and settings kept, so the computer it came from keeps answering. Turn each on on the Messaging page. The Desktop transfer passes it; an undo does not"
      },
      {
        "key": "routines_paused",
        "flags": [
          "--routines-paused"
        ],
        "action": "store_true",
        "help": "With --keep-host: every scheduled job the backup brings arrives paused, so the computer it came from stays the only one running it. Resume each on the Routines page (or amateras cron resume). The Desktop transfer passes it; an undo does not"
      }
    ],
    "children": [],
    "defaults": {
      "zipfile": null,
      "force": false,
      "keep_host": false,
      "messaging_off": false,
      "routines_paused": false
    },
    "dest": "",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid import_cmd argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
