//! clipboard argument definitions. Execution belongs to the registered handler.

const SPEC: &str = r###"[
  {
    "name": "clipboard",
    "aliases": [],
    "help": "Read this machine's clipboard (device-local)",
    "args": [],
    "children": [
      {
        "name": "image",
        "aliases": [],
        "help": "Write the clipboard image to a file as PNG",
        "args": [
          {
            "key": "out",
            "flags": [
              "--out"
            ],
            "required": true,
            "help": "File to write",
            "metavar": "PATH"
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
          "out": null,
          "json": false
        },
        "dest": "",
        "groups": []
      }
    ],
    "defaults": {},
    "dest": "clipboard_action",
    "groups": [],
    "required": true
  }
]"###;

super::_shared::define_commands!(SPEC);
