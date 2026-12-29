//! cron argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "cron",
    "aliases": [],
    "help": "Cron job management",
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
        "name": "list",
        "aliases": [],
        "help": "List scheduled jobs",
        "args": [
          {
            "key": "all",
            "flags": [
              "--all"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "all": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "create",
        "aliases": [
          "add"
        ],
        "help": "Create a scheduled job",
        "args": [
          {
            "key": "schedule",
            "flags": []
          },
          {
            "key": "prompt",
            "flags": [],
            "n": "?"
          },
          {
            "key": "name",
            "flags": [
              "--name"
            ]
          },
          {
            "key": "deliver",
            "flags": [
              "--deliver"
            ]
          },
          {
            "key": "failure_deliver",
            "flags": [
              "--failure-deliver"
            ]
          },
          {
            "key": "repeat",
            "flags": [
              "--repeat"
            ],
            "type": "int"
          },
          {
            "key": "catch_up",
            "flags": [
              "--catch-up"
            ],
            "type": "_catch_up_flag"
          },
          {
            "key": "wrap_response",
            "flags": [
              "--wrap-response"
            ],
            "action": "store_const",
            "const": true
          },
          {
            "key": "wrap_response",
            "flags": [
              "--no-wrap-response"
            ],
            "action": "store_const",
            "const": false
          },
          {
            "key": "skills",
            "flags": [
              "--skill"
            ],
            "action": "append"
          },
          {
            "key": "script",
            "flags": [
              "--script"
            ]
          },
          {
            "key": "no_agent",
            "flags": [
              "--no-agent"
            ],
            "action": "store_true"
          },
          {
            "key": "monitor_script",
            "flags": [
              "--monitor-script"
            ]
          },
          {
            "key": "monitor_url",
            "flags": [
              "--monitor-url"
            ]
          },
          {
            "key": "workdir",
            "flags": [
              "--workdir"
            ]
          },
          {
            "key": "model",
            "flags": [
              "--model"
            ]
          },
          {
            "key": "pinned",
            "flags": [
              "--pin"
            ],
            "action": "store_true"
          },
          {
            "key": "model_provider",
            "flags": [
              "--provider"
            ]
          },
          {
            "key": "reasoning_effort",
            "flags": [
              "--reasoning-effort"
            ]
          },
          {
            "key": "interpreter",
            "flags": [
              "--interpreter"
            ]
          },
          {
            "key": "timezone",
            "flags": [
              "--timezone"
            ]
          },
          {
            "key": "grace_minutes",
            "flags": [
              "--grace-minutes"
            ]
          },
          {
            "key": "jitter_seconds",
            "flags": [
              "--jitter-seconds"
            ]
          },
          {
            "key": "continuity",
            "flags": [
              "--continuity"
            ],
            "action": "store_const",
            "const": true
          },
          {
            "key": "paused",
            "flags": [
              "--paused"
            ],
            "action": "store_true"
          },
          {
            "key": "paused_reason",
            "flags": [
              "--paused-reason"
            ]
          }
        ],
        "children": [],
        "defaults": {
          "schedule": null,
          "prompt": null,
          "name": null,
          "deliver": null,
          "failure_deliver": null,
          "repeat": null,
          "catch_up": null,
          "wrap_response": null,
          "skills": null,
          "script": null,
          "no_agent": false,
          "monitor_script": null,
          "monitor_url": null,
          "workdir": null,
          "model": null,
          "pinned": null,
          "model_provider": null,
          "reasoning_effort": null,
          "interpreter": null,
          "timezone": null,
          "grace_minutes": null,
          "jitter_seconds": null,
          "continuity": null,
          "paused": false,
          "paused_reason": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "edit",
        "aliases": [],
        "help": "Edit an existing scheduled job",
        "args": [
          {
            "key": "job_id",
            "flags": []
          },
          {
            "key": "schedule",
            "flags": [
              "--schedule"
            ]
          },
          {
            "key": "prompt",
            "flags": [
              "--prompt"
            ]
          },
          {
            "key": "name",
            "flags": [
              "--name"
            ]
          },
          {
            "key": "deliver",
            "flags": [
              "--deliver"
            ]
          },
          {
            "key": "failure_deliver",
            "flags": [
              "--failure-deliver"
            ]
          },
          {
            "key": "repeat",
            "flags": [
              "--repeat"
            ],
            "type": "int"
          },
          {
            "key": "catch_up",
            "flags": [
              "--catch-up"
            ],
            "type": "_catch_up_flag"
          },
          {
            "key": "wrap_response",
            "flags": [
              "--wrap-response"
            ],
            "action": "store_const",
            "const": true
          },
          {
            "key": "wrap_response",
            "flags": [
              "--no-wrap-response"
            ],
            "action": "store_const",
            "const": false
          },
          {
            "key": "wrap_response",
            "flags": [
              "--inherit-wrap-response"
            ],
            "action": "store_const",
            "const": "inherit"
          },
          {
            "key": "skills",
            "flags": [
              "--skill"
            ],
            "action": "append"
          },
          {
            "key": "add_skills",
            "flags": [
              "--add-skill"
            ],
            "action": "append"
          },
          {
            "key": "remove_skills",
            "flags": [
              "--remove-skill"
            ],
            "action": "append"
          },
          {
            "key": "clear_skills",
            "flags": [
              "--clear-skills"
            ],
            "action": "store_true"
          },
          {
            "key": "script",
            "flags": [
              "--script"
            ]
          },
          {
            "key": "no_agent",
            "flags": [
              "--no-agent"
            ],
            "action": "store_const",
            "const": true
          },
          {
            "key": "no_agent",
            "flags": [
              "--agent"
            ],
            "action": "store_const",
            "const": false
          },
          {
            "key": "continuity",
            "flags": [
              "--continuity"
            ],
            "action": "store_const",
            "const": true
          },
          {
            "key": "continuity",
            "flags": [
              "--no-continuity"
            ],
            "action": "store_const",
            "const": false
          },
          {
            "key": "monitor_script",
            "flags": [
              "--monitor-script"
            ]
          },
          {
            "key": "monitor_url",
            "flags": [
              "--monitor-url"
            ]
          },
          {
            "key": "workdir",
            "flags": [
              "--workdir"
            ]
          },
          {
            "key": "model",
            "flags": [
              "--model"
            ]
          },
          {
            "key": "pinned",
            "flags": [
              "--pin"
            ],
            "action": "store_true"
          },
          {
            "key": "pinned",
            "flags": [
              "--unpin"
            ],
            "action": "store_false"
          },
          {
            "key": "model_provider",
            "flags": [
              "--provider"
            ]
          },
          {
            "key": "reasoning_effort",
            "flags": [
              "--reasoning-effort"
            ]
          },
          {
            "key": "interpreter",
            "flags": [
              "--interpreter"
            ]
          },
          {
            "key": "timezone",
            "flags": [
              "--timezone"
            ]
          },
          {
            "key": "grace_minutes",
            "flags": [
              "--grace-minutes"
            ]
          },
          {
            "key": "jitter_seconds",
            "flags": [
              "--jitter-seconds"
            ]
          }
        ],
        "children": [],
        "defaults": {
          "job_id": null,
          "schedule": null,
          "prompt": null,
          "name": null,
          "deliver": null,
          "failure_deliver": null,
          "repeat": null,
          "catch_up": null,
          "wrap_response": null,
          "skills": null,
          "add_skills": null,
          "remove_skills": null,
          "clear_skills": false,
          "script": null,
          "no_agent": null,
          "continuity": null,
          "monitor_script": null,
          "monitor_url": null,
          "workdir": null,
          "model": null,
          "pinned": null,
          "model_provider": null,
          "reasoning_effort": null,
          "interpreter": null,
          "timezone": null,
          "grace_minutes": null,
          "jitter_seconds": null
        },
        "dest": "",
        "groups": [
          {
            "required": false,
            "members": [
              24,
              25
            ]
          }
        ]
      },
      {
        "name": "pause",
        "aliases": [],
        "help": "Pause a scheduled job",
        "args": [
          {
            "key": "job_id",
            "flags": []
          }
        ],
        "children": [],
        "defaults": {
          "job_id": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "resume",
        "aliases": [],
        "help": "Resume a paused job",
        "args": [
          {
            "key": "job_id",
            "flags": []
          },
          {
            "key": "run_at",
            "flags": [
              "--at"
            ]
          },
          {
            "key": "run_now",
            "flags": [
              "--run-now"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "job_id": null,
          "run_at": null,
          "run_now": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "run",
        "aliases": [],
        "help": "Request a real run now, including delivery",
        "args": [
          {
            "key": "job_id",
            "flags": []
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
          "job_id": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "cancel",
        "aliases": [],
        "help": "Stop a job's live run (its schedule is untouched)",
        "args": [
          {
            "key": "job_id",
            "flags": []
          },
          {
            "key": "reason",
            "flags": [
              "--reason"
            ]
          }
        ],
        "children": [],
        "defaults": {
          "job_id": null,
          "reason": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "remove",
        "aliases": [
          "rm",
          "delete"
        ],
        "help": "Remove a scheduled job",
        "args": [
          {
            "key": "job_id",
            "flags": []
          }
        ],
        "children": [],
        "defaults": {
          "job_id": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "status",
        "aliases": [],
        "help": "Check if cron scheduler is running",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      },
      {
        "name": "runs",
        "aliases": [
          "history"
        ],
        "help": "Show durable execution attempts",
        "args": [
          {
            "key": "job_id",
            "flags": [],
            "n": "?"
          },
          {
            "key": "limit",
            "flags": [
              "--limit"
            ],
            "type": "int"
          }
        ],
        "children": [],
        "defaults": {
          "job_id": null,
          "limit": 20
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "incidents",
        "aliases": [],
        "help": "List or acknowledge durable cron failure incidents",
        "args": [
          {
            "key": "state",
            "flags": [
              "--state"
            ],
            "choices": [
              "detected",
              "alerted",
              "resolved",
              "closed"
            ]
          },
          {
            "key": "incident_action",
            "flags": [],
            "n": "?",
            "choices": [
              "list",
              "ack"
            ]
          },
          {
            "key": "incident_id",
            "flags": [],
            "n": "?"
          }
        ],
        "children": [],
        "defaults": {
          "state": null,
          "incident_action": "list",
          "incident_id": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "notepad",
        "aliases": [],
        "help": "Read/write a job's durable notepad (persistent KV across runs)",
        "args": [
          {
            "key": "job_id",
            "flags": []
          },
          {
            "key": "notepad_action",
            "flags": [],
            "n": "?",
            "choices": [
              "get",
              "set",
              "delete",
              "list"
            ]
          },
          {
            "key": "key",
            "flags": [],
            "n": "?"
          },
          {
            "key": "value",
            "flags": [],
            "n": "?"
          }
        ],
        "children": [],
        "defaults": {
          "job_id": null,
          "notepad_action": "list",
          "key": null,
          "value": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "doctor",
        "aliases": [],
        "help": "Check scheduled jobs for common health issues",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      },
      {
        "name": "tick",
        "aliases": [],
        "help": "Run due jobs once and exit",
        "args": [
          {
            "key": "accept_hooks",
            "flags": [
              "--accept-hooks"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      }
    ],
    "defaults": {},
    "dest": "cron_command",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        serde_json::from_str(SPEC).expect("invalid cron argument schema")
    })
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
