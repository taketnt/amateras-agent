//! prompt-size argument definitions. Execution belongs to the registered handler.

const SPEC: &str = r###"[
  {
    "name": "prompt-size",
    "aliases": [],
    "help": "Show a byte breakdown of the system prompt + tool schemas",
    "args": [
      {
        "key": "platform",
        "flags": [
          "--platform"
        ],
        "help": "Platform to simulate (cli, telegram, discord, ...). Default: cli"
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
      "platform": "cli",
      "json": false
    },
    "dest": "",
    "groups": []
  }
]"###;

super::_shared::define_commands!(SPEC);
