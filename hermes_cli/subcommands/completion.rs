//! completion argument definitions. Execution belongs to the registered handler.

const SPEC: &str = r###"[
  {
    "name": "completion",
    "aliases": [],
    "help": "Print shell completion script (bash, zsh, or fish)",
    "args": [
      {
        "key": "shell",
        "flags": [],
        "n": "?",
        "choices": [
          "bash",
          "zsh",
          "fish"
        ],
        "help": "Shell type (default: bash)"
      }
    ],
    "children": [],
    "defaults": {
      "shell": "bash"
    },
    "dest": "",
    "groups": []
  }
]"###;

super::_shared::define_commands!(SPEC);
