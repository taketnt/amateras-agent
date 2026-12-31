//! logout argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "logout",
    "aliases": [],
    "help": "Clear authentication for an inference provider",
    "args": [
      {
        "key": "provider",
        "flags": [
          "--provider"
        ],
        "choices": [
          "openai-codex",
          "xai-oauth"
        ],
        "help": "Provider to log out from (default: active provider)"
      }
    ],
    "children": [],
    "defaults": {
      "provider": null
    },
    "dest": "",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid logout argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
