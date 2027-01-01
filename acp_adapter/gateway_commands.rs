//! Translate explicit slash commands to gateway operations; plans never dispatch themselves.
use super::gateway_session_meta::{help_text, COMMANDS};
use serde_json::{json, Value};
use std::collections::BTreeSet;
pub enum Plan {
    Display(String),
    Rpc(&'static str, Value),
    Mutation(&'static str, Value),
    Rewind { turns: usize, retry: bool },
    Prompt(String),
}
pub fn recognized(name: &str) -> bool {
    COMMANDS.iter().any(|c| c.0 == name) || matches!(name, "branch" | "discard" | "new" | "clear")
}
pub fn run_command(
    sid: &str,
    name: &str,
    arg: &str,
    snapshot: &Value,
    receipt: &Value,
) -> Result<Plan, &'static str> {
    if sid.is_empty() {
        return Err("not_found");
    }
    let arg = arg.trim();
    Ok(match name {
        "help" => Plan::Display(help_text()),
        "branch" => return Err("Use session/fork"),
        "discard" => {
            let lost = snapshot["pending"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|r| !arg.is_empty() && r["admission_id"] == arg && r["status"] == "unknown")
                .ok_or("No matching unknown admission")?;
            let generation = lost["execution_generation"]
                .as_u64()
                .ok_or("missing generation")?;
            Plan::Rpc(
                "prompt.resolve_unknown",
                json!({"session_id":sid,"admission_id":arg,"execution_generation":generation}),
            )
        }
        "steer" | "queue" if arg.is_empty() => return Err("missing prompt"),
        "steer" if receipt["status"] == "started" => {
            let generation = receipt["execution_generation"]
                .as_u64()
                .ok_or("missing generation")?;
            Plan::Rpc(
                "session.steer",
                json!({"session_id":sid,"text":arg,"execution_generation":generation}),
            )
        }
        "steer" | "queue" => Plan::Prompt(arg.into()),
        "title" if !arg.is_empty() => Plan::Mutation("rename", json!({"title":arg})),
        "model" if !arg.is_empty() => Plan::Mutation("model", json!({"model":arg})),
        "tools" | "model" => Plan::Rpc("session.info", json!({"session_id":sid})),
        "new" | "clear" | "reset" => Plan::Mutation("reset", json!({})),
        "compress" => Plan::Mutation("compress", json!({})),
        "retry" => Plan::Rewind {
            turns: 1,
            retry: true,
        },
        "undo" => Plan::Rewind {
            turns: if arg.is_empty() {
                1
            } else {
                arg.parse::<usize>()
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or("Usage: /undo [N]")?
            },
            retry: false,
        },
        _ if recognized(name) => Plan::Rpc(
            "slash.exec",
            json!({"session_id":sid,"command":format!("/{name} {arg}").trim()}),
        ),
        _ => return Err("unsupported_command"),
    })
}
pub fn tools_text(info: &Value) -> String {
    let mut names = BTreeSet::new();
    let mut lines = Vec::new();
    for (key, list) in info["tools"].as_object().into_iter().flatten() {
        let mut tools: Vec<_> = list
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        if tools.is_empty() {
            continue;
        }
        tools.sort_unstable();
        names.extend(tools.iter().copied());
        lines.push(format!("  {key}: {}", tools.join(", ")));
    }
    if names.is_empty() {
        let sets: Vec<_> = info["enabled_toolsets"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        if sets.is_empty() {
            return "No tools available.".into();
        }
        return format!("Enabled toolsets: {}", sets.join(", "));
    }
    format!("Available tools ({}):\n{}", names.len(), lines.join("\n"))
}
pub fn summary_text(result: &Value) -> String {
    ["headline", "token_line", "note"]
        .iter()
        .filter_map(|k| result["summary"][*k].as_str())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

crate::native::failure::named! {
    CommandRefused: ["GatewayClientError", "ValueError", "Exception"],
}

crate::native::inputs::fields! {
    @module result_inputs;
    Info {
        enabled_toolsets || [],
        tools || {},
    }
    Reply {
        notice,
        output,
        type_field ["type"],
    }
    Result {
        model || "The picked model",
        rewound_count,
        status,
        summary || {},
        target_message || {},
        title,
    }
    Row {
        admission_id,
        status,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Fields {
        model || "unknown",
        provider,
    }
    Receipt {
        status,
    }
    Stats {
        context_length,
    }
    Summary {
        headline,
        note,
    }
}

crate::native::inputs::required! {
    Fields {
        provider,
    }
    Lost {
        execution_generation,
    }
    Receipt {
        execution_generation,
    }
    Reply {
        message,
        notice,
    }
    Result {
        rewound_count,
    }
    Update {
        provider,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Reply {
        output_or_notice ["output", "notice"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Update {
        model || "the current model",
        provider,
        reason || "refused",
        target_model || "the picked model",
    }
}

crate::native::inputs::checks! {
    Fields {
        has_provider ["provider"] truthy,
    }
    Receipt {
        status_is_not_started ["status"] ne => "started",
    }
    Reply {
        has_notice ["notice"] truthy,
    }
    Result {
        has_rewound_count ["rewound_count"] truthy,
        status_is_not_queued ["status"] ne => "queued",
        status_is_nothing ["status"] eq => "nothing",
    }
    Row {
        status_is_unknown ["status"] eq => "unknown",
    }
    Stats {
        context_length_is_null ["context_length"] eq => null,
    }
    Update {
        has_provider ["provider"] truthy,
    }
}
