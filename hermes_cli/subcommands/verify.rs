//! verify argument definitions. Execution belongs to the registered handler.

const SPEC: &str = r###"[
  {
    "name": "verify",
    "aliases": [],
    "help": "Detect a project's run recipe and smoke-test it",
    "args": [
      {
        "key": "path",
        "flags": [],
        "n": "?",
        "help": "Project root to verify (default: current directory)"
      },
      {
        "key": "detect_only",
        "flags": [
          "--detect-only"
        ],
        "action": "store_true",
        "help": "Only detect and print the recipe as JSON; run nothing"
      },
      {
        "key": "save",
        "flags": [
          "--save"
        ],
        "action": "store_true",
        "help": "Save the recipe as .amateras/environment.json in the project"
      },
      {
        "key": "skip_start",
        "flags": [
          "--skip-start"
        ],
        "action": "store_true",
        "help": "Run command phases but skip starting the app / readiness poll"
      },
      {
        "key": "phase",
        "flags": [
          "--phase"
        ],
        "action": "append",
        "choices": [
          "bootstrap",
          "build",
          "test",
          "start"
        ],
        "help": "Run only the given phase(s); repeatable"
      },
      {
        "key": "port",
        "flags": [
          "--port"
        ],
        "type": "int",
        "help": "Override the port used for the readiness poll"
      },
      {
        "key": "timeout",
        "flags": [
          "--timeout"
        ],
        "type": "float"
      },
      {
        "key": "ready_timeout",
        "flags": [
          "--ready-timeout"
        ],
        "type": "float"
      },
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
      "path": null,
      "detect_only": false,
      "save": false,
      "skip_start": false,
      "phase": null,
      "port": null,
      "timeout": 600,
      "ready_timeout": 60,
      "json": false
    },
    "dest": "",
    "groups": []
  }
]"###;

super::_shared::define_commands!(SPEC);

pub const DEFAULT_PHASE_TIMEOUT: f64 = 600.0;
pub const DEFAULT_READY_TIMEOUT: f64 = 60.0;
