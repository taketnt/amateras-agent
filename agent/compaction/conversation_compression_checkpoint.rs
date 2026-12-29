//! Pre-compression checkpoint capability and suppression policy.
use serde_json::Value;
use std::{
    collections::HashSet,
    fmt,
    sync::{Mutex, OnceLock},
};

pub const PRE_COMPRESS_CHECKPOINT_API_VERSION: u32 = 2;
const REMEDIATION: &str = "set compression.checkpoint_required: false, or switch to a memory provider that implements checkpoint API v2";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompressionCheckpointUnavailable(pub String);

impl fmt::Display for CompressionCheckpointUnavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for CompressionCheckpointUnavailable {}

pub fn checkpoint_blocked(reason: &str) -> CompressionCheckpointUnavailable {
    CompressionCheckpointUnavailable(format!(
        "BLOCKED_MISSING_PREREQUISITE: required pre-compress checkpoint unavailable: {reason}"
    ))
}

pub fn checkpoint_incapable(reason: &str) -> CompressionCheckpointUnavailable {
    checkpoint_blocked(&format!("{reason}. Recover by {REMEDIATION}"))
}

pub fn active_memory_provider_label(names: &[&str]) -> String {
    let label = names
        .iter()
        .map(|name| name.trim())
        .filter(|name| !name.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    if label.is_empty() {
        "no active provider".into()
    } else {
        label
    }
}

/// A probe error does not block initialization. The actual checkpoint must
/// still succeed before any lossy compression is allowed.
pub fn warn_checkpoint_required_without_capable_provider(
    required: bool,
    names: &[&str],
    supports: Option<&dyn Fn(u32) -> Result<bool, String>>,
) -> Option<String> {
    if !required {
        return None;
    }
    if let Some(probe) = supports {
        if !matches!(probe(PRE_COMPRESS_CHECKPOINT_API_VERSION), Ok(false)) {
            return None;
        }
    }
    Some(format!(
        "compression.checkpoint_required is enabled but the active memory provider ({}) does not implement checkpoint API v{}. Compress will fail closed. Recover by {REMEDIATION}.",
        active_memory_provider_label(names), PRE_COMPRESS_CHECKPOINT_API_VERSION))
}

pub fn refuse_checkpoint_required_on_codex_app_server(
    required: bool,
    api_mode: Option<&str>,
) -> Result<(), CompressionCheckpointUnavailable> {
    if required && api_mode == Some("codex_app_server") {
        return Err(CompressionCheckpointUnavailable("BLOCKED_MISSING_PREREQUISITE: compression.checkpoint_required is incompatible with the codex_app_server API mode: the codex agent compacts its own thread without a truthful pre-compaction transcript boundary, so a required pre-compress checkpoint cannot be guaranteed. Disable compression.checkpoint_required or use a non-app-server API mode.".into()));
    }
    Ok(())
}

/// Pass None for an unavailable read-only configuration.
pub fn checkpoint_required_from_config(config: Option<&Value>) -> bool {
    let Some(config) = config else { return false };
    match &config["compression"]["checkpoint_required"] {
        Value::String(s) => matches!(
            s.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        ),
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
        Value::Null => false,
    }
}

/// Per-agent counter, process-wide warning deduplication. The caller logs the returned warning.
pub fn record_checkpoint_gate_suppression(count: &mut u64, authority: &str) -> Option<String> {
    static WARNED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    *count = count.saturating_add(1);
    let mut seen = WARNED
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    seen.insert(authority.to_owned()).then(|| format!(
        "compression.checkpoint_required is enabled: {authority} is withheld so the checkpoint-gated compressor stays the only lossy authority. If the checkpoint provider is unavailable, compaction fails closed and the session halts instead of compacting unarchived context."))
}

pub fn prune_would_have_run(
    overrides_prune: bool,
    hosted: bool,
    current_tokens: u64,
    predicate: Option<&dyn Fn(u64) -> Result<bool, String>>,
) -> bool {
    overrides_prune && !hosted && predicate.is_none_or(|p| p(current_tokens).unwrap_or(true))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn validates_api_mode_and_probes_only_when_required() {
        let config = json!({"compression":{"checkpoint_required":" Yes "}});
        assert!(checkpoint_required_from_config(Some(&config)));
        assert!(!checkpoint_required_from_config(None));
        assert!(
            refuse_checkpoint_required_on_codex_app_server(true, Some("codex_app_server")).is_err()
        );
        assert!(
            warn_checkpoint_required_without_capable_provider(false, &[], Some(&|_| panic!()))
                .is_none()
        );
        assert!(warn_checkpoint_required_without_capable_provider(
            true,
            &[],
            Some(&|v| Ok(v == 2))
        )
        .is_none());
        assert!(
            warn_checkpoint_required_without_capable_provider(true, &[" A ", "", "B"], None)
                .unwrap()
                .contains("A, B")
        );
        assert!(warn_checkpoint_required_without_capable_provider(
            true,
            &[],
            Some(&|_| Err("probe".into()))
        )
        .is_none());
    }
    #[test]
    fn warnings_are_once_per_authority_but_counts_are_per_agent() {
        let mut count = 0;
        assert!(record_checkpoint_gate_suppression(&mut count, "test.prune").is_some());
        assert!(record_checkpoint_gate_suppression(&mut count, "test.prune").is_none());
        assert_eq!(count, 2);
        assert!(!prune_would_have_run(true, true, 10, Some(&|_| panic!())));
        assert!(prune_would_have_run(
            true,
            false,
            10,
            Some(&|_| Err("probe".into()))
        ));
    }
}
