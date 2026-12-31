//! acp argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "acp",
    "aliases": [],
    "help": "Run Amateras Agent as an ACP (Agent Client Protocol) server",
    "args": [
      {
        "key": "accept_hooks",
        "flags": [
          "--accept-hooks"
        ],
        "action": "store_true"
      },
      {
        "key": "acp_version",
        "flags": [
          "--version"
        ],
        "action": "store_true",
        "help": "Print Amateras ACP version and exit"
      },
      {
        "key": "check",
        "flags": [
          "--check"
        ],
        "action": "store_true",
        "help": "Verify ACP dependencies and adapter imports, then exit"
      },
      {
        "key": "setup",
        "flags": [
          "--setup"
        ],
        "action": "store_true",
        "help": "Run interactive Amateras provider/model setup for ACP terminal auth"
      },
      {
        "key": "setup_browser",
        "flags": [
          "--setup-browser"
        ],
        "action": "store_true",
        "help": "Install PM's pinned Chromium for browser_exec (idempotent)."
      },
      {
        "key": "assume_yes",
        "flags": [
          "--yes",
          "-y"
        ],
        "action": "store_true",
        "help": "Accept all prompts (used by --setup-browser to skip the ~400 MB Chromium download confirmation)."
      }
    ],
    "children": [],
    "defaults": {
      "acp_version": false,
      "check": false,
      "setup": false,
      "setup_browser": false,
      "assume_yes": false
    },
    "dest": "",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid acp argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
