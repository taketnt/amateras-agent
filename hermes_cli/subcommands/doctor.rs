//! doctor argument definitions. Execution belongs to the registered handler.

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
        "help": "Acknowledge a security advisory by ID and exit. After ack, the advisory will no longer trigger startup banners. Run `amateras doctor` first to see active advisories and their IDs.",
        "metavar": "ADVISORY_ID"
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

super::_shared::define_commands!(SPEC);
