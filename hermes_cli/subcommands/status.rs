//! status argument definitions. Execution belongs to the registered handler.

const SPEC: &str = r###"[
  {
    "name": "status",
    "aliases": [],
    "help": "Show status of all components",
    "args": [
      {
        "key": "full",
        "flags": [
          "--full",
          "--all"
        ],
        "action": "store_true",
        "help": "Show every section (keys redacted) instead of the one-screen summary"
      },
      {
        "key": "deep",
        "flags": [
          "--deep"
        ],
        "action": "store_true",
        "help": "Run deep checks (implies --full; may take longer)"
      }
    ],
    "children": [],
    "defaults": {
      "full": false,
      "deep": false
    },
    "dest": "",
    "groups": []
  }
]"###;

super::_shared::define_commands!(SPEC);
