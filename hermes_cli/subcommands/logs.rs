//! logs argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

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
        "help": "Minimum log level to show (DEBUG, INFO, WARNING, ERROR)"
      },
      {
        "key": "session",
        "flags": [
          "--session"
        ],
        "help": "Filter lines containing this session ID substring"
      },
      {
        "key": "since",
        "flags": [
          "--since"
        ],
        "help": "Show lines since TIME ago (e.g. 1h, 30m, 2d)"
      },
      {
        "key": "component",
        "flags": [
          "--component"
        ],
        "help": "Filter by component: gateway, agent, tools, cli, cron, gui"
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

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid logs argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
