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
            ],
            "help": "Repo root (default: current repo)"
          },
          {
            "key": "json",
            "flags": [
              "--json"
            ],
            "action": "store_true",
            "help": "Machine-readable audit output (trees, external trees, branches)"
          },
          {
            "key": "older_than",
            "flags": [
              "--older-than"
            ],
            "type": "float",
            "help": "Treat reapable trees younger than DAYS as keep"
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
            ],
            "help": "Repo root (default: current repo)"
          },
          {
            "key": "json",
            "flags": [
              "--json"
            ],
            "action": "store_true",
            "help": "Machine-readable result (actions taken/planned, preserved trees)"
          },
          {
            "key": "older_than",
            "flags": [
              "--older-than"
            ],
            "type": "float",
            "help": "Only reap trees idle for at least DAYS days (safety gates still apply)"
          },
          {
            "key": "dry_run",
            "flags": [
              "--dry-run"
            ],
            "action": "store_true",
            "help": "Show the plan without changing anything"
          },
          {
            "key": "trees_only",
            "flags": [
              "--trees-only"
            ],
            "action": "store_true",
            "help": "Only remove worktrees; leave local branches alone"
          },
          {
            "key": "branches_only",
            "flags": [
              "--branches-only"
            ],
            "action": "store_true",
            "help": "Only delete merged local branches; leave worktrees alone"
          },
          {
            "key": "emergency",
            "flags": [
              "--emergency"
            ],
            "action": "store_true",
            "help": "Disk full: in every repo with Amateras worktrees, delete reinstallable dependency folders (node_modules, .venv, caches) from idle trees, then prune trees (no --json)"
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
            "flags": [],
            "help": "Archive name or tree name (see `amateras worktree list`)"
          },
          {
            "key": "path",
            "flags": [
              "--path"
            ],
            "help": "Restore here instead of the original path"
          },
          {
            "key": "repo",
            "flags": [
              "--repo"
            ],
            "help": "Repo root (default: current repo)"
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
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid worktree argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
