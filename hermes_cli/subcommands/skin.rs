//! skin argument definitions. Execution belongs to the registered handler.

const SPEC: &str = r###"[
  {
    "name": "skin",
    "aliases": [],
    "help": "List, switch, and tweak skins",
    "args": [],
    "children": [
      {
        "name": "list",
        "aliases": [],
        "help": "List available skins",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      },
      {
        "name": "use",
        "aliases": [],
        "help": "Switch the active skin",
        "args": [
          {
            "key": "name",
            "flags": [],
            "help": "Skin name"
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
        "name": "set",
        "aliases": [],
        "help": "Set one color of the active skin (e.g. `skin set ui_tool '#00FFFF'`)",
        "args": [
          {
            "key": "key",
            "flags": [],
            "help": "Color key (e.g. ui_tool, ui_accent, background)"
          },
          {
            "key": "value",
            "flags": [],
            "help": "Hex color (#rrggbb)"
          },
          {
            "key": "skin",
            "flags": [
              "--skin"
            ],
            "help": "Target a specific skin instead of the active one"
          }
        ],
        "children": [],
        "defaults": {
          "key": null,
          "value": null,
          "skin": null
        },
        "dest": "",
        "groups": []
      }
    ],
    "defaults": {},
    "dest": "skin_command",
    "groups": []
  }
]"###;

super::_shared::define_commands!(SPEC);
