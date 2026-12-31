//! sessions argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "sessions",
    "aliases": [],
    "help": "Manage session history (list, rename, export, prune, delete)",
    "args": [],
    "children": [
      {
        "name": "list",
        "aliases": [],
        "help": "List recent sessions",
        "args": [
          {
            "key": "source",
            "flags": [
              "--source"
            ],
            "help": "Filter by source (cli, telegram, discord, etc.)"
          },
          {
            "key": "all",
            "flags": [
              "--all"
            ],
            "action": "store_true"
          },
          {
            "key": "limit",
            "flags": [
              "--limit"
            ],
            "type": "int",
            "help": "Max sessions to show"
          },
          {
            "key": "workspace",
            "flags": [
              "--workspace"
            ],
            "help": "Only sessions in one workspace: a git repo root or project dir (matched by path substring or basename)."
          }
        ],
        "children": [],
        "defaults": {
          "source": null,
          "all": false,
          "limit": 20,
          "workspace": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "export",
        "aliases": [],
        "help": "Export sessions to JSONL, Markdown, or QMD",
        "args": [
          {
            "key": "output",
            "flags": [],
            "n": "?",
            "help": "Where to write. jsonl/html/trace: a file path, or a directory (existing, or ending in /) to write a default-named file into; - for stdout (jsonl/trace only; jsonl requires OUTPUT). md/qmd: a directory, one file per session (default: <amateras home>/session-exports)"
          },
          {
            "key": "format",
            "flags": [
              "--format"
            ],
            "choices": [
              "jsonl",
              "md",
              "qmd",
              "html",
              "trace"
            ],
            "help": "Export format (default: jsonl). 'trace' emits Claude Code JSONL for the Hugging Face Agent Trace Viewer"
          },
          {
            "key": "upload",
            "flags": [
              "--upload"
            ],
            "action": "store_true"
          },
          {
            "key": "public",
            "flags": [
              "--public"
            ],
            "action": "store_true"
          },
          {
            "key": "no_redact",
            "flags": [
              "--no-redact"
            ],
            "action": "store_true"
          },
          {
            "key": "only",
            "flags": [
              "--only"
            ],
            "choices": [
              "user-prompts"
            ],
            "help": "Export only a filtered view (user-prompts: one prompt record per line for jsonl, headed sections for md)"
          },
          {
            "key": "session_id",
            "flags": [
              "--session-id"
            ],
            "help": "Session ID or unique prefix to export"
          },
          {
            "key": "older_than",
            "flags": [
              "--older-than"
            ]
          },
          {
            "key": "newer_than",
            "flags": [
              "--newer-than"
            ]
          },
          {
            "key": "before",
            "flags": [
              "--before"
            ]
          },
          {
            "key": "after",
            "flags": [
              "--after"
            ]
          },
          {
            "key": "source",
            "flags": [
              "--source"
            ]
          },
          {
            "key": "title",
            "flags": [
              "--title"
            ]
          },
          {
            "key": "end_reason",
            "flags": [
              "--end-reason"
            ]
          },
          {
            "key": "cwd",
            "flags": [
              "--cwd"
            ]
          },
          {
            "key": "min_messages",
            "flags": [
              "--min-messages"
            ],
            "type": "int"
          },
          {
            "key": "max_messages",
            "flags": [
              "--max-messages"
            ],
            "type": "int"
          },
          {
            "key": "model",
            "flags": [
              "--model"
            ]
          },
          {
            "key": "provider",
            "flags": [
              "--provider"
            ]
          },
          {
            "key": "user",
            "flags": [
              "--user"
            ]
          },
          {
            "key": "chat_id",
            "flags": [
              "--chat-id"
            ]
          },
          {
            "key": "chat_type",
            "flags": [
              "--chat-type"
            ]
          },
          {
            "key": "branch",
            "flags": [
              "--branch"
            ]
          },
          {
            "key": "min_tokens",
            "flags": [
              "--min-tokens"
            ],
            "type": "int"
          },
          {
            "key": "max_tokens",
            "flags": [
              "--max-tokens"
            ],
            "type": "int"
          },
          {
            "key": "min_cost",
            "flags": [
              "--min-cost"
            ],
            "type": "float"
          },
          {
            "key": "max_cost",
            "flags": [
              "--max-cost"
            ],
            "type": "float"
          },
          {
            "key": "min_tool_calls",
            "flags": [
              "--min-tool-calls"
            ],
            "type": "int"
          },
          {
            "key": "max_tool_calls",
            "flags": [
              "--max-tool-calls"
            ],
            "type": "int"
          },
          {
            "key": "dry_run",
            "flags": [
              "--dry-run"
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
            "key": "redact",
            "flags": [
              "--redact"
            ],
            "action": "store_true"
          },
          {
            "key": "lineage",
            "flags": [
              "--lineage"
            ],
            "choices": [
              "single",
              "logical"
            ],
            "help": "md/qmd only: export one row or its compression lineage"
          },
          {
            "key": "delete_after_verified",
            "flags": [
              "--delete-after-verified"
            ],
            "action": "store_true"
          },
          {
            "key": "force",
            "flags": [
              "--force"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "output": null,
          "format": "jsonl",
          "upload": false,
          "public": false,
          "no_redact": false,
          "only": null,
          "session_id": null,
          "older_than": null,
          "newer_than": null,
          "before": null,
          "after": null,
          "source": null,
          "title": null,
          "end_reason": null,
          "cwd": null,
          "min_messages": null,
          "max_messages": null,
          "model": null,
          "provider": null,
          "user": null,
          "chat_id": null,
          "chat_type": null,
          "branch": null,
          "min_tokens": null,
          "max_tokens": null,
          "min_cost": null,
          "max_cost": null,
          "min_tool_calls": null,
          "max_tool_calls": null,
          "dry_run": false,
          "yes": false,
          "redact": false,
          "lineage": "single",
          "delete_after_verified": false,
          "force": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "delete",
        "aliases": [],
        "help": "Delete a specific session",
        "args": [
          {
            "key": "session_id",
            "flags": [],
            "help": "Session ID to delete"
          },
          {
            "key": "yes",
            "flags": [
              "--yes",
              "-y"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "session_id": null,
          "yes": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "prune",
        "aliases": [],
        "help": "Delete old sessions (filterable by time window, source, title, ...)",
        "args": [
          {
            "key": "older_than",
            "flags": [
              "--older-than"
            ]
          },
          {
            "key": "newer_than",
            "flags": [
              "--newer-than"
            ]
          },
          {
            "key": "before",
            "flags": [
              "--before"
            ]
          },
          {
            "key": "after",
            "flags": [
              "--after"
            ]
          },
          {
            "key": "source",
            "flags": [
              "--source"
            ]
          },
          {
            "key": "title",
            "flags": [
              "--title"
            ]
          },
          {
            "key": "end_reason",
            "flags": [
              "--end-reason"
            ]
          },
          {
            "key": "cwd",
            "flags": [
              "--cwd"
            ]
          },
          {
            "key": "min_messages",
            "flags": [
              "--min-messages"
            ],
            "type": "int"
          },
          {
            "key": "max_messages",
            "flags": [
              "--max-messages"
            ],
            "type": "int"
          },
          {
            "key": "model",
            "flags": [
              "--model"
            ]
          },
          {
            "key": "provider",
            "flags": [
              "--provider"
            ]
          },
          {
            "key": "user",
            "flags": [
              "--user"
            ]
          },
          {
            "key": "chat_id",
            "flags": [
              "--chat-id"
            ]
          },
          {
            "key": "chat_type",
            "flags": [
              "--chat-type"
            ]
          },
          {
            "key": "branch",
            "flags": [
              "--branch"
            ]
          },
          {
            "key": "min_tokens",
            "flags": [
              "--min-tokens"
            ],
            "type": "int"
          },
          {
            "key": "max_tokens",
            "flags": [
              "--max-tokens"
            ],
            "type": "int"
          },
          {
            "key": "min_cost",
            "flags": [
              "--min-cost"
            ],
            "type": "float"
          },
          {
            "key": "max_cost",
            "flags": [
              "--max-cost"
            ],
            "type": "float"
          },
          {
            "key": "min_tool_calls",
            "flags": [
              "--min-tool-calls"
            ],
            "type": "int"
          },
          {
            "key": "max_tool_calls",
            "flags": [
              "--max-tool-calls"
            ],
            "type": "int"
          },
          {
            "key": "dry_run",
            "flags": [
              "--dry-run"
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
            "key": "include_archived",
            "flags": [
              "--include-archived"
            ],
            "action": "store_true"
          },
          {
            "key": "include_pinned",
            "flags": [
              "--include-pinned"
            ],
            "action": "store_true"
          },
          {
            "key": "never_active",
            "flags": [
              "--never-active"
            ],
            "action": "store_true"
          },
          {
            "key": "force",
            "flags": [
              "--force"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "older_than": null,
          "newer_than": null,
          "before": null,
          "after": null,
          "source": null,
          "title": null,
          "end_reason": null,
          "cwd": null,
          "min_messages": null,
          "max_messages": null,
          "model": null,
          "provider": null,
          "user": null,
          "chat_id": null,
          "chat_type": null,
          "branch": null,
          "min_tokens": null,
          "max_tokens": null,
          "min_cost": null,
          "max_cost": null,
          "min_tool_calls": null,
          "max_tool_calls": null,
          "dry_run": false,
          "yes": false,
          "include_archived": false,
          "include_pinned": false,
          "never_active": false,
          "force": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "archive",
        "aliases": [],
        "help": "Bulk-archive (soft-hide) sessions matching filters — no deletion",
        "args": [
          {
            "key": "older_than",
            "flags": [
              "--older-than"
            ]
          },
          {
            "key": "newer_than",
            "flags": [
              "--newer-than"
            ]
          },
          {
            "key": "before",
            "flags": [
              "--before"
            ]
          },
          {
            "key": "after",
            "flags": [
              "--after"
            ]
          },
          {
            "key": "source",
            "flags": [
              "--source"
            ]
          },
          {
            "key": "title",
            "flags": [
              "--title"
            ]
          },
          {
            "key": "end_reason",
            "flags": [
              "--end-reason"
            ]
          },
          {
            "key": "cwd",
            "flags": [
              "--cwd"
            ]
          },
          {
            "key": "min_messages",
            "flags": [
              "--min-messages"
            ],
            "type": "int"
          },
          {
            "key": "max_messages",
            "flags": [
              "--max-messages"
            ],
            "type": "int"
          },
          {
            "key": "model",
            "flags": [
              "--model"
            ]
          },
          {
            "key": "provider",
            "flags": [
              "--provider"
            ]
          },
          {
            "key": "user",
            "flags": [
              "--user"
            ]
          },
          {
            "key": "chat_id",
            "flags": [
              "--chat-id"
            ]
          },
          {
            "key": "chat_type",
            "flags": [
              "--chat-type"
            ]
          },
          {
            "key": "branch",
            "flags": [
              "--branch"
            ]
          },
          {
            "key": "min_tokens",
            "flags": [
              "--min-tokens"
            ],
            "type": "int"
          },
          {
            "key": "max_tokens",
            "flags": [
              "--max-tokens"
            ],
            "type": "int"
          },
          {
            "key": "min_cost",
            "flags": [
              "--min-cost"
            ],
            "type": "float"
          },
          {
            "key": "max_cost",
            "flags": [
              "--max-cost"
            ],
            "type": "float"
          },
          {
            "key": "min_tool_calls",
            "flags": [
              "--min-tool-calls"
            ],
            "type": "int"
          },
          {
            "key": "max_tool_calls",
            "flags": [
              "--max-tool-calls"
            ],
            "type": "int"
          },
          {
            "key": "dry_run",
            "flags": [
              "--dry-run"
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
            "key": "include_open",
            "flags": [
              "--include-open"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "older_than": null,
          "newer_than": null,
          "before": null,
          "after": null,
          "source": null,
          "title": null,
          "end_reason": null,
          "cwd": null,
          "min_messages": null,
          "max_messages": null,
          "model": null,
          "provider": null,
          "user": null,
          "chat_id": null,
          "chat_type": null,
          "branch": null,
          "min_tokens": null,
          "max_tokens": null,
          "min_cost": null,
          "max_cost": null,
          "min_tool_calls": null,
          "max_tool_calls": null,
          "dry_run": false,
          "yes": false,
          "include_open": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "optimize",
        "aliases": [],
        "help": "Reclaim disk space: merge FTS5 segments + VACUUM (no data change)",
        "args": [
          {
            "key": "force",
            "flags": [
              "--force"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "force": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "clean-markers",
        "aliases": [],
        "help": "Permanently clear stale tool-call marker content left by sessions from before #78148",
        "args": [
          {
            "key": "dry_run",
            "flags": [
              "--dry-run"
            ],
            "action": "store_true"
          },
          {
            "key": "no_backup",
            "flags": [
              "--no-backup"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "dry_run": false,
          "no_backup": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "optimize-storage",
        "aliases": [],
        "help": "Migrate the search index to the compact v23 layout (reclaims disk on large DBs)",
        "args": [
          {
            "key": "no_vacuum",
            "flags": [
              "--no-vacuum"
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
            "key": "force",
            "flags": [
              "--force"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "no_vacuum": false,
          "yes": false,
          "force": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "repair",
        "aliases": [],
        "help": "Repair a malformed state.db schema so hidden sessions reappear",
        "args": [
          {
            "key": "check_only",
            "flags": [
              "--check-only"
            ],
            "action": "store_true"
          },
          {
            "key": "no_backup",
            "flags": [
              "--no-backup"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "check_only": false,
          "no_backup": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "set-journal-mode",
        "aliases": [],
        "help": "Convert state.db between journal_mode=WAL and DELETE offline (every holder stopped)",
        "args": [
          {
            "key": "mode",
            "flags": [],
            "choices": [
              "delete",
              "wal"
            ],
            "help": "Target journal mode"
          },
          {
            "key": "db",
            "flags": [
              "--db"
            ],
            "help": "Convert another Amateras SQLite store (e.g. kanban.db) instead of the profile's state.db"
          },
          {
            "key": "force",
            "flags": [
              "--force"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "mode": null,
          "db": null,
          "force": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "repair-routing",
        "aliases": [],
        "help": "Re-stamp gateway sessions that lost their routing identity",
        "args": [
          {
            "key": "apply",
            "flags": [
              "--apply"
            ],
            "action": "store_true"
          },
          {
            "key": "max_gap_seconds",
            "flags": [
              "--max-gap-seconds"
            ],
            "type": "float",
            "help": "Window between a keyed predecessor's last activity and an orphan's start for them to count as the same conversation (default: 900)"
          }
        ],
        "children": [],
        "defaults": {
          "apply": false,
          "max_gap_seconds": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "repair-profiles",
        "aliases": [],
        "help": "Settle session/routing state that landed under the wrong profile",
        "args": [
          {
            "key": "apply",
            "flags": [
              "--apply"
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
            "key": "yes",
            "flags": [
              "--yes",
              "-y"
            ],
            "action": "store_true"
          },
          {
            "key": "legacy_main",
            "flags": [
              "--legacy-main"
            ],
            "choices": [
              "report",
              "rekey",
              "move"
            ],
            "help": "What to do with agent:main rows found inside a named profile's store: 'rekey' them to that profile (a standalone gateway's own history, e.g. after multiplexing was switched on), 'move' them to the default store (a default chat that leaked in), or 'report' (default) — the rows themselves cannot tell the two cases apart"
          }
        ],
        "children": [],
        "defaults": {
          "apply": false,
          "json": false,
          "yes": false,
          "legacy_main": "report"
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "repair-prompts",
        "aliases": [],
        "help": "Report or clear stored system prompts degraded to a reduced-toolset build",
        "args": [
          {
            "key": "apply",
            "flags": [
              "--apply"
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
            "key": "session_id",
            "flags": [],
            "n": "?",
            "help": "Destructive override: clear this session even when its stored prompt is healthy"
          }
        ],
        "children": [],
        "defaults": {
          "apply": false,
          "json": false,
          "session_id": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "refresh-prompts",
        "aliases": [],
        "help": "Make continuing sessions rebuild their system prompt on their next turn",
        "args": [
          {
            "key": "session",
            "flags": [
              "--session"
            ],
            "help": "Refresh only this session (id or unique prefix)"
          },
          {
            "key": "json",
            "flags": [
              "--json"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "session": null,
          "json": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "recover",
        "aliases": [],
        "help": "Rebuild canonical session data into a separate clean database",
        "args": [
          {
            "key": "source",
            "flags": [
              "--source"
            ],
            "type": "Path",
            "required": true,
            "help": "Source state.db or preserved backup to inspect/recover"
          },
          {
            "key": "output",
            "flags": [
              "--output"
            ],
            "type": "Path",
            "help": "New recovery database path (required unless --inspect-only)"
          },
          {
            "key": "inspect_only",
            "flags": [
              "--inspect-only"
            ],
            "action": "store_true"
          },
          {
            "key": "work_dir",
            "flags": [
              "--work-dir"
            ],
            "type": "Path",
            "help": "Existing directory for the disposable source copy (defaults beside the output)"
          },
          {
            "key": "chunk_size",
            "flags": [
              "--chunk-size"
            ],
            "type": "int",
            "help": "Rows committed per recovery batch (default: 1000)"
          },
          {
            "key": "allow_partial",
            "flags": [
              "--allow-partial"
            ],
            "action": "store_true"
          },
          {
            "key": "report",
            "flags": [
              "--report"
            ],
            "type": "Path",
            "help": "JSON report path (defaults to <output>.recovery.json)"
          }
        ],
        "children": [],
        "defaults": {
          "source": null,
          "output": null,
          "inspect_only": false,
          "work_dir": null,
          "chunk_size": 1000,
          "allow_partial": false,
          "report": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "stats",
        "aliases": [],
        "help": "Show session store statistics",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      },
      {
        "name": "rename",
        "aliases": [],
        "help": "Set or change a session's title",
        "args": [
          {
            "key": "session_id",
            "flags": [],
            "help": "Session ID to rename"
          },
          {
            "key": "title",
            "flags": [],
            "n": "+",
            "help": "New title for the session"
          }
        ],
        "children": [],
        "defaults": {
          "session_id": null,
          "title": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "pin",
        "aliases": [],
        "help": "Pin session(s) — durable keep flag, exempt from auto-archive",
        "args": [
          {
            "key": "session_ids",
            "flags": [],
            "n": "+",
            "help": "Session ID(s) or unique prefix(es) to pin"
          }
        ],
        "children": [],
        "defaults": {
          "session_ids": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "unpin",
        "aliases": [],
        "help": "Remove the pin (durable keep flag) from session(s)",
        "args": [
          {
            "key": "session_ids",
            "flags": [],
            "n": "+",
            "help": "Session ID(s) or unique prefix(es) to unpin"
          }
        ],
        "children": [],
        "defaults": {
          "session_ids": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "pinned",
        "aliases": [],
        "help": "List pinned sessions",
        "args": [
          {
            "key": "json",
            "flags": [
              "--json"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "json": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "retitle-skills",
        "aliases": [],
        "help": "Re-title sessions whose auto-title came from a /skill's own text",
        "args": [
          {
            "key": "apply",
            "flags": [
              "--apply"
            ],
            "action": "store_true"
          },
          {
            "key": "limit",
            "flags": [
              "--limit"
            ],
            "type": "int",
            "help": "Maximum sessions to examine (default: 200)"
          }
        ],
        "children": [],
        "defaults": {
          "apply": false,
          "limit": 200
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "browse",
        "aliases": [],
        "help": "Interactive session picker — browse, search, and resume sessions",
        "args": [
          {
            "key": "source",
            "flags": [
              "--source"
            ],
            "help": "Filter by source (cli, telegram, discord, etc.)"
          },
          {
            "key": "limit",
            "flags": [
              "--limit"
            ],
            "type": "int",
            "help": "Max sessions to load (default: 500)"
          },
          {
            "key": "all",
            "flags": [
              "--all"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "source": null,
          "limit": 500,
          "all": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "import",
        "aliases": [],
        "help": "Import a Claude Code or Codex CLI session into Amateras",
        "args": [
          {
            "key": "from_source",
            "flags": [
              "--from"
            ],
            "choices": [
              "claude",
              "codex"
            ],
            "help": "Which tool to import from (default: pick across both)"
          },
          {
            "key": "path",
            "flags": [],
            "n": "?",
            "help": "Path to a specific session JSONL file (skips the picker)"
          }
        ],
        "children": [],
        "defaults": {
          "from_source": null,
          "path": null
        },
        "dest": "",
        "groups": []
      }
    ],
    "defaults": {},
    "dest": "sessions_action",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid sessions argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
