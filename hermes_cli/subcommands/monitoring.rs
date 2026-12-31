//! monitoring argument definitions. Execution belongs to the registered handler.

const SPEC: &str = r###"[
  {
    "name": "monitoring",
    "aliases": [],
    "help": "Inspect gateway monitoring (health & diagnostics export)",
    "args": [],
    "children": [
      {
        "name": "status",
        "aliases": [],
        "help": "Show monitoring settings, export state, and redaction posture",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      }
    ],
    "defaults": {},
    "dest": "monitoring_action",
    "groups": [],
    "description": "Inspect the monitoring configuration and diagnostic redaction settings."
  }
]"###;

super::_shared::define_commands!(SPEC);
