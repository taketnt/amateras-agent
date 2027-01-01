//! Gateway-visible command metadata in upstream order. Entries describe commands;
//! authorization and dispatch remain the responsibility of the gateway.
#[derive(Clone, Copy, Debug)]
pub struct CommandDef<'a> {
    pub name: &'a str,
    pub description: &'a str,
    pub args_hint: &'a str,
    pub aliases: &'a [&'a str],
    pub gateway_config_gate: Option<&'a str>,
}

pub const COMMAND_REGISTRY: &[CommandDef<'static>] = &[
    CommandDef {
        name: "start",
        description: "Acknowledge platform start pings without a reply",
        args_hint: "",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "new",
        description: "Start a new session (fresh session ID + history)",
        args_hint: "[name]",
        aliases: &["reset"],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "save",
        description: "Export the current conversation (bare /save shows usage)",
        args_hint: "<json|md|html> [filename] [redact]",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "retry",
        description: "Retry the last message (resend to agent)",
        args_hint: "",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "undo",
        description: "Back up N user turns and re-prompt (default 1)",
        args_hint: "[N]",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "title",
        description: "Set a title for the current session",
        args_hint: "[name]",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "branch",
        description: "Branch the current session (new thread on Slack; --here stays here)",
        args_hint: "[--here] [name]",
        aliases: &["fork"],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "compress",
        description: "Compress conversation context (add 'here [N]' to keep recent N turns; --preview shows what would happen)",
        args_hint: "[here [N] | focus topic | --preview|--dry-run]",
        aliases: &["compact"],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "rollback",
        description: "List or restore filesystem checkpoints (restores keep your hand-edits; --all overrides)",
        args_hint: "[number] [--all]",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "stop",
        description: "Interrupt the running turn and stop this session's background subagents and processes",
        args_hint: "",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "discard",
        description: "Drop a turn lost when Amateras restarted so this chat's queue runs again",
        args_hint: "",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "pause",
        description: "Pause new work globally (emergency stop); '/pause off' resumes",
        args_hint: "[reason | off]",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "approve",
        description: "Approve a pending dangerous command",
        args_hint: "[session|always]",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "deny",
        description: "Deny a pending dangerous command (optionally with a reason)",
        args_hint: "[all] [reason]",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "bg",
        description: "Run a prompt in a separate background session",
        args_hint: "<prompt>",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "btw",
        description: "Ask a side question about the current conversation without interrupting it",
        args_hint: "<question>",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "agents",
        description: "Show active agents and running tasks",
        args_hint: "",
        aliases: &["tasks"],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "queue",
        description: "Queue a prompt for the next turn, or list/edit/rm/move/clear queued prompts",
        args_hint: "[<prompt>|list|edit N <prompt>|rm N|move A B|clear]",
        aliases: &["q"],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "steer",
        description: "Inject a message after the next tool call without interrupting",
        args_hint: "<prompt>",
        aliases: &["s"],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "goal",
        description: "Set a standing goal Amateras works on across turns until achieved",
        args_hint: "[text | -- <text> | draft <text> | show | add <criterion> | remove <N|all> | subgoals | gate add <cmd> | pause | resume [N] | continue [N] | clear | status | wait <pid> | unwait]",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "refine",
        description: "Review this conversation now and save lessons to memory/skills",
        args_hint: "[focus instructions]",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "review",
        description: "Spawn an independent subagent to review the work just discussed (PR, code, docs)",
        args_hint: "[review instructions]",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "loop",
        description: "Re-run a prompt on a recurring interval in this session",
        args_hint: "[interval] <prompt> [--times N] [--forever] [--later] [--until <condition>]",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "plan",
        description: "Write a markdown implementation plan to .amateras/plans/ without executing anything",
        args_hint: "[task]",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "moa",
        description: "Run one prompt through the default Mixture of Agents preset, then restore your model",
        args_hint: "<prompt>",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "status",
        description: "Show session, model, token, and context info",
        args_hint: "",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "context",
        description: "Show detailed context window view with usage gauge, category breakdown, compression stats, and throughput",
        args_hint: "[all]",
        aliases: &["ctx"],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "whoami",
        description: "Show your slash command access (admin / user)",
        args_hint: "",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "profile",
        description: "Show active profile name and home directory",
        args_hint: "",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "sethome",
        description: "Set this chat as the home channel",
        args_hint: "",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "resume",
        description: "Browse previous sessions or resume one",
        args_hint: "[name|id|number | all | full | search <query>]",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "model",
        description: "Switch model (session-scoped; --global to persist)",
        args_hint: "[model|reset] [--provider name] [--reasoning level] [--global|--session] [--refresh] | --runtime [auto|codex_app_server]",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "personality",
        description: "Set a predefined personality",
        args_hint: "[name]",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "diff",
        description: "Show git changes in the working directory",
        args_hint: "[staged|all|session] [--stat] [path...]",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "verbose",
        description: "Cycle tool progress display: off -> new -> all -> verbose",
        args_hint: "[off|new|all|verbose]",
        aliases: &[],
        gateway_config_gate: Some("display.tool_progress_command"),
    },
    CommandDef {
        name: "footer",
        description: "Toggle gateway runtime-metadata footer on final replies",
        args_hint: "[on|off|status]",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "mute",
        description: "Silence this chat (no replies) until you send /mute again",
        args_hint: "[duration]",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "yolo",
        description: "Toggle YOLO mode (skip all dangerous command approvals)",
        args_hint: "",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "approvals",
        description: "Show or set the persistent dangerous-command approval mode",
        args_hint: "[manual|smart|off|preapproved]",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "reasoning",
        description: "Manage reasoning effort and display",
        args_hint: "[level|show|hide|full|clamp] [--global]",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "fast",
        description: "Fast mode — OpenAI Priority Processing / Anthropic Fast Mode (normal/fast/auto/cold/ultrafast)",
        args_hint: "[normal|fast|auto|cold|ultrafast|status] [--global]",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "voice",
        description: "Toggle voice mode",
        args_hint: "[on|off|tts|status]",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "busy",
        description: "Control how messages behave while Amateras is working",
        args_hint: "[queue|steer|interrupt|status]",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "autoprune",
        description: "Turn automatic pruning of old sessions on or off",
        args_hint: "[on|off|later|status]",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "skills",
        description: "Search, install, inspect, or manage skills",
        args_hint: "",
        aliases: &[],
        gateway_config_gate: Some("skills.write_approval"),
    },
    CommandDef {
        name: "memory",
        description: "Review pending memory writes / toggle the approval gate",
        args_hint: "[pending|approve|reject|approval] [id|on|off]",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "bundles",
        description: "List skill bundles (aliases /<name> for multiple skills)",
        args_hint: "",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "learn",
        description: "Learn a reusable skill from anything you describe (dirs, URLs, this chat, notes)",
        args_hint: "<what to learn from>",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "init",
        description: "Generate or update AGENTS.md project instructions from a repo scan",
        args_hint: "[notes]",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "suggestions",
        description: "Review suggested automations (accept/dismiss)",
        args_hint: "[accept|dismiss N | catalog]",
        aliases: &["suggest"],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "blueprint",
        description: "Set up an automation from a blueprint template",
        args_hint: "[name] [slot=value ...]",
        aliases: &["bp"],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "curator",
        description: "Background skill maintenance (status, run, pin, archive, list-archived)",
        args_hint: "[subcommand]",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "kanban",
        description: "Multi-profile collaboration board (tasks, links, comments)",
        args_hint: "[subcommand]",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "reload",
        description: "Reload .env (terminal), MCP servers (mcp) or the skills list (skills)",
        args_hint: "[mcp|skills]",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "help",
        description: "Show available commands (/help skills lists skill commands, /help <text> filters)",
        args_hint: "[<page>|skills|<filter>]",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "restart",
        description: "Gracefully restart the gateway after draining active runs",
        args_hint: "",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "usage",
        description: "Show token usage and rate limits; `reset` redeems a banked Codex limit reset",
        args_hint: "[reset [--force]]",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "insights",
        description: "Show usage insights and analytics",
        args_hint: "[days]",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "platforms",
        description: "Show messaging platform status; pause or resume a failing platform's reconnects",
        args_hint: "[list|pause <name>|resume <name>]",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "update",
        description: "Update Amateras Agent to the latest version",
        args_hint: "",
        aliases: &[],
        gateway_config_gate: None,
    },
    CommandDef {
        name: "version",
        description: "Show Amateras Agent version",
        args_hint: "",
        aliases: &["v"],
        gateway_config_gate: None,
    },
];

pub fn lookup_retired_commands(key: &str) -> Option<&'static str> {
    match key {
        "set-home" => Some("sethome"),
        "platform" | "gateway" => Some("platforms"),
        "snapshot" | "snap" => Some("backup snapshot"),
        "export" => Some("backup export"),
        "import" => Some("backup import"),
        "sessions" | "session" | "switch" => Some("resume"),
        "reload-mcp" => Some("reload mcp"),
        "reload-skills" => Some("reload skills"),
        "focus" => Some("verbose focus"),
        "battery" => Some("statusbar battery"),
        "indicator" => Some("statusbar indicator"),
        "egress" => Some("status"),
        "codex-runtime" => Some("model --runtime"),
        "hatch" | "generate-pet" => Some("pet hatch"),
        "subgoal" => Some("goal add"),
        "commands" => Some("help"),
        "topup" => Some("billing topup"),
        "subscription" | "upgrade" => Some("billing upgrade"),
        "heartbeat" | "hb" => Some("loop … --later --forever"),
        "proactive" => Some("loop"),
        _ => None,
    }
}

pub const ORDERED_PROSE_HINTS: &[&str] =
    &["<prompt>", "[text", "instructions", "[interval]", "<what"];

pub fn lookup_category_slugs(key: &str) -> Option<&'static str> {
    match key {
        "Session" => Some("session"),
        "Configuration" => Some("configuration"),
        "Info" => Some("info"),
        "Tools & Skills" => Some("tools_skills"),
        "Plugins" => Some("plugins"),
        "Exit" => Some("exit"),
        "Context" => Some("context"),
        "Background & Automation" => Some("background_automation"),
        _ => None,
    }
}

pub fn lookup_folded_permission_forms(key: &str) -> Option<&'static str> {
    match key {
        "goal-add" => Some("/goal add|remove|subgoals"),
        "model-runtime" => Some("/model --runtime"),
        "status-egress" => Some("/status (egress)"),
        "help-pages" => Some("/help <page>"),
        "reload-mcp" => Some("/reload mcp"),
        "reload-skills" => Some("/reload skills"),
        _ => None,
    }
}

crate::native::patterns::compiled!(PIPE_SUBS_PATTERN, r#"[a-z]+(?:\|[a-z]+)+"#);

crate::native::inputs::fields! {
    @module runtime_inputs;
    Meta {
        args_hint || "",
        description,
    }
}

crate::native::inputs::assign! {
    Meta {
        set_desktop_subcommands ["desktop_subcommands"],
    }
}

crate::native::inputs::normalized! {
    Meta {
        args_hint_strip ["args_hint"] trim true true => "",
    }
}
