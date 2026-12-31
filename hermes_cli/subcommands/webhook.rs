//! webhook argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "webhook",
    "aliases": [],
    "help": "Manage dynamic webhook subscriptions",
    "args": [],
    "children": [
      {
        "name": "subscribe",
        "aliases": [
          "add"
        ],
        "help": "Create a webhook subscription",
        "args": [
          {
            "key": "name",
            "flags": [],
            "help": "Route name (used in URL: /webhooks/<name>)"
          },
          {
            "key": "prompt",
            "flags": [
              "--prompt"
            ],
            "help": "Prompt template with {dot.notation} payload refs"
          },
          {
            "key": "events",
            "flags": [
              "--events"
            ],
            "help": "Comma-separated event types to accept"
          },
          {
            "key": "description",
            "flags": [
              "--description"
            ],
            "help": "What this subscription does"
          },
          {
            "key": "skills",
            "flags": [
              "--skills"
            ],
            "help": "Comma-separated skill names to load"
          },
          {
            "key": "deliver",
            "flags": [
              "--deliver"
            ],
            "help": "Delivery target name: log, telegram, discord, slack, etc. Pass the chat ID with --deliver-chat-id."
          },
          {
            "key": "deliver_chat_id",
            "flags": [
              "--deliver-chat-id"
            ],
            "help": "Target chat ID for cross-platform delivery"
          },
          {
            "key": "secret",
            "flags": [
              "--secret"
            ],
            "help": "HMAC secret (auto-generated if omitted)"
          },
          {
            "key": "signature",
            "flags": [
              "--signature"
            ],
            "choices": [
              "generic",
              "github",
              "gitlab",
              "linear"
            ],
            "help": "Signature scheme this route accepts; every other header family is rejected. generic (default for new routes) = X-Webhook-Signature-V2 + X-Webhook-Timestamp or Standard Webhooks/Svix; github = X-Hub-Signature-256; gitlab = X-Gitlab-Token or a GitLab signing token; linear = Linear-Signature. Kept on update when omitted."
          },
          {
            "key": "route_profile",
            "flags": [
              "--route-profile"
            ],
            "help": "Bind the route to a multiplexed profile: only POSTs to /p/PROFILE/webhooks/<name> are accepted and the agent runs as that profile (default: default; kept on update). Changing an existing route's profile rotates its HMAC secret unless a different --secret is supplied. Distinct from the global -p/--profile, which picks the gateway whose subscriptions file is written."
          },
          {
            "key": "deliver_only",
            "flags": [
              "--deliver-only"
            ],
            "action": "store_true",
            "help": "Skip the agent — deliver the rendered prompt directly as the message. Zero LLM cost. Requires --deliver to be a real target (not 'log')."
          },
          {
            "key": "mirror_to_session",
            "flags": [
              "--mirror-to-session"
            ],
            "action": "store_true",
            "help": "Also write each delivered message into the target chat's session, so replying to it in that chat has context. Only for sources whose content you trust in your conversation."
          },
          {
            "key": "script",
            "flags": [
              "--script"
            ],
            "help": "Filter/transform script under ~/.amateras/scripts/. The route payload is passed as JSON on stdin; empty stdout, [SILENT], or a nonzero exit code ignores the webhook."
          },
          {
            "key": "cron_job",
            "flags": [
              "--cron-job"
            ],
            "help": "Fire an existing cron job (by ID or name) when this route receives an event, instead of starting a fresh agent run. The rendered --prompt template is passed to the job as transient per-run context; the job's own prompt, skills, and delivery settings apply. Mutually exclusive with --deliver-only."
          },
          {
            "key": "batch_window",
            "flags": [
              "--batch-window"
            ],
            "type": "float",
            "help": "With --cron-job: queue distinct events and fire the job ONCE for all of them after SECONDS without a new event (default off: every event fires the job)."
          },
          {
            "key": "batch_max",
            "flags": [
              "--batch-max"
            ],
            "type": "int",
            "help": "With --cron-job: start the queued run as soon as EVENTS events are waiting (default 20)."
          }
        ],
        "children": [],
        "defaults": {
          "name": null,
          "prompt": "",
          "events": "",
          "description": "",
          "skills": "",
          "deliver": "log",
          "deliver_chat_id": "",
          "secret": "",
          "signature": null,
          "route_profile": null,
          "deliver_only": false,
          "mirror_to_session": false,
          "script": "",
          "cron_job": "",
          "batch_window": null,
          "batch_max": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "list",
        "aliases": [
          "ls"
        ],
        "help": "List all dynamic subscriptions",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      },
      {
        "name": "remove",
        "aliases": [
          "rm"
        ],
        "help": "Remove a subscription",
        "args": [
          {
            "key": "name",
            "flags": [],
            "help": "Subscription name to remove"
          }
        ],
        "children": [],
        "defaults": {
          "name": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "test",
        "aliases": [],
        "help": "Send a test POST to a webhook route",
        "args": [
          {
            "key": "name",
            "flags": [],
            "help": "Subscription name to test"
          },
          {
            "key": "payload",
            "flags": [
              "--payload"
            ],
            "help": "JSON payload to send (default: test payload)"
          }
        ],
        "children": [],
        "defaults": {
          "name": null,
          "payload": ""
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "pending",
        "aliases": [],
        "help": "Show events queued for a batched cron route",
        "args": [
          {
            "key": "name",
            "flags": []
          }
        ],
        "children": [],
        "defaults": {
          "name": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "flush",
        "aliases": [],
        "help": "Run a batched cron route's queued events now",
        "args": [
          {
            "key": "name",
            "flags": []
          }
        ],
        "children": [],
        "defaults": {
          "name": null
        },
        "dest": "",
        "groups": []
      }
    ],
    "defaults": {},
    "dest": "webhook_action",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid webhook argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
