//! Model-facing contract only. The host supplies any implementation.
const DEFINITIONS: &str = r####"[
  [
    "memory",
    {
      "name": "memory",
      "description": "Save durable facts to persistent memory that survive across sessions. Memory is injected into every future turn, so keep entries compact and high-signal.\n\nHOW: make ALL your changes to one target in ONE call via an 'operations' array (each item: {action, content?, old_text?}). The batch applies atomically and the char limit is checked only on the FINAL result — so a single call can remove/patch stale entries to free room AND add new ones, even when an add alone would overflow. The response reports current/limit chars and confirms completion; one batch call finishes the update, so don't repeat it.\n\nWHEN: only for facts that apply to EVERY session regardless of task: who the user is, stable environment facts, standing conventions with no task home. Anything learned while doing a task (procedures, pitfalls, and the user's preferences and corrections for that kind of work) belongs in the task's skill via skill_manage, where it loads only when relevant; memory is injected into every turn and must stay small.\n\nIF FULL: an add is rejected with the current entries shown. Reissue as ONE batch that removes or shortens enough stale entries and adds the new one together.\n\nTARGETS: 'user' = who the user is (name, role, preferences, style). 'memory' = your notes (environment, conventions, tool quirks, lessons).\n\nSKIP: trivial/obvious info, easily re-discovered facts, raw data dumps, task progress, completed-work logs, temporary TODO state (use session_search for those). Reusable procedures belong in a skill, not memory.",
      "parameters": {
        "type": "object",
        "properties": {
          "target": {
            "type": "string",
            "enum": [
              "memory",
              "user"
            ],
            "description": "Which memory store: 'memory' for personal notes, 'user' for user profile."
          },
          "operations": {
            "type": "array",
            "description": "Changes applied atomically in one call against the final char budget; a single change is a one-item list.",
            "items": {
              "type": "object",
              "properties": {
                "action": {
                  "type": "string",
                  "enum": [
                    "add",
                    "patch",
                    "remove"
                  ]
                },
                "content": {
                  "type": "string",
                  "description": "Required for 'add' and 'patch'. For 'add', the new entry. For 'patch', the text that replaces old_text; the rest of the entry is kept."
                },
                "old_text": {
                  "type": "string",
                  "description": "REQUIRED for 'patch' and 'remove': text from one entry. 'patch' replaces exactly this span (it must occur once in the entry); 'remove' deletes the whole entry. Omit for 'add'."
                }
              },
              "required": [
                "action"
              ],
              "additionalProperties": false
            }
          }
        },
        "required": [
          "target",
          "operations"
        ]
      }
    }
  ]
]"####;

pub(super) static SOURCE: super::schemas::Source = {
    use super::schemas::{Registration, Source};
    Source::new(
        DEFINITIONS,
        &[Registration {
            name: "memory",
            icon: "🧠",
            compatibility: &["action", "content", "old_text", "new_text"],
            handler_checked: &["target", "operations"],
            result_limit: None,
            asynchronous: false,
        }],
    )
};

pub(super) fn narrow(schema: &mut serde_json::Value, memory: bool, user: bool) -> bool {
    let targets: Vec<_> = [("memory", memory), ("user", user)]
        .into_iter()
        .filter_map(|(name, on)| on.then_some(name))
        .collect();
    if targets.is_empty() {
        return false;
    }
    let target = &mut schema["parameters"]["properties"]["target"];
    target["enum"] = serde_json::json!(targets);
    if targets.len() == 1 {
        let label = if user {
            "'user' for the user's preferences, role and style."
        } else {
            "'memory' for environment, conventions and lessons."
        };
        target["description"] = label.into();
        if let Some((a, b)) = schema["description"]
            .as_str()
            .and_then(|s| s.split_once("TARGETS:"))
            .and_then(|(a, t)| Some((a, t.split_once("SKIP:")?.1)))
        {
            schema["description"] = format!("{a}TARGET: {label}\n\nSKIP:{b}").into();
        }
    }
    true
}

crate::hermes_cli::config::readers! {
    MemCfg {
        memory_char_limit => 2200,
        user_char_limit => 1375,
    }
    Config {
        memory,
    }
}

pub const ORDERED_BG_DELETE_ACTIONS: &[&str] = &["replace", "remove", "patch"];

crate::native::inputs::fields! {
    Args {
        action => "",
        target,
    }
    Payload {
        action,
        matched_entry,
        old_text || "",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        success,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Section {
        memory_enabled,
        user_profile_enabled,
    }
}

crate::native::inputs::required! {
    Parameters {
        properties,
    }
    Payload {
        action,
        operations,
    }
    Record {
        id,
    }
    Result {
        matched_entries,
        matched_entry,
    }
    TargetSchema {
        description,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Op {
        content_or_new_text ["content", "new_text"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        memory,
    }
    Kw {
        store,
    }
    MemCfg {
        memory_char_limit => 2200,
        user_char_limit => 1375,
    }
    Op {
        action,
        content,
        matched_entry,
        new_text || "",
        old_text => "",
        target,
    }
}

crate::native::inputs::assign! {
    Payload {
        set_matched_entry ["matched_entry"],
        set_operations ["operations"],
    }
    TargetSchema {
        set_enum ["enum"],
    }
}

crate::native::inputs::checks! {
    Payload {
        action_is_batch ["action"] eq => "batch",
    }
    Result {
        has_success ["success"] truthy,
    }
}
