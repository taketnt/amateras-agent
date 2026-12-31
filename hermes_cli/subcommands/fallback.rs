//! fallback argument definitions. Execution belongs to the registered handler.

const SPEC: &str = r###"[
  {
    "name": "fallback",
    "aliases": [],
    "help": "Manage fallback providers (tried when the primary model fails)",
    "args": [],
    "children": [
      {
        "name": "list",
        "aliases": [
          "ls"
        ],
        "help": "Show the current fallback chain (default when no subcommand)",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      },
      {
        "name": "add",
        "aliases": [],
        "help": "Pick a provider + model (same picker as `amateras model`) and append to the chain",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      },
      {
        "name": "remove",
        "aliases": [
          "rm"
        ],
        "help": "Pick an entry to delete from the chain",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      },
      {
        "name": "clear",
        "aliases": [],
        "help": "Remove all fallback entries",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      },
      {
        "name": "check",
        "aliases": [],
        "help": "Check each fallback entry is usable, without starting an agent session (exit 1 if not)",
        "args": [
          {
            "key": "live",
            "flags": [
              "--live"
            ],
            "action": "store_true",
            "help": "Also send one minimal inference request per entry (on that entry's own provider/model)"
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
          "live": false,
          "json": false
        },
        "dest": "",
        "groups": []
      }
    ],
    "defaults": {},
    "dest": "fallback_command",
    "groups": []
  }
]"###;

super::_shared::define_commands!(SPEC);
