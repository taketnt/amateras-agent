//! pause, resume argument definitions. Execution belongs to the registered handler.

const SPEC: &str = r###"[
  {
    "name": "pause",
    "aliases": [],
    "help": "Emergency stop: pause cron/kanban dispatch and new gateway turns",
    "args": [
      {
        "key": "reason",
        "flags": [
          "--reason"
        ],
        "help": "Optional reason stored in the sentinel and shown to users"
      }
    ],
    "children": [],
    "defaults": {
      "reason": null
    },
    "dest": "",
    "groups": []
  },
  {
    "name": "resume",
    "aliases": [],
    "help": "Lift the emergency stop set by `amateras pause`",
    "args": [],
    "children": [],
    "defaults": {},
    "dest": "",
    "groups": []
  }
]"###;

super::_shared::define_commands!(SPEC);

crate::native::inputs::fields! {
    @module result_inputs;
    State {
        reason,
    }
}

crate::native::inputs::required! {
    State {
        reason,
    }
}
