//! debug argument definitions. Execution belongs to the registered handler.

const SPEC: &str = r###"[
  {
    "name": "debug",
    "aliases": [],
    "help": "Debug tools — upload logs and system info for support",
    "args": [],
    "children": [
      {
        "name": "share",
        "aliases": [],
        "help": "Upload an allowlisted debug summary to a public paste",
        "args": [
          {
            "key": "lines",
            "flags": [
              "--lines"
            ],
            "type": "int"
          },
          {
            "key": "expire",
            "flags": [
              "--expire"
            ],
            "type": "int"
          },
          {
            "key": "local",
            "flags": [
              "--local"
            ],
            "action": "store_true",
            "help": "Print the report locally instead of uploading"
          },
          {
            "key": "yes",
            "flags": [
              "-y",
              "--yes"
            ],
            "action": "store_true",
            "help": "Skip the confirmation prompt and upload immediately. Required in non-interactive contexts (scripts/CI); without it, and with no TTY on stdin, the command refuses rather than upload silently."
          },
          {
            "key": "no_redact",
            "flags": [
              "--no-redact"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "lines": 200,
          "expire": 1,
          "local": false,
          "yes": false,
          "no_redact": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "delete",
        "aliases": [],
        "help": "Delete a paste uploaded by 'amateras debug share'",
        "args": [
          {
            "key": "urls",
            "flags": [],
            "n": "*"
          }
        ],
        "children": [],
        "defaults": {
          "urls": []
        },
        "dest": "",
        "groups": []
      }
    ],
    "defaults": {},
    "dest": "debug_command",
    "groups": []
  }
]"###;

super::_shared::define_commands!(SPEC);
