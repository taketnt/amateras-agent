//! doctor argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "doctor",
    "aliases": [],
    "help": "Check configuration and dependencies",
    "args": [
      {
        "key": "fix",
        "flags": [
          "--fix"
        ],
        "action": "store_true",
        "help": "Attempt to fix issues automatically"
      },
      {
        "key": "live",
        "flags": [
          "--live"
        ],
        "action": "store_true",
        "help": "Opt-in: run one bounded, read-only real-call health probe per configured tool backend (Firecrawl/FAL/browser/MCP/TTS/STT) after the static checks. Makes real network calls."
      },
      {
        "key": "ack",
        "flags": [
          "--ack"
        ],
        "help": "Acknowledge a security advisory by ID and exit. After ack, the advisory will no longer trigger startup banners. Run `amateras doctor` first to see active advisories and their IDs."
      }
    ],
    "children": [],
    "defaults": {
      "fix": false,
      "live": false,
      "ack": null
    },
    "dest": "",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid doctor argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
