//! moa argument definitions. Execution belongs to the registered handler.

const SPEC: &str = r###"[
  {
    "name": "moa",
    "aliases": [],
    "help": "Configure Mixture of Agents provider/model slots",
    "args": [],
    "children": [
      {
        "name": "list",
        "aliases": [
          "ls"
        ],
        "help": "Show current MoA model slots",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      },
      {
        "name": "configure",
        "aliases": [
          "config"
        ],
        "help": "Interactively pick MoA models",
        "args": [
          {
            "key": "name",
            "flags": [],
            "n": "?",
            "help": "Preset name to create or update"
          }
        ],
        "children": [],
        "defaults": {
          "name": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "delete",
        "aliases": [
          "rm"
        ],
        "help": "Delete a MoA preset",
        "args": [
          {
            "key": "name",
            "flags": [],
            "help": "Preset name to delete"
          }
        ],
        "children": [],
        "defaults": {
          "name": null
        },
        "dest": "",
        "groups": []
      }
    ],
    "defaults": {},
    "dest": "moa_command",
    "groups": [],
    "description": "Configure the provider/model set used by /moa <prompt>."
  }
]"###;

super::_shared::define_commands!(SPEC);
