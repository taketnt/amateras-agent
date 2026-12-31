//! migrate argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "migrate",
    "aliases": [],
    "help": "Move over from another agent, or migrate retired models and deprecated settings",
    "args": [],
    "children": [
      {
        "name": "xai",
        "aliases": [],
        "help": "Migrate xAI models scheduled for retirement on May 15, 2026",
        "args": [
          {
            "key": "apply",
            "flags": [
              "--apply"
            ],
            "action": "store_true",
            "help": "Rewrite config.yaml in-place (default: dry-run, no writes)"
          },
          {
            "key": "no_backup",
            "flags": [
              "--no-backup"
            ],
            "action": "store_true",
            "help": "Skip the timestamped backup of config.yaml when applying"
          }
        ],
        "children": [],
        "defaults": {
          "apply": false,
          "no_backup": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "relay",
        "aliases": [],
        "help": "Convert legacy Amateras_NEMO_RELAY_ATIF_*/ATOF_* exporter vars into relay-plugins.toml",
        "args": [
          {
            "key": "all_profiles",
            "flags": [
              "--all-profiles"
            ],
            "action": "store_true",
            "help": "Migrate the default home and every named profile (what `amateras update` does)"
          },
          {
            "key": "no_validate",
            "flags": [
              "--no-validate"
            ],
            "action": "store_true",
            "help": "Skip activating the generated file through Relay's validator before writing it"
          }
        ],
        "children": [],
        "defaults": {
          "all_profiles": false,
          "no_validate": false
        },
        "dest": "",
        "groups": []
      }
    ],
    "defaults": {},
    "dest": "migrate_type",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid migrate argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
