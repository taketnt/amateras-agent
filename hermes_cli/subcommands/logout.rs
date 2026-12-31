//! logout argument definitions. Execution belongs to the registered handler.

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

super::_shared::define_commands!(SPEC);
