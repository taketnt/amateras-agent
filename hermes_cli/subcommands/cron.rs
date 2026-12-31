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
            "flags": [],
            "help": "Schedule like '30m', 'every 2h', or '0 9 * * *'"
          },
          {
            "key": "prompt",
            "flags": [],
            "n": "?",
            "help": "Optional self-contained prompt or task instruction"
          },
          {
            "key": "name",
            "flags": [
              "--name"
            ],
            "help": "Optional human-friendly job name"
          },
          {
            "key": "deliver",
            "flags": [
              "--deliver"
            ],
            "help": "Delivery target: origin, local, telegram, discord, signal, platform:chat_id, or bot-chat[:profile] (inject output into a local profile's canonical Bot Chat as a message the bot responds to), or room:<room_id>[@profile] (post into a Group Chat; wakes only the Bots it @mentions)"
          },
          {
            "key": "failure_deliver",
            "flags": [
              "--failure-deliver"
            ],
            "help": "Override target for FAILURE notices only (same grammar as --deliver). 'local' suppresses failure notices entirely; run state stays visible in `amateras cron list`. Omit = failures follow --deliver."
          },
          {
            "key": "repeat",
            "flags": [
              "--repeat"
            ],
            "type": "int",
            "help": "Optional repeat count"
          },
          {
            "key": "catch_up",
            "flags": [
              "--catch-up"
            ],
            "type": "_catch_up_flag",
            "help": "Runs missed while the machine was off: 'on' runs once on return, 'off' skips them (each is booked as a 'missed' row in `amateras cron runs`). Default: cron.catch_up_missed for recurring jobs; one-shots skip."
          },
          {
            "key": "wrap_response",
            "flags": [
              "--wrap-response"
            ],
            "action": "store_const",
            "const": true,
            "help": "Wrap this job's output in the cron header/footer ('Cronjob Response: ...' / 'To stop or manage this job...'), overriding the global cron.wrap_response."
          },
          {
            "key": "wrap_response",
            "flags": [
              "--no-wrap-response"
            ],
            "action": "store_const",
            "const": false,
            "help": "Deliver this job's output raw, without the cron header/footer."
          },
          {
            "key": "skills",
            "flags": [
              "--skill"
            ],
            "action": "append",
            "help": "Attach a skill. Repeat to add multiple skills."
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
            ],
            "help": "Monitor mode: path to a cheap source script under ~/.amateras/scripts/ that runs each tick BEFORE the agent. Unchanged output (exact-bytes hash) suppresses the agent run entirely; changed output injects a MONITOR CHANGE DETECTED diff into the prompt. Script output must be stable (no timestamps). Mutually exclusive with --monitor-url; incompatible with --no-agent."
          },
          {
            "key": "monitor_url",
            "flags": [
              "--monitor-url"
            ],
            "help": "Monitor mode: http(s) URL fetched with a bounded GET each tick instead of a script. Same hash-suppression semantics as --monitor-script."
          },
          {
            "key": "workdir",
            "flags": [
              "--workdir"
            ],
            "help": "Absolute path for the job to run from. Injects AGENTS.md / CLAUDE.md / .cursorrules from that directory and uses it as the cwd for terminal/file/code_exec tools. Omit to preserve old behaviour (no project context files)."
          },
          {
            "key": "model",
            "flags": [
              "--model"
            ],
            "help": "Pin this job to a specific inference model (user-owned; the agent's cronjob tool cannot set this). Omit to follow cron.model, then the main agent model (`amateras model`), at fire time."
          },
          {
            "key": "pinned",
            "flags": [
              "--pin"
            ],
            "action": "store_true",
            "help": "Lock the CURRENT main agent model (and its provider) onto this job so later `amateras model` changes never touch it. Ignored when --model is given."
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
            ],
            "help": "Pin this job's reasoning (thinking) effort: none, minimal, low, medium, high, xhigh, max, or ultra. Overrides agent.reasoning_effort and agent.reasoning_overrides for this job; unsupported levels are clamped by the provider at request time. Omit to follow config."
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
            ],
            "help": "IANA zone for this job's schedule (e.g. Asia/Hong_Kong), so the cron expression is read as THAT zone's wall clock whatever the profile's timezone is. Omit to inherit the profile timezone."
          },
          {
            "key": "grace_minutes",
            "flags": [
              "--grace-minutes"
            ],
            "help": "Catch-up window override in minutes (0-1440) for a cron schedule. Default: half the period, clamped to 2-120 minutes. 0 = never catch up (a missed occurrence is skipped, not run late)."
          },
          {
            "key": "jitter_seconds",
            "flags": [
              "--jitter-seconds"
            ],
            "help": "Start each cron slot a fixed 0..N seconds late (max 3600), so jobs sharing a schedule don't all fire at once. Never early; one-shots and manual runs are exact."
          },
          {
            "key": "continuity",
            "flags": [
              "--continuity"
            ],
            "action": "store_const",
            "const": true,
            "help": "Each run wakes up with the job's own previous output injected into its prompt, so it can dedupe against what was already reported and continue where the last run left off (scouts, monitors, incremental digests). First run is unchanged."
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
            ],
            "help": "Auditable reason; requires --paused."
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
            "flags": [],
            "help": "Job ID to edit"
          },
          {
            "key": "schedule",
            "flags": [
              "--schedule"
            ],
            "help": "New schedule"
          },
          {
            "key": "prompt",
            "flags": [
              "--prompt"
            ],
            "help": "New prompt/task instruction"
          },
          {
            "key": "name",
            "flags": [
              "--name"
            ],
            "help": "New job name"
          },
          {
            "key": "deliver",
            "flags": [
              "--deliver"
            ],
            "help": "New delivery target"
          },
          {
            "key": "failure_deliver",
            "flags": [
              "--failure-deliver"
            ],
            "help": "Override target for failure notices (same grammar as --deliver; 'local' suppresses; '' clears the override)"
          },
          {
            "key": "repeat",
            "flags": [
              "--repeat"
            ],
            "type": "int",
            "help": "New repeat count"
          },
          {
            "key": "catch_up",
            "flags": [
              "--catch-up"
            ],
            "type": "_catch_up_flag",
            "help": "Runs missed while the machine was off: 'on' runs once on return, 'off' skips them (each is booked as a 'missed' row in `amateras cron runs`). Default: cron.catch_up_missed for recurring jobs; one-shots skip."
          },
          {
            "key": "wrap_response",
            "flags": [
              "--wrap-response"
            ],
            "action": "store_const",
            "const": true,
            "help": "Wrap this job's output in the cron header/footer ('Cronjob Response: ...' / 'To stop or manage this job...'), overriding the global cron.wrap_response."
          },
          {
            "key": "wrap_response",
            "flags": [
              "--no-wrap-response"
            ],
            "action": "store_const",
            "const": false,
            "help": "Deliver this job's output raw, without the cron header/footer."
          },
          {
            "key": "wrap_response",
            "flags": [
              "--inherit-wrap-response"
            ],
            "action": "store_const",
            "const": "inherit",
            "help": "Remove this job's override so it follows the global cron.wrap_response again."
          },
          {
            "key": "skills",
            "flags": [
              "--skill"
            ],
            "action": "append",
            "help": "Replace the job's skills with this set. Repeat to attach multiple skills."
          },
          {
            "key": "add_skills",
            "flags": [
              "--add-skill"
            ],
            "action": "append",
            "help": "Append a skill without replacing the existing list. Repeatable."
          },
          {
            "key": "remove_skills",
            "flags": [
              "--remove-skill"
            ],
            "action": "append",
            "help": "Remove a specific attached skill. Repeatable."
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
            ],
            "help": "Path to a script under ~/.amateras/scripts/. Pass empty string to clear. With --no-agent the script IS the job; otherwise its stdout is injected into the agent's prompt each run."
          },
          {
            "key": "no_agent",
            "flags": [
              "--no-agent"
            ],
            "action": "store_const",
            "const": true,
            "help": "Enable no-agent mode on this job (requires --script or an existing script on the job)."
          },
          {
            "key": "no_agent",
            "flags": [
              "--agent"
            ],
            "action": "store_const",
            "const": false,
            "help": "Disable no-agent mode on this job (reverts to LLM-driven execution)."
          },
          {
            "key": "continuity",
            "flags": [
              "--continuity"
            ],
            "action": "store_const",
            "const": true,
            "help": "Turn on run-to-run continuity: each run sees the job's own previous output (dedupe, continue where it left off)."
          },
          {
            "key": "continuity",
            "flags": [
              "--no-continuity"
            ],
            "action": "store_const",
            "const": false,
            "help": "Turn off run-to-run continuity (other context_from job refs are preserved)."
          },
          {
            "key": "monitor_script",
            "flags": [
              "--monitor-script"
            ],
            "help": "Set/replace the monitor source script (see `amateras cron create --monitor-script`). Pass empty string to clear."
          },
          {
            "key": "monitor_url",
            "flags": [
              "--monitor-url"
            ],
            "help": "Set/replace the monitor source URL. Pass empty string to clear."
          },
          {
            "key": "workdir",
            "flags": [
              "--workdir"
            ],
            "help": "Absolute path for the job to run from (injects AGENTS.md etc. and sets terminal cwd). Pass empty string to clear."
          },
          {
            "key": "model",
            "flags": [
              "--model"
            ],
            "help": "Pin this job to a specific inference model (user-owned; the agent's cronjob tool cannot set this). Pass empty string to clear the pin and follow cron.model, then the main agent model."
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
            "action": "store_false",
            "help": "Release the job's model pin so it follows the main agent model again."
          },
          {
            "key": "model_provider",
            "flags": [
              "--provider"
            ],
            "help": "Inference provider paired with --model. Pass empty string to clear."
          },
          {
            "key": "reasoning_effort",
            "flags": [
              "--reasoning-effort"
            ],
            "help": "Pin this job's reasoning (thinking) effort: none, minimal, low, medium, high, xhigh, max, or ultra. Pass empty string to clear the pin and follow config resolution."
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
            ],
            "help": "IANA zone for this job's schedule. Pass empty string to clear the pin (back to the profile timezone); next_run_at is recomputed in the new zone."
          },
          {
            "key": "grace_minutes",
            "flags": [
              "--grace-minutes"
            ],
            "help": "Catch-up window override in minutes (0-1440). 0 = never catch up. Pass empty string to restore the computed window."
          },
          {
            "key": "jitter_seconds",
            "flags": [
              "--jitter-seconds"
            ],
            "help": "Fixed late start of 0..N seconds (max 3600) for each cron slot. 0 clears."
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
            "flags": [],
            "help": "Job ID to pause"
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
            "flags": [],
            "help": "Job ID to resume"
          },
          {
            "key": "run_at",
            "flags": [
              "--at"
            ],
            "help": "Re-arm at an ISO-8601 time"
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
            "flags": [],
            "help": "Job ID to trigger"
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
            "flags": [],
            "help": "Job ID whose in-flight run to stop"
          },
          {
            "key": "reason",
            "flags": [
              "--reason"
            ],
            "help": "Optional note recorded with the cancelled run"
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
            "flags": [],
            "help": "Job ID to remove"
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
            "n": "?",
            "help": "Optional job ID filter"
          },
          {
            "key": "limit",
            "flags": [
              "--limit"
            ],
            "type": "int",
            "help": "Rows to show (1-500)"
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
            ],
            "help": "Filter incidents by lifecycle state"
          },
          {
            "key": "incident_action",
            "flags": [],
            "n": "?",
            "choices": [
              "list",
              "ack"
            ],
            "help": "Action (default: list)"
          },
          {
            "key": "incident_id",
            "flags": [],
            "n": "?",
            "help": "Incident ID to acknowledge (ack)"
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
            "flags": [],
            "help": "Job ID the notepad belongs to"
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
            ],
            "help": "Action (default: list)"
          },
          {
            "key": "key",
            "flags": [],
            "n": "?",
            "help": "Notepad key (get/set/delete)"
          },
          {
            "key": "value",
            "flags": [],
            "n": "?",
            "help": "Value to store (set)"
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
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid cron argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
