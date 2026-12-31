//! logs argument definitions. Execution belongs to the registered handler.

const SPEC: &str = r###"[
  {
    "name": "logs",
    "aliases": [],
    "help": "View and filter Amateras log files",
    "args": [
      {
        "key": "log_name",
        "flags": [],
        "n": "?",
        "help": "Log to view: agent (default), errors, gateway, gui, desktop, update, handoff, or 'list' to show available files"
      },
      {
        "key": "lines",
        "flags": [
          "-n",
          "--lines"
        ],
        "type": "int",
        "help": "Number of lines to show (default: 50)"
      },
      {
        "key": "follow",
        "flags": [
          "-f",
          "--follow"
        ],
        "action": "store_true",
        "help": "Follow the log in real time (like tail -f)"
      },
      {
        "key": "level",
        "flags": [
          "--level"
        ],
        "help": "Minimum log level to show (DEBUG, INFO, WARNING, ERROR)",
        "metavar": "LEVEL"
      },
      {
        "key": "session",
        "flags": [
          "--session"
        ],
        "help": "Filter lines containing this session ID substring",
        "metavar": "ID"
      },
      {
        "key": "since",
        "flags": [
          "--since"
        ],
        "help": "Show lines since TIME ago (e.g. 1h, 30m, 2d)",
        "metavar": "TIME"
      },
      {
        "key": "component",
        "flags": [
          "--component"
        ],
        "help": "Filter by component: gateway, agent, tools, cli, cron, gui",
        "metavar": "NAME"
      }
    ],
    "children": [],
    "defaults": {
      "log_name": "agent",
      "lines": 50,
      "follow": false,
      "level": null,
      "session": null,
      "since": null,
      "component": null
    },
    "dest": "",
    "groups": []
  }
]"###;

super::_shared::define_commands!(SPEC);
