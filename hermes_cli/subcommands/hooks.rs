//! hooks argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "hooks",
    "aliases": [],
    "help": "Inspect and manage shell-script hooks",
    "args": [],
    "children": [
      {
        "name": "list",
        "aliases": [
          "ls"
        ],
        "help": "List configured hooks with matcher, timeout, and consent status",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      },
      {
        "name": "test",
        "aliases": [],
        "help": "Fire every hook matching <event> against a synthetic payload",
        "args": [
          {
            "key": "event",
            "flags": [],
            "help": "Hook event name (e.g. pre_tool_call, pre_llm_call, subagent_stop)"
          },
          {
            "key": "for_tool",
            "flags": [
              "--for-tool"
            ],
            "help": "Only fire hooks whose matcher matches this tool name (used for pre_tool_call / post_tool_call)"
          },
          {
            "key": "payload_file",
            "flags": [
              "--payload-file"
            ],
            "help": "Path to a JSON file whose contents are merged into the synthetic payload before execution"
          }
        ],
        "children": [],
        "defaults": {
          "event": null,
          "for_tool": null,
          "payload_file": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "revoke",
        "aliases": [
          "remove",
          "rm"
        ],
        "help": "Remove a command's allowlist entries (a running gateway drops it within about 30 seconds)",
        "args": [
          {
            "key": "command",
            "flags": [],
            "help": "The exact command string to revoke (as declared in config.yaml)"
          }
        ],
        "children": [],
        "defaults": {
          "command": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "doctor",
        "aliases": [],
        "help": "Check each configured hook: exec bit, allowlist, script changed since approval, JSON validity, and synthetic run timing",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      }
    ],
    "defaults": {},
    "dest": "hooks_action",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid hooks argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
