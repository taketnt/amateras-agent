//! gateway argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "gateway",
    "aliases": [],
    "help": "Messaging gateway management",
    "args": [
      {
        "key": "accept_hooks",
        "flags": [
          "--accept-hooks"
        ],
        "action": "store_true"
      }
    ],
    "children": [
      {
        "name": "run",
        "aliases": [],
        "help": "Run gateway in foreground (recommended for WSL and Docker)",
        "args": [
          {
            "key": "verbose",
            "flags": [
              "-v",
              "--verbose"
            ],
            "action": "count",
            "help": "Increase stderr log verbosity (-v=INFO, -vv=DEBUG)"
          },
          {
            "key": "quiet",
            "flags": [
              "-q",
              "--quiet"
            ],
            "action": "store_true",
            "help": "Suppress all stderr log output"
          },
          {
            "key": "listen",
            "flags": [
              "--listen"
            ],
            "help": "Bind the gateway HTTP/WS listener to HOST:PORT for this run (e.g. 127.0.0.1:9119, 0.0.0.0:9119, [::1]:9119) without modifying config.yaml. Overrides webapp.host/webapp.port."
          },
          {
            "key": "replace",
            "flags": [
              "--replace"
            ],
            "action": "store_true",
            "help": "Replace any existing gateway instance (useful for systemd)"
          },
          {
            "key": "force",
            "flags": [
              "--force"
            ],
            "action": "store_true",
            "help": "Start a foreground gateway even when a systemd/launchd/s6 service already supervises this profile. Without --force, the command refuses because a second dispatcher escapes the service and can corrupt shared gateway state."
          },
          {
            "key": "no_supervise",
            "flags": [
              "--no-supervise"
            ],
            "action": "store_true"
          },
          {
            "key": "external_supervisor",
            "flags": [
              "--external-supervisor"
            ],
            "action": "store_true"
          },
          {
            "key": "idle_exit",
            "flags": [
              "--idle-exit"
            ],
            "action": "store_true",
            "hidden": true
          },
          {
            "key": "sessions_only",
            "flags": [
              "--sessions-only"
            ],
            "action": "store_true",
            "hidden": true
          },
          {
            "key": "accept_hooks",
            "flags": [
              "--accept-hooks"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "verbose": 0,
          "quiet": false,
          "listen": null,
          "replace": false,
          "force": false,
          "no_supervise": false,
          "external_supervisor": false,
          "idle_exit": false,
          "sessions_only": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "ensure",
        "aliases": [],
        "help": "Ensure a local runtime without installing or replacing a service",
        "args": [
          {
            "key": "json",
            "flags": [
              "--json"
            ],
            "action": "store_true"
          },
          {
            "key": "no_replace",
            "flags": [
              "--no-replace"
            ],
            "action": "store_true"
          },
          {
            "key": "timeout",
            "flags": [
              "--timeout"
            ],
            "help": "Total startup deadline in seconds (default: 60)"
          }
        ],
        "children": [],
        "defaults": {
          "json": false,
          "no_replace": false,
          "timeout": "60"
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "attach",
        "aliases": [],
        "help": "Attach a local client: the gateway's WebSocket URL and a single-use session ticket",
        "args": [
          {
            "key": "json",
            "flags": [
              "--json"
            ],
            "action": "store_true"
          },
          {
            "key": "start",
            "flags": [
              "--start"
            ],
            "action": "store_true"
          },
          {
            "key": "recover",
            "flags": [
              "--recover"
            ],
            "action": "store_true"
          },
          {
            "key": "timeout",
            "flags": [
              "--timeout"
            ],
            "help": "Start deadline in seconds for --start/--recover (default: 60)"
          }
        ],
        "children": [],
        "defaults": {
          "json": false,
          "start": false,
          "recover": false,
          "timeout": "60"
        },
        "dest": "",
        "groups": [
          {
            "required": false,
            "members": [
              1,
              2
            ]
          }
        ]
      },
      {
        "name": "service-status",
        "aliases": [],
        "help": "Report the login gateway service as one JSON line (read-only)",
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
      },
      {
        "name": "tickets",
        "aliases": [],
        "help": "Mint single-use HTTP and WebSocket tickets for a client that reaches the gateway over SSH",
        "args": [
          {
            "key": "json",
            "flags": [
              "--json"
            ],
            "action": "store_true"
          },
          {
            "key": "probe",
            "flags": [
              "--probe"
            ],
            "action": "store_true"
          },
          {
            "key": "serve",
            "flags": [
              "--serve"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "json": false,
          "probe": false,
          "serve": false
        },
        "dest": "",
        "groups": [
          {
            "required": true,
            "members": [
              1,
              2
            ]
          }
        ]
      },
      {
        "name": "start",
        "aliases": [],
        "help": "Start the installed systemd/launchd background service",
        "args": [
          {
            "key": "system",
            "flags": [
              "--system"
            ],
            "action": "store_true"
          },
          {
            "key": "all",
            "flags": [
              "--all"
            ],
            "action": "store_true"
          },
          {
            "key": "force",
            "flags": [
              "--force"
            ],
            "action": "store_true",
            "help": "Start a foreground gateway even when a systemd/launchd/s6 service already supervises this profile. Without --force, the command refuses because a second dispatcher escapes the service and can corrupt shared gateway state."
          },
          {
            "key": "platform",
            "flags": [
              "--platform"
            ],
            "hidden": true
          }
        ],
        "children": [],
        "defaults": {
          "system": false,
          "all": false,
          "force": false,
          "platform": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "stop",
        "aliases": [],
        "help": "Stop gateway service",
        "args": [
          {
            "key": "system",
            "flags": [
              "--system"
            ],
            "action": "store_true"
          },
          {
            "key": "all",
            "flags": [
              "--all"
            ],
            "action": "store_true"
          },
          {
            "key": "interrupt",
            "flags": [
              "-y",
              "--yes",
              "--interrupt"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "system": false,
          "all": false,
          "interrupt": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "relaunch-decision",
        "aliases": [],
        "help": "(internal) the Windows login item asks whether to launch the gateway",
        "args": [
          {
            "key": "script",
            "flags": [],
            "help": "the gateway launcher the login item chains"
          },
          {
            "key": "generation",
            "flags": [],
            "help": "g + the stop generation the login item started with"
          },
          {
            "key": "phase",
            "flags": [],
            "help": "logon, wait:<lowest generation read> or relaunch"
          }
        ],
        "children": [],
        "defaults": {
          "script": null,
          "generation": null,
          "phase": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "restart",
        "aliases": [],
        "help": "Restart gateway service",
        "args": [
          {
            "key": "system",
            "flags": [
              "--system"
            ],
            "action": "store_true"
          },
          {
            "key": "listener_only",
            "flags": [
              "--listener-only"
            ],
            "action": "store_true"
          },
          {
            "key": "all",
            "flags": [
              "--all"
            ],
            "action": "store_true"
          },
          {
            "key": "force",
            "flags": [
              "--force"
            ],
            "action": "store_true"
          },
          {
            "key": "interrupt",
            "flags": [
              "-y",
              "--yes",
              "--interrupt"
            ],
            "action": "store_true"
          },
          {
            "key": "when_idle",
            "flags": [
              "--when-idle"
            ],
            "action": "store_true"
          },
          {
            "key": "detach",
            "flags": [
              "--detach"
            ],
            "action": "store_true"
          },
          {
            "key": "platform",
            "flags": [
              "--platform"
            ],
            "hidden": true
          }
        ],
        "children": [],
        "defaults": {
          "system": false,
          "listener_only": false,
          "all": false,
          "force": false,
          "interrupt": false,
          "when_idle": false,
          "detach": false,
          "platform": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "status",
        "aliases": [],
        "help": "Show gateway status",
        "args": [
          {
            "key": "deep",
            "flags": [
              "--deep"
            ],
            "action": "store_true"
          },
          {
            "key": "full",
            "flags": [
              "-l",
              "--full"
            ],
            "action": "store_true"
          },
          {
            "key": "system",
            "flags": [
              "--system"
            ],
            "action": "store_true"
          },
          {
            "key": "platform",
            "flags": [
              "--platform"
            ],
            "hidden": true
          }
        ],
        "children": [],
        "defaults": {
          "deep": false,
          "full": false,
          "system": false,
          "platform": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "install",
        "aliases": [],
        "help": "Install gateway as a systemd/launchd background service",
        "args": [
          {
            "key": "force",
            "flags": [
              "--force"
            ],
            "action": "store_true"
          },
          {
            "key": "system",
            "flags": [
              "--system"
            ],
            "action": "store_true"
          },
          {
            "key": "run_as_user",
            "flags": [
              "--run-as-user"
            ],
            "help": "User account the Linux system service should run as"
          },
          {
            "key": "start_now",
            "flags": [
              "--start-now"
            ],
            "action": "store_true"
          },
          {
            "key": "start_now",
            "flags": [
              "--no-start-now"
            ],
            "action": "store_false",
            "help": "Do not start the gateway service after installing"
          },
          {
            "key": "start_on_login",
            "flags": [
              "--start-on-login"
            ],
            "action": "store_true"
          },
          {
            "key": "start_on_login",
            "flags": [
              "--no-start-on-login"
            ],
            "action": "store_false",
            "help": "Do not enable the service to start on login/boot"
          },
          {
            "key": "if_missing",
            "flags": [
              "--if-missing"
            ],
            "action": "store_true"
          },
          {
            "key": "force_unit_path",
            "flags": [
              "--force-unit-path"
            ],
            "action": "store_true"
          },
          {
            "key": "elevated_handoff",
            "flags": [
              "--elevated-handoff"
            ],
            "action": "store_true",
            "hidden": true
          },
          {
            "key": "decline",
            "flags": [
              "--decline"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "force": false,
          "system": false,
          "run_as_user": null,
          "start_now": null,
          "start_on_login": null,
          "if_missing": false,
          "force_unit_path": false,
          "elevated_handoff": false,
          "decline": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "uninstall",
        "aliases": [],
        "help": "Uninstall gateway service",
        "args": [
          {
            "key": "system",
            "flags": [
              "--system"
            ],
            "action": "store_true"
          },
          {
            "key": "decline",
            "flags": [
              "--decline"
            ],
            "action": "store_true"
          },
          {
            "key": "keep_running",
            "flags": [
              "--keep-running"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "system": false,
          "decline": false,
          "keep_running": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "list",
        "aliases": [],
        "help": "List all profiles and their gateway status",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      },
      {
        "name": "setup",
        "aliases": [],
        "help": "Configure messaging platforms",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      },
      {
        "name": "migrate-legacy",
        "aliases": [],
        "help": "Remove legacy amateras.service units from pre-rename installs",
        "args": [
          {
            "key": "dry_run",
            "flags": [
              "--dry-run"
            ],
            "action": "store_true"
          },
          {
            "key": "yes",
            "flags": [
              "-y",
              "--yes"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "dry_run": false,
          "yes": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "migrate",
        "aliases": [],
        "help": "Consolidate profile gateways or preview a backend migration",
        "args": [
          {
            "key": "multiplex",
            "flags": [
              "--multiplex"
            ],
            "action": "store_true",
            "hidden": true
          },
          {
            "key": "dry_run",
            "flags": [
              "--dry-run"
            ],
            "action": "store_true"
          },
          {
            "key": "yes",
            "flags": [
              "-y",
              "--yes"
            ],
            "action": "store_true"
          },
          {
            "key": "backends",
            "flags": [
              "--backends"
            ],
            "action": "store_true"
          },
          {
            "key": "json",
            "flags": [
              "--json"
            ],
            "action": "store_true",
            "hidden": true
          },
          {
            "key": "apply",
            "flags": [
              "--apply"
            ],
            "action": "store_true"
          },
          {
            "key": "restore",
            "flags": [
              "--restore"
            ],
            "action": "store_true"
          },
          {
            "key": "status",
            "flags": [
              "--status"
            ],
            "action": "store_true"
          },
          {
            "key": "force_interrupt",
            "flags": [
              "--force-interrupt"
            ],
            "action": "store_true",
            "hidden": true
          },
          {
            "key": "expect",
            "flags": [
              "--expect"
            ],
            "hidden": true
          },
          {
            "key": "detach",
            "flags": [
              "--detach"
            ],
            "action": "store_true",
            "hidden": true
          },
          {
            "key": "detached_run",
            "flags": [
              "--detached-run"
            ],
            "action": "store_true",
            "hidden": true
          },
          {
            "key": "detached_ack",
            "flags": [
              "--detached-ack"
            ],
            "hidden": true
          }
        ],
        "children": [],
        "defaults": {
          "multiplex": false,
          "dry_run": false,
          "yes": false,
          "backends": false,
          "json": false,
          "apply": false,
          "restore": false,
          "status": false,
          "force_interrupt": false,
          "expect": null,
          "detach": false,
          "detached_run": false,
          "detached_ack": null
        },
        "dest": "",
        "groups": []
      }
    ],
    "defaults": {},
    "dest": "gateway_command",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid gateway argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
