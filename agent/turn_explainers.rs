//! Turn explanation selection, attribution and matching. Localization is provided by the caller.
use serde_json::Value;
use std::collections::HashSet;

pub const DISPLAY_FLAG: &str = "AMATERAS_TURN_COMPLETION_EXPLAINER";
const MODEL_SLOT: &str = "\0model\0";
const EXACT: &[&str] = &[
    "empty_response_exhausted",
    "all_retries_exhausted_no_response",
    "partial_stream_recovery",
    "fallback_prior_turn_content",
    "redirect_restart_limit_exceeded",
    "rebuilt_restart_limit_exceeded",
    "budget_exhausted",
    "ollama_runtime_context_too_small",
    "pending_tool_result",
];
const PREFIX: &[&str] = &[
    "interrupted_during_api_call",
    "max_iterations_reached",
    "error_near_max_iterations",
    "repeated_outer_errors",
];
const CAUSES: &[&str] = &[
    "compression",
    "compression_closed",
    "turn_lease",
    "session_row_missing",
    "locked",
    "replaced",
    "deleted_wal",
    "corrupt",
    "fts_index",
    "disk",
];

pub fn persistence_explanation_keys(cause: &str, tools_may_have_run: bool) -> Vec<String> {
    let cause = if CAUSES.contains(&cause) {
        cause
    } else {
        "default"
    };
    let key = format!("explainer.persistence.{cause}");
    if !tools_may_have_run {
        return vec![key];
    }
    match cause {
        "locked" => vec!["explainer.persistence.tool_round_busy".into()],
        "compression" | "turn_lease" => vec!["explainer.persistence.tool_round".into()],
        _ => vec![key, "explainer.persistence.tool_round_check".into()],
    }
}

pub fn turn_completion_explainer_enabled(
    env: Option<&str>,
    cached: Option<bool>,
    config: &Value,
) -> bool {
    if let Some(value) = env {
        return !matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "0" | "false" | "off" | "no"
        );
    }
    cached
        .or_else(|| config["display"]["turn_completion_explainer"].as_bool())
        .unwrap_or(true)
}

pub fn empty_response_explanation(model: &str) -> String {
    let name = if model.is_empty() { "The model" } else { model };
    format!("{name} didn't produce a reply this time, even after retries. Send \u{60}continue\u{60} to try again, or switch models with /model.")
}

pub fn format_turn_completion_explanation(
    reason: &str,
    cause: &str,
    model: &str,
    tools_may_have_run: bool,
    translate: impl Fn(&str, &str) -> String,
) -> String {
    if reason.is_empty() || reason.starts_with("text_response") {
        return String::new();
    }
    let default;
    let model = if model.is_empty() {
        default = translate("explainer.shared.the_model", "");
        &default
    } else {
        model
    };
    let body = if reason == "session_persistence_failed" {
        persistence_explanation_keys(cause, tools_may_have_run)
            .iter()
            .map(|k| translate(k, model))
            .collect::<Vec<_>>()
            .join(" ")
    } else if reason == "empty_response_exhausted" {
        translate("explainer.empty_response", model)
    } else if EXACT.contains(&reason) {
        translate(&format!("explainer.exit.{reason}"), model)
    } else if let Some(prefix) = PREFIX.iter().copied().find(|p| reason.starts_with(*p)) {
        translate(&format!("explainer.exit.{prefix}"), model)
    } else {
        String::new()
    };
    if body.trim().is_empty() {
        return String::new();
    }
    translate("explainer.no_reply_prefix", "") + &body
}

pub fn is_turn_explainer_reply(
    reply: &str,
    reason: Option<&str>,
    model: Option<&str>,
    formatter: impl Fn(&str, &str, &str, bool) -> String,
) -> bool {
    let text = reply.trim();
    if text.is_empty() {
        return false;
    }
    let reasons = if let Some(r) = reason.filter(|s| !s.is_empty()) {
        vec![r]
    } else {
        EXACT
            .iter()
            .chain(PREFIX.iter())
            .copied()
            .chain(["session_persistence_failed"])
            .collect()
    };
    for reason in reasons {
        for cause in std::iter::once("").chain(CAUSES.iter().copied()) {
            for name in [model.unwrap_or(MODEL_SLOT), ""] {
                for after in [false, true] {
                    let variant = formatter(reason, cause, name, after);
                    let value = variant.trim();
                    if value.is_empty() {
                        continue;
                    }
                    if let Some((head, tail)) = value.split_once(MODEL_SLOT) {
                        if text.starts_with(head)
                            && text.ends_with(tail)
                            && text.len() > head.len() + tail.len()
                        {
                            return true;
                        }
                    } else if value == text {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// Only pass confirmed, landed paths from a mutating tool. Sandbox paths stay off the host ledger.
pub fn record_file_mutation_result(
    changed: &mut HashSet<String>,
    enabled: bool,
    container: bool,
    landed: &[String],
    mut record: impl FnMut(&str),
) {
    if !enabled {
        return;
    }
    for path in landed.iter().filter(|s| !s.is_empty()) {
        changed.insert(path.clone());
        if !container {
            record(path);
        }
    }
}

crate::hermes_cli::config::readers! {
    Cfg {
        display,
    }
}

pub fn lookup_exit_reason_explanations(key: &str) -> Option<&'static str> {
    match key {
        "empty_response_exhausted" => Some("explainer.empty_response"),
        "all_retries_exhausted_no_response" => {
            Some("explainer.exit.all_retries_exhausted_no_response")
        }
        "partial_stream_recovery" => Some("explainer.exit.partial_stream_recovery"),
        "fallback_prior_turn_content" => Some("explainer.exit.fallback_prior_turn_content"),
        "redirect_restart_limit_exceeded" => Some("explainer.exit.redirect_restart_limit_exceeded"),
        "rebuilt_restart_limit_exceeded" => Some("explainer.exit.rebuilt_restart_limit_exceeded"),
        "budget_exhausted" => Some("explainer.exit.budget_exhausted"),
        "ollama_runtime_context_too_small" => {
            Some("explainer.exit.ollama_runtime_context_too_small")
        }
        "pending_tool_result" => Some("explainer.exit.pending_tool_result"),
        _ => None,
    }
}

crate::native::inputs::assign! {
    Fill {
        set_backups_dir ["backups_dir"],
        set_db_path ["db_path"],
    }
}
