//! dump argument definitions. Execution belongs to the registered handler.

const SPEC: &str = r###"[
  {
    "name": "dump",
    "aliases": [],
    "help": "Dump setup summary for support/debugging",
    "args": [
      {
        "key": "show_keys",
        "flags": [
          "--show-keys"
        ],
        "action": "store_true",
        "help": "Show redacted API key prefixes (first/last 4 chars) instead of just set/not set"
      }
    ],
    "children": [],
    "defaults": {
      "show_keys": false
    },
    "dest": "",
    "groups": []
  }
]"###;

super::_shared::define_commands!(SPEC);
