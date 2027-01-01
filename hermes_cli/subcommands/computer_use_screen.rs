//! screen argument definitions. Execution belongs to the registered handler.

const SPEC: &str = r###"[
  {
    "name": "screen",
    "aliases": [],
    "help": "Bot Desktop: the headless screen this profile's computer_use drives (Linux)",
    "args": [],
    "children": [
      {
        "name": "status",
        "aliases": [],
        "help": "Show whether this profile's screen is installed/running and who holds control",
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
        "name": "start",
        "aliases": [],
        "help": "Start this profile's screen",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      },
      {
        "name": "stop",
        "aliases": [],
        "help": "Stop this profile's screen (hands control back to the agent first)",
        "args": [
          {
            "key": "force",
            "flags": [
              "--force"
            ],
            "action": "store_true",
            "help": "Stop even while a human holds control from Amateras Desktop"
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
        "name": "install",
        "aliases": [],
        "help": "Install TigerVNC + Xfce core via the host package manager",
        "args": [
          {
            "key": "yes",
            "flags": [
              "-y",
              "--yes"
            ],
            "action": "store_true",
            "help": "Do not ask before running the package manager"
          }
        ],
        "children": [],
        "defaults": {
          "yes": false
        },
        "dest": "",
        "groups": []
      }
    ],
    "defaults": {},
    "dest": "computer_use_screen_action",
    "groups": []
  }
]"###;

super::_shared::define_commands!(SPEC);

crate::native::inputs::required! {
    Holder {
        holder,
        viewer_hash,
    }
}
