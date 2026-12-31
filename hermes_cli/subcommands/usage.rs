//! usage argument definitions. Execution belongs to the registered handler.

const SPEC: &str = r###"[
  {
    "name": "usage",
    "aliases": [],
    "help": "Show account rate-limit windows (the /usage block) without starting a session",
    "args": [
      {
        "key": "provider",
        "flags": [
          "--provider"
        ],
        "help": "Provider to query (default: the configured model provider)"
      },
      {
        "key": "json",
        "flags": [
          "--json"
        ],
        "action": "store_true",
        "help": "Print one JSON document instead of the human-readable block"
      }
    ],
    "children": [],
    "defaults": {
      "provider": null,
      "json": false
    },
    "dest": "",
    "groups": []
  }
]"###;

super::_shared::define_commands!(SPEC);
