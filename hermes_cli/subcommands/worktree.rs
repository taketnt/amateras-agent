//! worktree argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "worktree",
    "aliases": [],
    "help": "Audit and reclaim accumulated git worktrees and merged branches",
    "args": [],
    "children": [
      {
        "name": "list",
        "aliases": [
          "ls",
          "audit"
        ],
        "help": "Classify every tree: age, size, verdict, reason (default action)",
        "args": [
          {
            "key": "repo",
            "flags": [
              "--repo"
            ]
          },
          {
            "key": "json",
            "flags": [
              "--json"
            ],
            "action": "store_true"
          },
          {
            "key": "older_than",
            "flags": [
              "--older-than"
            ],
            "type": "float"
          }
        ],
        "children": [],
        "defaults": {
          "repo": null,
          "json": false,
          "older_than": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "prune",
        "aliases": [],
        "help": "Remove safe trees and delete fully-merged local branches",
        "args": [
          {
            "key": "repo",
            "flags": [
              "--repo"
            ]
          },
          {
            "key": "json",
            "flags": [
              "--json"
            ],
            "action": "store_true"
          },
          {
            "key": "older_than",
            "flags": [
              "--older-than"
            ],
            "type": "float"
          },
          {
            "key": "dry_run",
            "flags": [
              "--dry-run"
            ],
            "action": "store_true"
          },
          {
            "key": "trees_only",
            "flags": [
              "--trees-only"
            ],
            "action": "store_true"
          },
          {
            "key": "branches_only",
            "flags": [
              "--branches-only"
            ],
            "action": "store_true"
          },
          {
            "key": "emergency",
            "flags": [
              "--emergency"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "repo": null,
          "json": false,
          "older_than": null,
          "dry_run": false,
          "trees_only": false,
          "branches_only": false,
          "emergency": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "restore",
        "aliases": [],
        "help": "Recreate an archived worktree (tracked, staged and untracked files)",
        "args": [
          {
            "key": "name",
            "flags": []
          },
          {
            "key": "path",
            "flags": [
              "--path"
            ]
          },
          {
            "key": "repo",
            "flags": [
              "--repo"
            ]
          }
        ],
        "children": [],
        "defaults": {
          "name": null,
          "path": null,
          "repo": null
        },
        "dest": "",
        "groups": []
      }
    ],
    "defaults": {},
    "dest": "worktree_action",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        serde_json::from_str(SPEC).expect("invalid worktree argument schema")
    })
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
