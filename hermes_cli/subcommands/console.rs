//! console argument definitions. Execution belongs to the registered handler.

const SPEC: &str = r###"[
  {
    "name": "console",
    "aliases": [],
    "help": "Open the safe Amateras command console",
    "args": [],
    "children": [],
    "defaults": {},
    "dest": "",
    "groups": [],
    "description": "Show the restricted command console interface."
  }
]"###;

super::_shared::define_commands!(SPEC);
