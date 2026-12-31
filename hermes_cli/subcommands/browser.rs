//! browser argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "browser",
    "aliases": [],
    "help": "Real-profile browsing helpers (close a browser locking its profile)",
    "args": [],
    "children": [
      {
        "name": "close-profile",
        "aliases": [],
        "help": "Close the browser locking your real profile (asks nothing — run only with the user's explicit OK; loses unsaved tabs)",
        "args": [
          {
            "key": "browser",
            "flags": [
              "--browser"
            ],
            "help": "Override the resolved browser (chrome/edge/brave/brave-origin/chromium)"
          }
        ],
        "children": [],
        "defaults": {
          "browser": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "profiles",
        "aliases": [],
        "help": "List the browsers and profiles real-profile browsing can use",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      },
      {
        "name": "export-signins",
        "aliases": [],
        "help": "",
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
      }
    ],
    "defaults": {},
    "dest": "browser_action",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid browser argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
