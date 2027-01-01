//! Route explicit slash commands through generation fences and prepared mutations.
use super::commands::COMMAND_REGISTRY;
use super::gateway_chat::requested_policy;
use super::gateway_chat_view::{approval_answer, GatewayChatView};
use super::gateway_client::{GatewayClient, Transport};
use super::gateway_mutations::{slash_mutation, Client, Payload};
use serde_json::{json, Value};

pub fn rewind_target(snapshot: &Value, n: usize, retry: bool) -> Option<Value> {
    let row = snapshot["messages"]
        .as_array()?
        .iter()
        .rev()
        .filter(|r| {
            r["role"] == "user"
                && r["row_id"].is_i64()
                && r["archived"] != true
                && (r["display_kind"].is_null()
                    || r["display_kind"] == ""
                    || r["display_kind"] == "steer")
                && r["display_metadata"]["model_only"] != true
                && r["synthetic"] != true
                && r["is_compaction_summary"] != true
                && r["is_summary"] != true
                && r["origin"] != "system"
                && r["origin"] != "agent"
        })
        .nth(n.checked_sub(1)?)?;
    if retry && row["content"].as_str().is_none_or(|s| s.trim().is_empty()) {
        return None;
    }
    Some(json!({"target_message_id":row["row_id"]}))
}

fn mutate<T: Transport>(
    view: &mut GatewayChatView,
    c: &mut GatewayClient<T>,
    op: &str,
    body: Value,
) -> Result<Value, String> {
    let sid = view.queue.session.clone();
    let result = view
        .mutations
        .apply(c, &sid, op, Payload::Fixed(&body), None)?;
    if op != "rename"
        && !matches!(
            result["status"].as_str(),
            Some("noop" | "preview" | "cancelled" | "nothing")
        )
    {
        let target = result["branched_session_id"].as_str().unwrap_or(&sid);
        let snap = c.rpc("session.resume", &json!({"session_id":target}), None)?;
        if snap["stored_session_id"] != target {
            return Err("unexpected session".into());
        }
        if target == sid {
            view.reattach(&snap)?;
        } else {
            *view = GatewayChatView::new(&snap, view.finite)?;
        }
    }
    view.mutations.acknowledge(&sid, op, Payload::Fixed(&body));
    Ok(result)
}

/// Retry and skill suggestions return a draft. Only a separate approved submit
/// can start another turn. Detach never interrupts the owner.
#[allow(clippy::nonminimal_bool)]
pub fn run_command<T: Transport>(
    view: &mut GatewayChatView,
    c: &mut GatewayClient<T>,
    input: &str,
) -> Result<Value, String> {
    let raw = input
        .trim()
        .strip_prefix('/')
        .ok_or("expected slash command")?;
    let (word, rest) = raw.split_once(' ').unwrap_or((raw, ""));
    let rest = rest.trim();
    let name = COMMAND_REGISTRY
        .iter()
        .find(|d| d.name == word || d.aliases.contains(&word))
        .map_or(word, |d| d.name);
    let sid = view.queue.session.clone();
    let session = json!({"session_id":sid});
    match name {
        "quit" | "exit" | "detach" => Ok(json!({"detach":true})),
        "help" => Ok(
            json!({"output":"/stop /approve /answer /discard /branch /model /compress /title /undo /retry /new /usage /tools /quit"}),
        ),
        "stop" => c.rpc(
            "session.interrupt",
            &json!({"session_id":sid,"execution_generation":view.generation}),
            None,
        ),
        "approve" | "answer" => {
            let (id, answer) = rest
                .split_once(' ')
                .ok_or("expected prompt id and answer")?;
            let kind = if name == "approve" {
                "approval"
            } else {
                "clarify"
            };
            let p = view
                .prompts
                .get(id)
                .filter(|p| p["kind"] == kind)
                .ok_or("no matching prompt")?;
            let generation = p["execution_generation"]
                .as_u64()
                .ok_or("missing control generation")?;
            let mut body = if kind == "approval" {
                approval_answer(p, answer)?
            } else {
                json!({"answer":answer})
            };
            body["session_id"] = json!(sid);
            body["execution_generation"] = json!(generation);
            body["prompt_id"] = json!(id);
            c.rpc(&format!("{kind}.respond"), &body, None)
        }
        "discard" => {
            let snapshot = c.rpc("session.resume", &session, None)?;
            let lost = snapshot["pending"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|r| r["admission_id"] == rest && r["status"] == "unknown")
                .ok_or("no matching unknown admission")?;
            let g = lost["execution_generation"]
                .as_u64()
                .ok_or("missing generation")?;
            c.rpc(
                "prompt.resolve_unknown",
                &json!({"session_id":sid,"admission_id":rest,"execution_generation":g}),
                None,
            )
        }
        "branch" | "model" | "compress" => {
            let (op, body) = slash_mutation(name, rest)?;
            mutate(view, c, &op, body)
        }
        "title" if !rest.is_empty() => mutate(view, c, "rename", json!({"title":rest})),
        "undo" | "retry" => {
            let n = if rest.is_empty() {
                1
            } else {
                rest.parse::<usize>().map_err(|_| "Usage: /undo [N]")?
            };
            if n == 0 || (name == "retry" && n != 1) {
                return Err("invalid turn count".into());
            }
            let derive = |s: &Value| rewind_target(s, n, name == "retry");
            let reply = view
                .mutations
                .apply(c, &sid, "rewind", Payload::Derived(&derive), None)?;
            let count = reply["rewound_count"].as_u64().unwrap_or(0);
            if count != 0 {
                view.reattach(&c.rpc("session.resume", &session, None)?)?;
            }
            view.mutations
                .acknowledge(&sid, "rewind", Payload::Derived(&derive));
            Ok(
                json!({"rewound_count":count,"prefill":reply["target_message"]["content"].as_str().unwrap_or("")}),
            )
        }
        "new" | "reset" | "clear" => {
            let info = c.rpc("session.info", &session, None)?;
            let contract = c.rpc("runtime.describe", &json!({}), None)?;
            let accepted = contract["session_create"]["parameters"]
                .as_array()
                .ok_or("unknown create contract")?;
            let mut p = requested_policy(&info["launch_request"]);
            p.as_object_mut()
                .unwrap()
                .retain(|k, _| accepted.iter().any(|s| s.as_str() == Some(k.as_str())));
            if info["cwd"].is_string() && accepted.iter().any(|s| s == "cwd") {
                p["cwd"] = info["cwd"].clone();
            }
            let id = c.request_id();
            if id.is_empty() {
                return Err("missing request id".into());
            }
            p["request_id"] = json!(id);
            let snapshot = c.rpc("session.create", &p, None)?;
            *view = GatewayChatView::new(&snapshot, view.finite)?;
            if !rest.is_empty() {
                mutate(view, c, "rename", json!({"title":rest}))?;
            }
            Ok(json!({"session_id":view.queue.session}))
        }
        "tools" if rest.is_empty() => {
            let info = c.rpc("session.info", &session, None)?;
            Ok(json!({"toolsets":info["launch_request"]["toolsets"]}))
        }
        "yolo" | "tools" => Err("unsupported gateway command".into()),
        _ => {
            if !matches!(
                crate::gateway::session_commands::command_verdict(name, rest),
                Ok("read")
            ) && !(name == "title" && rest.is_empty())
            {
                return Err("unsupported gateway command".into());
            }
            let cmd = format!("{name} {rest}");
            let mut out = c.rpc(
                "slash.exec",
                &json!({"session_id":sid,"command":cmd.trim()}),
                None,
            )?;
            if !out.is_object() {
                return Err("invalid command reply".into());
            }
            if name == "usage" {
                if let Some(admission) = &view.last_completion {
                    let r = c.rpc(
                        "prompt.receipt",
                        &json!({"session_id":sid,"admission_id":admission,"include_result":true}),
                        None,
                    )?;
                    let mut usage = json!({});
                    for k in [
                        "model",
                        "input_tokens",
                        "output_tokens",
                        "total_tokens",
                        "api_calls",
                    ] {
                        if let Some(v) = r["result"].get(k) {
                            usage[k] = v.clone();
                        }
                    }
                    out["last_turn"] = usage;
                }
            }
            Ok(out)
        }
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Info {
        cwd,
        launch_request || {},
    }
    Reply {
        display,
        notice,
        output,
        type_field ["type"],
    }
    Result {
        estimated_cost_usd,
        model,
        rewound_count,
        status,
        target_message || {},
        title,
    }
    Row {
        archived,
        display_kind,
        row_id,
    }
    Snapshot {
        messages => [],
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Receipt {
        result || {},
    }
}

crate::native::inputs::required! {
    Info {
        cwd,
    }
    Reply {
        message,
        notice,
    }
    Result {
        estimated_cost_usd,
        rewound_count,
    }
    Snapshot {
        execution_generation,
    }
    Target {
        row_id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Accepted {
        cwd ["cwd"],
    }
}

crate::native::inputs::assign! {
    Request {
        set_cwd ["cwd"],
    }
}

crate::native::inputs::checks! {
    Info {
        has_cwd ["cwd"] truthy,
    }
    Reply {
        has_notice ["notice"] truthy,
    }
    Result {
        has_rewound_count ["rewound_count"] truthy,
        status_is_nothing ["status"] eq => "nothing",
    }
    Row {
        has_archived ["archived"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewind_skips_archived_and_display_only_rows() {
        let s = json!({"messages":[{"role":"user","row_id":1,"content":"ok"},
            {"role":"user","row_id":2,"archived":true},{"role":"user","display_kind":"notice","row_id":3}]});
        assert_eq!(rewind_target(&s, 1, true).unwrap()["target_message_id"], 1);
        assert!(rewind_target(&s, 2, false).is_none());
        assert!(rewind_target(&s, 0, false).is_none());
    }
}
