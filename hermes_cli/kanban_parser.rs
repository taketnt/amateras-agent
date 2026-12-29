//! Command definitions shared by the CLI and slash-command adapter.
use super::kanban_constants::*;
use serde_json::{json, Value};
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    Int,
    Float,
    Days,
    Bool,
    Append,
}
struct Arg {
    key: &'static str,
    flags: &'static [&'static str],
    kind: Kind,
    arity: char,
    required: bool,
    default: &'static str,
    choices: &'static [&'static str],
}
pub struct Command {
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    args: &'static [Arg],
}
macro_rules! arg {
    ($key:literal,$flags:expr,$kind:ident,$arity:literal,$required:literal,$default:literal,$choices:expr) => {
        Arg {
            key: $key,
            flags: &$flags,
            kind: Kind::$kind,
            arity: $arity,
            required: $required,
            default: $default,
            choices: $choices,
        }
    };
}
pub static COMMANDS: &[Command] = &[
    Command {
        name: "boards list",
        aliases: &["ls"],
        args: &[
            arg!("json", ["--json"], Bool, '1', false, "false", &[]),
            arg!("all", ["--all"], Bool, '1', false, "false", &[]),
        ],
    },
    Command {
        name: "boards create",
        aliases: &["new"],
        args: &[
            arg!("slug", [], Text, '1', false, "null", &[]),
            arg!("name", ["--name"], Text, '1', false, "null", &[]),
            arg!(
                "description",
                ["--description"],
                Text,
                '1',
                false,
                "null",
                &[]
            ),
            arg!("icon", ["--icon"], Text, '1', false, "null", &[]),
            arg!("color", ["--color"], Text, '1', false, "null", &[]),
            arg!("switch", ["--switch"], Bool, '1', false, "false", &[]),
            arg!(
                "default_workdir",
                ["--default-workdir"],
                Text,
                '1',
                false,
                "null",
                &[]
            ),
        ],
    },
    Command {
        name: "boards rm",
        aliases: &["remove", "delete"],
        args: &[
            arg!("slug", [], Text, '1', false, "null", &[]),
            arg!("delete", ["--delete"], Bool, '1', false, "false", &[]),
        ],
    },
    Command {
        name: "boards switch",
        aliases: &["use"],
        args: &[arg!("slug", [], Text, '1', false, "null", &[])],
    },
    Command {
        name: "boards show",
        aliases: &["current"],
        args: &[],
    },
    Command {
        name: "boards rename",
        aliases: &[],
        args: &[
            arg!("slug", [], Text, '1', false, "null", &[]),
            arg!("name", [], Text, '1', false, "null", &[]),
        ],
    },
    Command {
        name: "boards set-default-workdir",
        aliases: &[],
        args: &[
            arg!("slug", [], Text, '1', false, "null", &[]),
            arg!("path", [], Text, '?', false, "null", &[]),
        ],
    },
    Command {
        name: "boards export",
        aliases: &[],
        args: &[
            arg!("slug", [], Text, '?', false, "null", &[]),
            arg!("output", ["-o", "--output"], Text, '1', false, "null", &[]),
            arg!(
                "no_attachments",
                ["--no-attachments"],
                Bool,
                '1',
                false,
                "false",
                &[]
            ),
            arg!(
                "include_logs",
                ["--include-logs"],
                Bool,
                '1',
                false,
                "false",
                &[]
            ),
            arg!("json", ["--json"], Bool, '1', false, "false", &[]),
        ],
    },
    Command {
        name: "boards import",
        aliases: &[],
        args: &[
            arg!("archive", [], Text, '1', false, "null", &[]),
            arg!("as_slug", ["--as"], Text, '1', false, "null", &[]),
            arg!("switch", ["--switch"], Bool, '1', false, "false", &[]),
            arg!("json", ["--json"], Bool, '1', false, "false", &[]),
        ],
    },
    Command {
        name: "init",
        aliases: &[],
        args: &[],
    },
    Command {
        name: "boards",
        aliases: &[],
        args: &[],
    },
    Command {
        name: "create",
        aliases: &[],
        args: &[
            arg!("title", [], Text, '1', false, "null", &[]),
            arg!("body", ["--body"], Text, '1', false, "null", &[]),
            arg!("body_file", ["--body-file"], Text, '1', false, "null", &[]),
            arg!("assignee", ["--assignee"], Text, '1', false, "null", &[]),
            arg!("parent", ["--parent"], Append, '1', false, "[]", &[]),
            arg!("workspace", ["--workspace"], Text, '1', false, "null", &[]),
            arg!("branch", ["--branch"], Text, '1', false, "null", &[]),
            arg!("project", ["--project"], Text, '1', false, "null", &[]),
            arg!("tenant", ["--tenant"], Text, '1', false, "null", &[]),
            arg!("priority", ["--priority"], Int, '1', false, "0", &[]),
            arg!("triage", ["--triage"], Bool, '1', false, "false", &[]),
            arg!(
                "idempotency_key",
                ["--idempotency-key"],
                Text,
                '1',
                false,
                "null",
                &[]
            ),
            arg!(
                "max_runtime",
                ["--max-runtime"],
                Text,
                '1',
                false,
                "null",
                &[]
            ),
            arg!(
                "created_by",
                ["--created-by"],
                Text,
                '1',
                false,
                "\"user\"",
                &[]
            ),
            arg!("skills", ["--skill"], Append, '1', false, "[]", &[]),
            arg!(
                "max_retries",
                ["--max-retries"],
                Int,
                '1',
                false,
                "null",
                &[]
            ),
            arg!("model_override", ["--model"], Text, '1', false, "null", &[]),
            arg!(
                "provider_override",
                ["--provider"],
                Text,
                '1',
                false,
                "null",
                &[]
            ),
            arg!(
                "completion_contract",
                ["--completion-contract"],
                Text,
                '1',
                false,
                "null",
                &[]
            ),
            arg!("goal_mode", ["--goal"], Bool, '1', false, "false", &[]),
            arg!(
                "goal_max_turns",
                ["--goal-max-turns"],
                Int,
                '1',
                false,
                "null",
                &[]
            ),
            arg!(
                "initial_status",
                ["--initial-status"],
                Text,
                '1',
                false,
                "\"running\"",
                VALID_INITIAL_STATUSES
            ),
            arg!("json", ["--json"], Bool, '1', false, "false", &[]),
        ],
    },
    Command {
        name: "swarm",
        aliases: &[],
        args: &[
            arg!("goal", [], Text, '1', false, "null", &[]),
            arg!("worker", ["--worker"], Append, '1', false, "[]", &[]),
            arg!("verifier", ["--verifier"], Text, '1', true, "null", &[]),
            arg!(
                "synthesizer",
                ["--synthesizer"],
                Text,
                '1',
                true,
                "null",
                &[]
            ),
            arg!("tenant", ["--tenant"], Text, '1', false, "null", &[]),
            arg!("priority", ["--priority"], Int, '1', false, "0", &[]),
            arg!(
                "created_by",
                ["--created-by"],
                Text,
                '1',
                false,
                "null",
                &[]
            ),
            arg!(
                "idempotency_key",
                ["--idempotency-key"],
                Text,
                '1',
                false,
                "null",
                &[]
            ),
            arg!("json", ["--json"], Bool, '1', false, "false", &[]),
        ],
    },
    Command {
        name: "list",
        aliases: &["ls"],
        args: &[
            arg!("mine", ["--mine"], Bool, '1', false, "false", &[]),
            arg!("assignee", ["--assignee"], Text, '1', false, "null", &[]),
            arg!(
                "status",
                ["--status"],
                Text,
                '1',
                false,
                "null",
                VALID_STATUSES
            ),
            arg!("tenant", ["--tenant"], Text, '1', false, "null", &[]),
            arg!("session", ["--session"], Text, '1', false, "null", &[]),
            arg!("archived", ["--archived"], Bool, '1', false, "false", &[]),
            arg!("json", ["--json"], Bool, '1', false, "false", &[]),
            arg!("sort", ["--sort"], Text, '1', false, "null", &[]),
            arg!(
                "workflow_template_id",
                ["--workflow-template-id"],
                Text,
                '1',
                false,
                "null",
                &[]
            ),
            arg!(
                "current_step_key",
                ["--step-key"],
                Text,
                '1',
                false,
                "null",
                &[]
            ),
        ],
    },
    Command {
        name: "show",
        aliases: &[],
        args: &[
            arg!("task_id", [], Text, '1', false, "null", &[]),
            arg!("json", ["--json"], Bool, '1', false, "false", &[]),
            arg!(
                "state_type",
                ["--state-type"],
                Text,
                '1',
                false,
                "null",
                &["status", "outcome"]
            ),
            arg!(
                "state_name",
                ["--state-name"],
                Text,
                '1',
                false,
                "null",
                &[]
            ),
        ],
    },
    Command {
        name: "assign",
        aliases: &[],
        args: &[
            arg!("task_id", [], Text, '1', false, "null", &[]),
            arg!("profile", [], Text, '1', false, "null", &[]),
        ],
    },
    Command {
        name: "set-model",
        aliases: &[],
        args: &[
            arg!("task_id", [], Text, '1', false, "null", &[]),
            arg!("model", [], Text, '?', false, "null", &[]),
            arg!("provider", ["--provider"], Text, '1', false, "null", &[]),
        ],
    },
    Command {
        name: "reclaim",
        aliases: &[],
        args: &[
            arg!("task_id", [], Text, '1', false, "null", &[]),
            arg!("reason", ["--reason"], Text, '1', false, "null", &[]),
        ],
    },
    Command {
        name: "reassign",
        aliases: &[],
        args: &[
            arg!("task_id", [], Text, '1', false, "null", &[]),
            arg!("profile", [], Text, '1', false, "null", &[]),
            arg!("reclaim", ["--reclaim"], Bool, '1', false, "false", &[]),
            arg!("reason", ["--reason"], Text, '1', false, "null", &[]),
        ],
    },
    Command {
        name: "diagnostics",
        aliases: &["diag"],
        args: &[
            arg!(
                "severity",
                ["--severity"],
                Text,
                '1',
                false,
                "null",
                &["warning", "error", "critical"]
            ),
            arg!("task", ["--task"], Text, '1', false, "null", &[]),
            arg!("json", ["--json"], Bool, '1', false, "false", &[]),
        ],
    },
    Command {
        name: "link",
        aliases: &[],
        args: &[
            arg!("parent_id", [], Text, '1', false, "null", &[]),
            arg!("child_id", [], Text, '1', false, "null", &[]),
        ],
    },
    Command {
        name: "unlink",
        aliases: &[],
        args: &[
            arg!("parent_id", [], Text, '1', false, "null", &[]),
            arg!("child_id", [], Text, '1', false, "null", &[]),
        ],
    },
    Command {
        name: "claim",
        aliases: &[],
        args: &[
            arg!("task_id", [], Text, '1', false, "null", &[]),
            arg!("ttl", ["--ttl"], Int, '1', false, "900", &[]),
        ],
    },
    Command {
        name: "comment",
        aliases: &[],
        args: &[
            arg!("task_id", [], Text, '1', false, "null", &[]),
            arg!("text", [], Text, '+', false, "null", &[]),
            arg!("author", ["--author"], Text, '1', false, "null", &[]),
            arg!("max_len", ["--max-len"], Int, '1', false, "null", &[]),
        ],
    },
    Command {
        name: "attach",
        aliases: &[],
        args: &[
            arg!("task_id", [], Text, '1', false, "null", &[]),
            arg!("path", [], Text, '1', false, "null", &[]),
            arg!(
                "content_type",
                ["--content-type"],
                Text,
                '1',
                false,
                "null",
                &[]
            ),
            arg!("name", ["--name"], Text, '1', false, "null", &[]),
            arg!("author", ["--author"], Text, '1', false, "null", &[]),
        ],
    },
    Command {
        name: "attachments",
        aliases: &[],
        args: &[
            arg!("task_id", [], Text, '1', false, "null", &[]),
            arg!("json", ["--json"], Bool, '1', false, "false", &[]),
        ],
    },
    Command {
        name: "attach-rm",
        aliases: &[],
        args: &[arg!("attachment_id", [], Int, '1', false, "null", &[])],
    },
    Command {
        name: "complete",
        aliases: &[],
        args: &[
            arg!("task_ids", [], Text, '+', false, "null", &[]),
            arg!("result", ["--result"], Text, '1', false, "null", &[]),
            arg!("summary", ["--summary"], Text, '1', false, "null", &[]),
            arg!("metadata", ["--metadata"], Text, '1', false, "null", &[]),
            arg!("force", ["--force"], Bool, '1', false, "false", &[]),
        ],
    },
    Command {
        name: "edit",
        aliases: &[],
        args: &[
            arg!("task_id", [], Text, '1', false, "null", &[]),
            arg!("title", ["--title"], Text, '1', false, "null", &[]),
            arg!("body", ["--body"], Text, '1', false, "null", &[]),
            arg!("priority", ["--priority"], Int, '1', false, "null", &[]),
            arg!("result", ["--result"], Text, '1', false, "null", &[]),
            arg!("summary", ["--summary"], Text, '1', false, "null", &[]),
            arg!("metadata", ["--metadata"], Text, '1', false, "null", &[]),
        ],
    },
    Command {
        name: "block",
        aliases: &[],
        args: &[
            arg!("task_id", [], Text, '1', false, "null", &[]),
            arg!("reason", [], Text, '*', false, "[]", &[]),
            arg!("ids", ["--ids"], Text, '+', false, "null", &[]),
            arg!(
                "kind",
                ["--kind"],
                Text,
                '1',
                false,
                "null",
                VALID_BLOCK_KINDS
            ),
        ],
    },
    Command {
        name: "schedule",
        aliases: &[],
        args: &[
            arg!("task_id", [], Text, '1', false, "null", &[]),
            arg!("reason", [], Text, '*', false, "[]", &[]),
            arg!("until", ["--until"], Text, '1', false, "null", &[]),
            arg!("ids", ["--ids"], Text, '+', false, "null", &[]),
        ],
    },
    Command {
        name: "unblock",
        aliases: &[],
        args: &[
            arg!("reason", ["--reason"], Text, '1', false, "null", &[]),
            arg!("task_ids", [], Text, '+', false, "null", &[]),
        ],
    },
    Command {
        name: "request-review",
        aliases: &[],
        args: &[
            arg!("task_id", [], Text, '1', false, "null", &[]),
            arg!("summary", ["--summary"], Text, '1', false, "null", &[]),
            arg!("reviewer", ["--reviewer"], Text, '1', false, "null", &[]),
            arg!("metadata", ["--metadata"], Text, '1', false, "null", &[]),
            arg!("force", ["--force"], Bool, '1', false, "false", &[]),
        ],
    },
    Command {
        name: "request-changes",
        aliases: &[],
        args: &[
            arg!("task_id", [], Text, '1', false, "null", &[]),
            arg!("reason", [], Text, '+', false, "null", &[]),
        ],
    },
    Command {
        name: "reopen-review",
        aliases: &[],
        args: &[
            arg!("task_ids", [], Text, '+', false, "null", &[]),
            arg!("reason", ["--reason"], Text, '1', false, "null", &[]),
        ],
    },
    Command {
        name: "promote",
        aliases: &[],
        args: &[
            arg!("task_id", [], Text, '1', false, "null", &[]),
            arg!("reason", [], Text, '*', false, "[]", &[]),
            arg!("ids", ["--ids"], Text, '+', false, "null", &[]),
            arg!("dry_run", ["--dry-run"], Bool, '1', false, "false", &[]),
            arg!("json", ["--json"], Bool, '1', false, "false", &[]),
        ],
    },
    Command {
        name: "archive",
        aliases: &[],
        args: &[
            arg!("task_ids", [], Text, '*', false, "[]", &[]),
            arg!("purge_ids", ["--rm"], Text, '+', false, "null", &[]),
        ],
    },
    Command {
        name: "tail",
        aliases: &[],
        args: &[
            arg!("task_id", [], Text, '1', false, "null", &[]),
            arg!("interval", ["--interval"], Float, '1', false, "1", &[]),
        ],
    },
    Command {
        name: "dispatch",
        aliases: &[],
        args: &[
            arg!("dry_run", ["--dry-run"], Bool, '1', false, "false", &[]),
            arg!("max", ["--max"], Int, '1', false, "null", &[]),
            arg!(
                "failure_limit",
                ["--failure-limit"],
                Int,
                '1',
                false,
                "2",
                &[]
            ),
            arg!("json", ["--json"], Bool, '1', false, "false", &[]),
        ],
    },
    Command {
        name: "daemon",
        aliases: &[],
        args: &[
            arg!("interval", ["--interval"], Float, '1', false, "60", &[]),
            arg!("max", ["--max"], Int, '1', false, "null", &[]),
            arg!(
                "failure_limit",
                ["--failure-limit"],
                Int,
                '1',
                false,
                "2",
                &[]
            ),
            arg!("pidfile", ["--pidfile"], Text, '1', false, "null", &[]),
            arg!(
                "verbose",
                ["--verbose", "-v"],
                Bool,
                '1',
                false,
                "false",
                &[]
            ),
            arg!("force", ["--force"], Bool, '1', false, "false", &[]),
        ],
    },
    Command {
        name: "watch",
        aliases: &[],
        args: &[
            arg!("assignee", ["--assignee"], Text, '1', false, "null", &[]),
            arg!("tenant", ["--tenant"], Text, '1', false, "null", &[]),
            arg!("kinds", ["--kinds"], Text, '1', false, "null", &[]),
            arg!("interval", ["--interval"], Float, '1', false, "0.5", &[]),
        ],
    },
    Command {
        name: "stats",
        aliases: &[],
        args: &[arg!("json", ["--json"], Bool, '1', false, "false", &[])],
    },
    Command {
        name: "notify-subscribe",
        aliases: &[],
        args: &[
            arg!("task_id", [], Text, '1', false, "null", &[]),
            arg!("platform", ["--platform"], Text, '1', true, "null", &[]),
            arg!("chat_id", ["--chat-id"], Text, '1', true, "null", &[]),
            arg!("thread_id", ["--thread-id"], Text, '1', false, "null", &[]),
            arg!("user_id", ["--user-id"], Text, '1', false, "null", &[]),
            arg!(
                "user_id_alt",
                ["--user-id-alt"],
                Text,
                '1',
                false,
                "null",
                &[]
            ),
            arg!(
                "chat_type",
                ["--chat-type"],
                Text,
                '1',
                false,
                "null",
                &["dm", "group", "channel", "thread"]
            ),
            arg!(
                "parent_chat_id",
                ["--parent-chat-id"],
                Text,
                '1',
                false,
                "null",
                &[]
            ),
            arg!("guild_id", ["--guild-id"], Text, '1', false, "null", &[]),
            arg!(
                "notifier_profile",
                ["--notifier-profile"],
                Text,
                '1',
                false,
                "null",
                &[]
            ),
            arg!(
                "delivery_mode",
                ["--delivery-mode"],
                Text,
                '1',
                false,
                "null",
                NOTIFY_DELIVERY_MODES
            ),
        ],
    },
    Command {
        name: "notify-list",
        aliases: &[],
        args: &[
            arg!("task_id", [], Text, '?', false, "null", &[]),
            arg!("json", ["--json"], Bool, '1', false, "false", &[]),
        ],
    },
    Command {
        name: "notify-unsubscribe",
        aliases: &[],
        args: &[
            arg!("task_id", [], Text, '1', false, "null", &[]),
            arg!("platform", ["--platform"], Text, '1', true, "null", &[]),
            arg!("chat_id", ["--chat-id"], Text, '1', true, "null", &[]),
            arg!("thread_id", ["--thread-id"], Text, '1', false, "null", &[]),
        ],
    },
    Command {
        name: "log",
        aliases: &[],
        args: &[
            arg!("task_id", [], Text, '1', false, "null", &[]),
            arg!("tail", ["--tail"], Int, '1', false, "null", &[]),
        ],
    },
    Command {
        name: "runs",
        aliases: &[],
        args: &[
            arg!("task_id", [], Text, '1', false, "null", &[]),
            arg!("json", ["--json"], Bool, '1', false, "false", &[]),
            arg!(
                "state_type",
                ["--state-type"],
                Text,
                '1',
                false,
                "null",
                &["status", "outcome"]
            ),
            arg!(
                "state_name",
                ["--state-name"],
                Text,
                '1',
                false,
                "null",
                &[]
            ),
        ],
    },
    Command {
        name: "heartbeat",
        aliases: &[],
        args: &[
            arg!("task_id", [], Text, '1', false, "null", &[]),
            arg!("note", ["--note"], Text, '1', false, "null", &[]),
        ],
    },
    Command {
        name: "assignees",
        aliases: &[],
        args: &[arg!("json", ["--json"], Bool, '1', false, "false", &[])],
    },
    Command {
        name: "context",
        aliases: &[],
        args: &[arg!("task_id", [], Text, '1', false, "null", &[])],
    },
    Command {
        name: "specify",
        aliases: &[],
        args: &[
            arg!("task_id", [], Text, '?', false, "null", &[]),
            arg!("all_triage", ["--all"], Bool, '1', false, "false", &[]),
            arg!("tenant", ["--tenant"], Text, '1', false, "null", &[]),
            arg!("author", ["--author"], Text, '1', false, "null", &[]),
            arg!("json", ["--json"], Bool, '1', false, "false", &[]),
        ],
    },
    Command {
        name: "decompose",
        aliases: &[],
        args: &[
            arg!("task_id", [], Text, '?', false, "null", &[]),
            arg!("all_triage", ["--all"], Bool, '1', false, "false", &[]),
            arg!("tenant", ["--tenant"], Text, '1', false, "null", &[]),
            arg!("author", ["--author"], Text, '1', false, "null", &[]),
            arg!("json", ["--json"], Bool, '1', false, "false", &[]),
        ],
    },
    Command {
        name: "gc",
        aliases: &[],
        args: &[
            arg!(
                "event_retention_days",
                ["--event-retention-days"],
                Days,
                '1',
                false,
                "30",
                &[]
            ),
            arg!(
                "log_retention_days",
                ["--log-retention-days"],
                Days,
                '1',
                false,
                "30",
                &[]
            ),
        ],
    },
    Command {
        name: "repair",
        aliases: &[],
        args: &[arg!("json", ["--json"], Bool, '1', false, "false", &[])],
    },
];
pub fn command(name: &str, board: bool) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| {
        c.name.starts_with("boards ") == board
            && (c.name.strip_prefix("boards ").unwrap_or(c.name) == name
                || c.aliases.contains(&name))
    })
}
pub fn usage(c: Option<&Command>) -> String {
    let Some(c) = c else {
        return format!(
            "usage: amateras kanban [--board SLUG] <action>\n{}",
            COMMANDS
                .iter()
                .filter(|c| !c.name.contains(' '))
                .map(|c| c.name)
                .collect::<Vec<_>>()
                .join(" ")
        );
    };
    let mut out = format!("usage: amateras kanban {}", c.name);
    if c.name == "boards" {
        out.push_str(" <list|create|rm|switch|show|rename|set-default-workdir|export|import>")
    }
    for a in c.args {
        let mut label = if a.flags.is_empty() {
            a.key.into()
        } else {
            let mut f = a.flags.join("/");
            if a.kind != Kind::Bool {
                f.push(' ');
                f.push_str(&a.key.to_ascii_uppercase())
            }
            f
        };
        if matches!(a.arity, '+' | '*') {
            label.push_str(" ...")
        }
        if a.flags.is_empty() && matches!(a.arity, '*' | '?') || !a.flags.is_empty() && !a.required
        {
            label = format!("[{label}]")
        }
        out.push(' ');
        out.push_str(&label);
    }
    out
}
fn atom(a: &Arg, s: &str) -> Result<Value, String> {
    let err = || format!("invalid {}: {s}", a.key);
    if (!a.choices.is_empty() && !a.choices.contains(&s))
        || (a.key == "sort" && sort_order(s).is_none())
    {
        return Err(err());
    }
    match a.kind {
        Kind::Int | Kind::Days => {
            let n = s.trim().parse::<i64>().map_err(|_| err())?;
            if a.kind == Kind::Days && n < 0 {
                return Err("retention days must be nonnegative".into());
            }
            Ok(json!(n))
        }
        Kind::Float => {
            let n = s.trim().parse::<f64>().map_err(|_| err())?;
            if !n.is_finite() {
                return Err(err());
            }
            Ok(json!(n))
        }
        _ => Ok(json!(s)),
    }
}
fn option(s: &str) -> bool {
    s.starts_with('-') && s != "-" && s.parse::<f64>().is_err()
}
fn values(a: &Arg, words: &[&str]) -> Result<Value, String> {
    if words.is_empty() && matches!(a.arity, '1' | '+') {
        return Err(format!("missing {}", a.key));
    }
    if matches!(a.arity, '*' | '+') {
        return Ok(Value::Array(
            words.iter().map(|s| atom(a, s)).collect::<Result<_, _>>()?,
        ));
    }
    words.first().map_or(Ok(Value::Null), |s| atom(a, s))
}
pub enum Parse {
    Help(String),
    Args(Value),
}
pub fn parse(words: &[&str]) -> Result<Parse, String> {
    let mut args = json!({"board":null});
    let mut i = 0;
    while let Some(&word) = words.get(i) {
        if matches!(word, "--help" | "-h") {
            return Ok(Parse::Help(usage(None)));
        }
        if word == "--board" {
            i += 1;
            let slug = words
                .get(i)
                .filter(|s| !option(s))
                .ok_or("missing board slug")?;
            args["board"] = json!(slug);
        } else if let Some(slug) = word.strip_prefix("--board=") {
            args["board"] = json!(slug)
        } else {
            break;
        }
        i += 1;
    }
    let Some(&verb) = words.get(i) else {
        return Ok(Parse::Help(usage(None)));
    };
    let mut c = command(verb, false).ok_or_else(|| format!("unknown action: {verb}"))?;
    args["kanban_action"] = json!(verb);
    i += 1;
    if verb == "boards" {
        args["boards_action"] = Value::Null;
        if let Some(&action) = words.get(i) {
            if matches!(action, "-h" | "--help") {
                return Ok(Parse::Help(usage(Some(c))));
            }
            c = command(action, true).ok_or_else(|| format!("unknown board action: {action}"))?;
            args["boards_action"] = json!(action);
            i += 1;
        }
    }
    for a in c.args {
        args[a.key] = serde_json::from_str(a.default).map_err(|_| "invalid command definition")?
    }
    let mut positional = vec![];
    let mut literal = false;
    while i < words.len() {
        let word = words[i];
        i += 1;
        if literal || !option(word) {
            positional.push(word);
            continue;
        }
        if word == "--" {
            literal = true;
            continue;
        }
        if matches!(word, "--help" | "-h") {
            return Ok(Parse::Help(usage(Some(c))));
        }
        let (flag, inline) = word
            .split_once('=')
            .map_or((word, None), |(k, v)| (k, Some(v)));
        let a = c
            .args
            .iter()
            .find(|a| a.flags.contains(&flag))
            .ok_or_else(|| format!("unknown option: {flag}"))?;
        if a.kind == Kind::Bool {
            if inline.is_some() {
                return Err(format!("unexpected value for {flag}"));
            }
            args[a.key] = json!(true);
            continue;
        }
        let val = if let Some(s) = inline {
            values(a, &[s])?
        } else {
            let start = i;
            while i < words.len() && !option(words[i]) {
                i += 1;
                if !matches!(a.arity, '+' | '*') {
                    break;
                }
            }
            values(a, &words[start..i])?
        };
        if a.kind == Kind::Append {
            args[a.key]
                .as_array_mut()
                .ok_or("invalid repeatable argument")?
                .push(val)
        } else {
            args[a.key] = val
        }
    }
    let mut rest = positional.as_slice();
    for a in c.args {
        if !a.flags.is_empty() {
            if a.required && args[a.key].is_null() {
                return Err(format!("missing {}", a.key));
            }
            continue;
        }
        let n = if matches!(a.arity, '+' | '*') {
            rest.len()
        } else {
            rest.len().min(1)
        };
        args[a.key] = values(a, &rest[..n])?;
        rest = &rest[n..];
    }
    if !rest.is_empty() {
        return Err("unexpected positional argument".into());
    }
    Ok(Parse::Args(args))
}
#[cfg(test)]
mod tests {
    use super::*;
    fn args(w: &[&str]) -> Value {
        let Parse::Args(v) = parse(w).unwrap() else {
            panic!()
        };
        v
    }
    #[test]
    fn action_table_and_defaults() {
        assert_eq!(COMMANDS.len(), 54);
        for c in COMMANDS {
            for a in c.args {
                assert!(serde_json::from_str::<Value>(a.default).is_ok())
            }
        }
        let d = args(&[
            "--board",
            "alpha",
            "create",
            "仕事",
            "--parent=x",
            "--parent",
            "y",
            "--skill",
            "test",
            "--priority",
            "-3",
        ]);
        assert_eq!(d["parent"], json!(["x", "y"]));
        assert_eq!(d["skills"], json!(["test"]));
        assert_eq!(d["priority"], -3);
        assert_eq!(args(&["boards", "export", "-o", "test"])["output"], "test");
        assert_eq!(args(&["claim", "id"])["ttl"], DEFAULT_CLAIM_TTL_SECONDS);
        assert_eq!(args(&["ls", "--status", "ready"])["kanban_action"], "ls");
        assert!(parse(&["gc", "--event-retention-days", "-1"]).is_err());
        assert!(parse(&["notify-subscribe", "x", "--platform", "slack"]).is_err());
        assert!(parse(&["list", "--sort", "invalid"]).is_err());
        assert_eq!(
            args(&["comment", "task", "--", "-x"])["text"],
            json!(["-x"])
        );
    }
}
