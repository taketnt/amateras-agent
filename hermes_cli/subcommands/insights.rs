//! insights argument definitions. Execution belongs to the registered handler.

const SPEC: &str = r###"[
  {
    "name": "insights",
    "aliases": [],
    "help": "Show usage insights and analytics",
    "args": [
      {
        "key": "days",
        "flags": [
          "--days"
        ],
        "type": "int",
        "help": "Number of days to analyze (default: 30)"
      },
      {
        "key": "source",
        "flags": [
          "--source"
        ],
        "help": "Filter by platform (cli, telegram, discord, etc.)"
      }
    ],
    "children": [],
    "defaults": {
      "days": 30,
      "source": null
    },
    "dest": "",
    "groups": []
  }
]"###;

super::_shared::define_commands!(SPEC);
